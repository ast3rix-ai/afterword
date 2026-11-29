import { useState } from 'react';
import { BadgeCheck, CalendarDays, CircleHelp, Clock, Check, Globe, Languages, User } from 'lucide-react';
import type { Meeting, Notes } from '../types.ts';
import { useApp } from '../lib/context.tsx';
import { dueDate, isOverdue, languageName, longDate, minutes } from '../lib/format.ts';
import { indexForName } from '../lib/speakers.ts';
import { Avatar, ICON } from './ui.tsx';

export function NotesDocument(props: {
  meeting: Meeting;
  busy: string | null;
  onChange(notes: Notes): void;
  onTranslate(): void;
}) {
  const { t, lang } = useApp();
  const n = props.meeting.notes!;
  const tr = props.meeting.transcript;
  const [editing, setEditing] = useState(false);

  const toggle = (id: string) => props.onChange({ ...n, actionItems: n.actionItems.map((a) => (a.id === id ? { ...a, done: !a.done } : a)) });
  const cloud = /^(claude|gpt|o\d|gemini|openrouter|anthropic|openai|google|mistral-large)/i.test(n.model);
  const open = n.actionItems.filter((a) => !a.done).length;

  return (
    <article className={`doc selectable${props.busy ? ' is-busy' : ''}`} lang={n.language} aria-busy={!!props.busy}>
      {editing ? (
        <input
          className="doc-title"
          aria-label={t('notes.renameTitle')}
          defaultValue={n.title}
          autoFocus
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => {
            setEditing(false);
            const v = e.currentTarget.value.trim();
            if (v && v !== n.title) props.onChange({ ...n, title: v });
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.currentTarget.blur();
            if (e.key === 'Escape') {
              e.currentTarget.value = n.title;
              e.currentTarget.blur();
            }
          }}
        />
      ) : (
        <h1>
          <button type="button" className="doc-title" title={t('notes.renameTitle')} onClick={() => setEditing(true)}>
            {n.title}
          </button>
        </h1>
      )}

      <div className="doc-meta">
        <span>
          <CalendarDays {...ICON} aria-hidden />
          {longDate(n.date || props.meeting.createdAt, lang)}
        </span>
        {tr && (
          <span>
            <Clock {...ICON} aria-hidden />
            {t('meeting.minutes', { count: minutes(tr.durationSec) })}
          </span>
        )}
        <span>
          <Globe {...ICON} aria-hidden />
          {capitalizeFirst(languageName(n.language, t))}
        </span>
      </div>

      {n.participants.length > 0 && (
        <ul className="people" aria-label={t('notes.participants')}>
          {n.participants.map((p) => (
            <li key={p} className="person">
              <Avatar name={p} index={indexForName(tr, p)} />
              {p}
            </li>
          ))}
        </ul>
      )}

      {n.summary && (
        <>
          <h2 className="sr-only">{t('notes.summary')}</h2>
          <p className="doc-summary">{n.summary}</p>
        </>
      )}

      {n.keyPoints.length > 0 && (
        <section>
          <h2>{t('notes.keyPoints')}</h2>
          <ul className="points">
            {n.keyPoints.map((k, i) => (
              <li key={i}>{k}</li>
            ))}
          </ul>
        </section>
      )}

      {n.decisions.length > 0 && (
        <section>
          <h2>{t('notes.decisions')}</h2>
          <ul className="iconlist is-decisions">
            {n.decisions.map((d, i) => (
              <li key={i}>
                <BadgeCheck size={17} strokeWidth={1.75} aria-hidden />
                <span>{d}</span>
              </li>
            ))}
          </ul>
        </section>
      )}

      {n.actionItems.length > 0 && (
        <section>
          <h2>
            {t('notes.actionItems')}
            {open > 0 && <span className="count">{t('meeting.openActions', { count: open })}</span>}
          </h2>
          <ul className="todos">
            {n.actionItems.map((a) => {
              const overdue = !a.done && a.due ? isOverdue(a.due) : false;
              return (
                <li key={a.id} className={`todo${a.done ? ' is-done' : ''}`}>
                  <button type="button" role="checkbox" aria-checked={a.done} className="check" aria-label={a.done ? t('notes.markNotDone') : t('notes.markDone')} onClick={() => toggle(a.id)}>
                    <Check size={12} strokeWidth={3} aria-hidden />
                  </button>
                  <div>
                    <div className="todo-text">{a.text}</div>
                    {(a.owner || a.due) && (
                      <div className="chips">
                        {a.owner && (
                          <span className="chip">
                            {indexForName(tr, a.owner) != null ? <Avatar name={a.owner} index={indexForName(tr, a.owner)} small /> : <User size={13} strokeWidth={1.75} aria-hidden />}
                            {a.owner}
                          </span>
                        )}
                        {a.due && (
                          <span className={`chip${overdue ? ' is-overdue' : ''}`}>
                            <CalendarDays size={13} strokeWidth={1.75} aria-hidden />
                            {overdue ? `${t('notes.overdue')} · ${dueDate(a.due, lang)}` : t('notes.due', { date: dueDate(a.due, lang) })}
                          </span>
                        )}
                      </div>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        </section>
      )}

      {n.openQuestions.length > 0 && (
        <section>
          <h2>{t('notes.openQuestions')}</h2>
          <ul className="iconlist is-questions">
            {n.openQuestions.map((q, i) => (
              <li key={i}>
                <CircleHelp size={17} strokeWidth={1.75} aria-hidden />
                <span>{q}</span>
              </li>
            ))}
          </ul>
        </section>
      )}

      <footer className="doc-foot">
        <span>{cloud ? t('notes.writtenByCloud', { model: n.model }) : t('notes.writtenBy', { model: n.model })}</span>
        <button type="button" className="btn btn-plain" onClick={props.onTranslate}>
          <Languages {...ICON} aria-hidden />
          {t('notes.translate')}
        </button>
      </footer>
    </article>
  );
}

const capitalizeFirst = (s: string) => (s ? s[0].toLocaleUpperCase() + s.slice(1) : s);
