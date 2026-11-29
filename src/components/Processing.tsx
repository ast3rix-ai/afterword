import { AlertTriangle, AudioLines, Check, Mic, PauseCircle } from 'lucide-react';
import { useApp } from '../lib/context.tsx';
import type { MeetingSummary, ProgressEvent } from '../lib/appTypes.ts';
import { dayTime, etaText, overallProgress, STAGES } from '../lib/format.ts';
import { Ring } from './ui.tsx';

export function Processing(props: { meeting: MeetingSummary; progress?: ProgressEvent; onCancel(): void; onRetry(): void; onBack(): void }) {
  const { t, lang, info } = useApp();
  const m = props.meeting;
  const title = m.sourceKind === 'live' ? t('processing.liveTitle', { date: dayTime(m.createdAt, lang) }) : m.sourceName || t('meeting.untitled');

  if (m.status === 'error') {
    const cancelled = m.error === 'cancelled';
    const body = cancelled
      ? t('error.cancelledBody')
      : m.error === 'interrupted'
        ? t('error.interrupted')
        : m.error === 'not-found'
          ? t('error.notFound')
          : t('error.generic');
    return (
      <main className="processing">
        <div className="proc proc-error" role="alert">
          <div className={`alert-icon${cancelled ? ' is-accent' : ''}`}>{cancelled ? <PauseCircle size={26} strokeWidth={1.6} /> : <AlertTriangle size={26} strokeWidth={1.6} />}</div>
          <h1>{cancelled ? t('error.cancelledTitle') : t('error.title')}</h1>
          <p>{body}</p>
          {m.error && !cancelled && m.error !== 'interrupted' && m.error !== 'not-found' && (
            <details style={{ marginTop: 12, fontSize: 12, color: 'var(--text-3)' }}>
              <summary>{t('error.details')}</summary>
              <p className="selectable" style={{ fontSize: 12 }}>
                {m.error}
              </p>
            </details>
          )}
          <div className="alert-actions">
            <button type="button" className="btn btn-secondary btn-lg" onClick={props.onBack}>
              {t('error.back')}
            </button>
            <button type="button" className="btn btn-primary btn-lg" onClick={props.onRetry} data-autofocus>
              {t('error.retry')}
            </button>
          </div>
        </div>
      </main>
    );
  }

  const p = props.progress;
  const current = p?.stage ?? (m.status === 'diarizing' || m.status === 'writing-notes' ? m.status : 'transcribing');
  const currentIdx = STAGES.indexOf(current);
  const overall = p ? overallProgress(p.stage, p.stageFraction) : 0;

  return (
    <main className="processing">
      <div className="proc">
        <div className="proc-head">
          <div className="proc-art" aria-hidden>
            {m.sourceKind === 'live' ? <Mic size={24} strokeWidth={1.6} /> : <AudioLines size={24} strokeWidth={1.6} />}
          </div>
          <div style={{ minWidth: 0 }}>
            <h1>{title}</h1>
            <p>{t(`meeting.status.${current}` as 'meeting.status.transcribing')}</p>
          </div>
        </div>

        <ol className="stages">
          {STAGES.map((s, i) => {
            const state = i < currentIdx ? 'done' : i === currentIdx ? 'active' : 'pending';
            const frac = state === 'active' && p && p.stage === s ? p.stageFraction : null;
            return (
              <li key={s} className={`stage is-${state}`} aria-current={state === 'active' ? 'step' : undefined}>
                <span className={`stage-mark is-${state}`}>
                  {state === 'done' && <Check size={13} strokeWidth={2.6} />}
                  {state === 'active' && <Ring fraction={s === 'writing-notes' && frac != null ? frac : frac} />}
                </span>
                <span>
                  <div className="stage-name">{t(`processing.stage.${s}`)}</div>
                  {state !== 'pending' && (
                    <div className="stage-detail">
                      {state === 'active' && s === 'writing-notes' && p?.part
                        ? p.part[0] > p.part[1]
                          ? t('processing.notesFinal')
                          : t('processing.notesPart', { part: p.part[0], total: p.part[1] })
                        : t(`processing.detail.${s}`)}
                    </div>
                  )}
                </span>
                <span className="stage-trail">{state === 'done' ? t('processing.done') : state === 'active' && frac != null && s !== 'writing-notes' ? `${Math.round(frac * 100)}%` : ''}</span>
              </li>
            );
          })}
        </ol>

        <div className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(overall * 100)} aria-label={t(`meeting.status.${current}` as 'meeting.status.transcribing')}>
          <i style={{ transform: `scaleX(${overall})` }} />
        </div>
        <div className="proc-eta" aria-live="polite">
          <span>{etaText(p?.etaSec, t)}</span>
          <span>{Math.round(overall * 100)}%</span>
        </div>

        <div className="proc-foot">
          <button type="button" className="btn btn-secondary" onClick={props.onCancel}>
            {t('processing.cancel')}
          </button>
          <p>{info.platform === 'macos' ? t('processing.backgroundMac') : t('processing.background')}</p>
        </div>
      </div>
    </main>
  );
}
