import { useEffect, useState } from 'react';
import { Pause, Play } from 'lucide-react';
import type { RecordingState } from '../lib/appTypes.ts';
import { api } from '../lib/api.ts';
import { clock } from '../lib/format.ts';
import type { T } from '../i18n/index.ts';
import { Meter } from './ui.tsx';

/**
 * The floating recording pill (its own small always-on-top window). Drag anywhere but the
 * buttons; pause/resume; stop hands the recording to the pipeline and opens Afterword.
 */
export function Pill({ t, framed }: { t: T; framed?: boolean }) {
  const [s, setS] = useState<RecordingState>({ active: true, paused: false, elapsedSec: 0, mic: 0, system: 0 });
  useEffect(() => {
    let off: (() => void) | undefined;
    api.recordingState().then(setS).catch(() => {});
    api.listen<RecordingState>('recap://recording', setS).then((u) => (off = u));
    return () => off?.();
  }, []);

  const level = Math.max(s.mic, s.system);
  const pill = (
    <div className={`pill${s.paused ? ' is-paused' : ''}`} data-tauri-drag-region role="group" aria-label={s.paused ? t('pill.paused') : t('pill.recording')}>
      <span className="pill-dot" data-tauri-drag-region aria-hidden />
      <span className="pill-time" data-tauri-drag-region aria-live="off">
        {clock(s.elapsedSec)}
      </span>
      <Meter level={level} bars={17} height={24} active={!s.paused} />
      <button type="button" className="pill-btn" aria-label={s.paused ? t('pill.resume') : t('pill.pause')} title={s.paused ? t('pill.resume') : t('pill.pause')} onClick={() => api.pauseRecording(!s.paused).then(setS)}>
        {s.paused ? <Play size={15} fill="currentColor" strokeWidth={0} style={{ marginLeft: 2 }} /> : <Pause size={15} fill="currentColor" strokeWidth={0} />}
      </button>
      <button type="button" className="pill-btn is-stop" aria-label={t('pill.stop')} title={t('pill.stop')} onClick={() => api.stopRecording().catch(() => {})}>
        <i aria-hidden />
      </button>
    </div>
  );
  // In a browser preview the pill sits on a stage so it can be reviewed like the real window.
  return framed ? (
    <div className="pill-stage">
      <div className="pill-frame">{pill}</div>
    </div>
  ) : (
    pill
  );
}
