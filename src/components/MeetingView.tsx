import { useCallback, useEffect, useRef, useState } from 'react';
import { ChevronLeft, ClipboardCopy, FileDown, FileText, MessageSquareText, AudioLines, Share, Trash2, Settings2 } from 'lucide-react';
import type { Meeting, Notes } from '../types.ts';
import { api } from '../lib/api.ts';
import { useApp } from '../lib/context.tsx';
import { fileName } from '../lib/format.ts';
import { notesToHtml, notesToMarkdown, type NotesHeadings } from '../lib/markdown.ts';
import { renameSpeaker } from '../lib/speakers.ts';
import { makeT, resolveLang } from '../i18n/index.ts';
import { TitleBar } from './TitleBar.tsx';
import { NotesDocument } from './NotesDocument.tsx';
import { Inspector, type Panel } from './Inspector.tsx';
import { TranslateDialog } from './Dialogs.tsx';
import { ICON, Menu } from './ui.tsx';
import { languageName } from '../lib/format.ts';

/** Headings for exports follow the notes' language, not the UI's. */
function headingsFor(notesLang: string): NotesHeadings {
  const t = makeT(resolveLang(notesLang, []));
  return {
    summary: t('notes.summary'),
    keyPoints: t('notes.keyPoints'),
    decisions: t('notes.decisions'),
    actionItems: t('notes.actionItems'),
    openQuestions: t('notes.openQuestions'),
    participants: t('notes.participants'),
  };
}

export function MeetingView(props: { id: string; initialPanel?: Panel | null; onBack(): void; onDeleted(): void }) {
  const { t, toast, openSettings } = useApp();
  const [meeting, setMeeting] = useState<Meeting | null>(null);
  const [panel, setPanel] = useState<Panel | null>(props.initialPanel === undefined ? 'transcript' : props.initialPanel);
  const [translateOpen, setTranslateOpen] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [scrolled, setScrolled] = useState(false);
  const saveTimer = useRef<number>();

  useEffect(() => {
    let alive = true;
    api.getMeeting(props.id).then((m) => alive && setMeeting(m)).catch(() => props.onBack());
    return () => {
      alive = false;
    };
  }, [props.id]); // eslint-disable-line react-hooks/exhaustive-deps

  const persist = useCallback((m: Meeting) => {
    setMeeting(m);
    window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => void api.updateMeeting(m), 350);
  }, []);

  if (!meeting) return <div className="view" />;
  const notes = meeting.notes;
  const headings = headingsFor(notes?.language ?? 'en');

  const copyRich = async () => {
    if (!notes) return;
    const html = notesToHtml(notes, headings);
    const md = notesToMarkdown(notes, headings);
    try {
      if ('ClipboardItem' in window) {
        await navigator.clipboard.write([new ClipboardItem({ 'text/html': new Blob([html], { type: 'text/html' }), 'text/plain': new Blob([md], { type: 'text/plain' }) })]);
      } else await navigator.clipboard.writeText(md);
      toast(t('export.copied'));
    } catch {
      await navigator.clipboard.writeText(md).catch(() => {});
      toast(t('export.copied'));
    }
  };

  const saveMarkdown = async () => {
    if (!notes) return;
    const safe = notes.title.replace(/[\\/:*?"<>|]+/g, ' ').trim() || 'Notes';
    const path = await api.pickSavePath(`${safe}.md`, 'md');
    if (!path) return;
    window.clearTimeout(saveTimer.current);
    await api.updateMeeting(meeting);
    await api.exportNotesMarkdown(meeting.id, path, notesToMarkdown(notes, headings));
    toast(t('export.saved', { name: fileName(path) }));
  };

  const translate = async (language: string) => {
    setTranslateOpen(false);
    setBusy(t('notes.translating', { language: languageName(language, t) }));
    try {
      const n = await api.translateNotes(meeting.id, language);
      setMeeting((m) => (m ? { ...m, notes: n } : m));
    } catch {
      toast(t('chat.error'));
    } finally {
      setBusy(null);
    }
  };

  const tools = (
    <>
      <button type="button" className="tool-btn" aria-pressed={panel === 'transcript'} onClick={() => setPanel((p) => (p === 'transcript' ? null : 'transcript'))}>
        <AudioLines {...ICON} aria-hidden />
        {t('toolbar.transcript')}
      </button>
      <button type="button" className="tool-btn" aria-pressed={panel === 'ask'} onClick={() => setPanel((p) => (p === 'ask' ? null : 'ask'))}>
        <MessageSquareText {...ICON} aria-hidden />
        {t('toolbar.ask')}
      </button>
      <Menu
        label={t('toolbar.export')}
        items={[
          { label: t('export.copyRich'), icon: <ClipboardCopy {...ICON} />, onSelect: copyRich },
          { label: t('export.markdown'), icon: <FileText {...ICON} />, onSelect: saveMarkdown },
          { label: t('export.pdf'), icon: <FileDown {...ICON} />, onSelect: () => window.print() },
          {
            label: t('meeting.delete'),
            icon: <Trash2 {...ICON} />,
            danger: true,
            separatorBefore: true,
            onSelect: async () => {
              await api.deleteMeeting(meeting.id);
              props.onDeleted();
            },
          },
        ]}
        trigger={({ open, toggle, id }) => (
          <button type="button" className="icon-btn" aria-label={t('toolbar.export')} title={t('toolbar.export')} aria-haspopup="menu" aria-expanded={open} aria-controls={open ? id : undefined} onClick={toggle}>
            <Share {...ICON} />
          </button>
        )}
      />
      <button type="button" className="icon-btn" aria-label={t('nav.settings')} title={t('nav.settings')} onClick={openSettings}>
        <Settings2 {...ICON} />
      </button>
    </>
  );

  return (
    <>
      <TitleBar
        divider={scrolled || panel !== null}
        title={notes?.title}
        titleVisible={scrolled}
        left={
          <button type="button" className="back-btn" onClick={props.onBack}>
            <ChevronLeft size={18} strokeWidth={2} aria-hidden />
            {t('nav.meetings')}
          </button>
        }
        tools={tools}
      />
      <div className="view">
        <div className={`meeting${panel ? ' has-inspector' : ''}`}>
          <div className="doc-scroll" onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 60)}>
            {busy && (
              <div className="busy-banner" role="status">
                <div>
                  <span className="spinner" />
                  {busy}
                </div>
              </div>
            )}
            {notes ? (
              <NotesDocument meeting={meeting} busy={busy} onChange={(n: Notes) => persist({ ...meeting, notes: n })} onTranslate={() => setTranslateOpen(true)} />
            ) : (
              <div className="doc">
                <p style={{ color: 'var(--text-3)' }}>{t('transcript.empty')}</p>
              </div>
            )}
          </div>
          {panel && (
            <Inspector
              meeting={meeting}
              panel={panel}
              onRenameSpeaker={(id, name) => persist(renameSpeaker(meeting, id, name))}
              onTranslate={() => setTranslateOpen(true)}
            />
          )}
        </div>
      </div>
      {translateOpen && notes && <TranslateDialog current={notes.language} onCancel={() => setTranslateOpen(false)} onTranslate={translate} />}
    </>
  );
}
