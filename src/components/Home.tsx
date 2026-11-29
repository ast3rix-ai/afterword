import { FileAudio, Mic, MoreHorizontal, Trash2, AudioLines } from 'lucide-react';
import { useApp } from '../lib/context.tsx';
import type { MeetingSummary, ProgressEvent, RecordingState } from '../lib/appTypes.ts';
import { clock, dayTime, minutes, overallProgress, shortDate } from '../lib/format.ts';
import { ICON, Keycaps, Menu, Meter, Ring } from './ui.tsx';

export function Home(props: {
  meetings: MeetingSummary[];
  progress: Record<string, ProgressEvent>;
  recording: RecordingState;
  dragOver: boolean;
  dropError: string | null;
  onChoose(): void;
  onRecord(): void;
  onOpen(m: MeetingSummary): void;
  onDelete(m: MeetingSummary): void;
}) {
  const { t } = useApp();
  return (
    <main className="home">
      <div className="home-inner">
        <div className="hero">
          <DropZone over={props.dragOver} error={props.dropError} onChoose={props.onChoose} />
          <RecordTile recording={props.recording} onRecord={props.onRecord} />
        </div>
        <div className="section-head">
          <h2>{t('home.recent')}</h2>
        </div>
        {props.meetings.length ? (
          <div className="list" role="list">
            {props.meetings.map((m) => (
              <MeetingRow key={m.id} m={m} progress={props.progress[m.id]} onOpen={() => props.onOpen(m)} onDelete={() => props.onDelete(m)} />
            ))}
          </div>
        ) : (
          <div className="empty">
            <h3>{t('home.empty.title')}</h3>
            <p>{t('home.empty.body')}</p>
          </div>
        )}
      </div>
    </main>
  );
}

function DropZone({ over, error, onChoose }: { over: boolean; error: string | null; onChoose(): void }) {
  const { t } = useApp();
  return (
    <section className={`drop${over ? ' is-over' : ''}`} aria-label={t('home.drop.title')} onClick={(e) => e.target === e.currentTarget && onChoose()}>
      <div className="drop-art" aria-hidden>
        <AudioLines size={30} strokeWidth={1.6} />
      </div>
      <h1>{over ? t('home.drop.active') : t('home.drop.title')}</h1>
      <p>{t('home.drop.formats')}</p>
      <button type="button" className="btn btn-secondary" onClick={onChoose}>
        {t('home.drop.choose')}
      </button>
      {error && (
        <p className="drop-error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}

function RecordTile({ recording, onRecord }: { recording: RecordingState; onRecord(): void }) {
  const { t, info, settings } = useApp();
  const live = recording.active;
  return (
    <section className="record-tile" aria-label={t('home.record.title')}>
      <button
        type="button"
        className={`record-btn${live ? ' is-recording' : ''}`}
        aria-label={live ? t('home.record.stop') : t('home.record.start')}
        aria-pressed={live}
        onClick={onRecord}
      />
      {live ? (
        <div>
          <div className="record-live">
            <span className="record-time">{clock(recording.elapsedSec)}</span>
            <span style={{ color: 'var(--red)' }}>
              <Meter level={Math.max(recording.mic, recording.system)} bars={9} height={20} active={!recording.paused} />
            </span>
          </div>
          <div className={`record-state${recording.paused ? ' is-paused' : ''}`}>
            <span className="live-dot" />
            {recording.paused ? t('home.record.paused') : t('home.record.recording')}
          </div>
        </div>
      ) : (
        <div>
          <h2>{t('home.record.title')}</h2>
          <p>{t('home.record.body')}</p>
        </div>
      )}
      {!live && <Keycaps accel={settings.shortcut} platform={info.platform} />}
    </section>
  );
}

function MeetingRow({ m, progress, onOpen, onDelete }: { m: MeetingSummary; progress?: ProgressEvent; onOpen(): void; onDelete(): void }) {
  const { t, lang } = useApp();
  const busy = m.status === 'transcribing' || m.status === 'diarizing' || m.status === 'writing-notes';
  const title = m.title || (m.sourceKind === 'live' ? t('meeting.fromRecording', { date: dayTime(m.createdAt, lang) }) : m.sourceName || t('meeting.untitled'));
  const meta = [
    shortDate(m.createdAt, lang),
    m.durationSec ? t('meeting.minutes', { count: minutes(m.durationSec) }) : null,
    m.speakerCount ? t('meeting.speakers', { count: m.speakerCount }) : null,
  ].filter(Boolean);
  const pct = progress ? Math.round(overallProgress(progress.stage, progress.stageFraction) * 100) : null;

  return (
    <div className="row" role="listitem">
      <button type="button" className="row-icon" tabIndex={-1} aria-hidden onClick={onOpen}>
        {m.sourceKind === 'live' ? <Mic {...ICON} /> : <FileAudio {...ICON} />}
      </button>
      <button type="button" className="row-main" style={{ textAlign: 'left' }} onClick={onOpen}>
        <div className="row-title">{title}</div>
        <div className="row-meta">{meta.join(' · ')}</div>
      </button>
      <div className="row-trail">
        {busy && (
          <span className="row-status">
            <Ring fraction={progress ? overallProgress(progress.stage, progress.stageFraction) : null} size={16} />
            {t(`meeting.status.${m.status}` as 'meeting.status.transcribing')}
            {pct != null && <span className="tabular">{pct}%</span>}
          </span>
        )}
        {m.status === 'error' && <span className="row-status is-error">{m.error === 'cancelled' ? t('meeting.status.cancelled') : t('meeting.status.error')}</span>}
        {m.status === 'ready' && m.openActions > 0 && <span className="open-count">{t('meeting.openActions', { count: m.openActions })}</span>}
        <Menu
          label={t('meeting.more')}
          items={[{ label: t('meeting.delete'), icon: <Trash2 {...ICON} />, onSelect: onDelete, danger: true }]}
          trigger={({ open, toggle, id }) => (
            <button type="button" className="icon-btn row-more" aria-label={t('meeting.more')} aria-haspopup="menu" aria-expanded={open} aria-controls={open ? id : undefined} onClick={toggle}>
              <MoreHorizontal {...ICON} />
            </button>
          )}
        />
      </div>
    </div>
  );
}
