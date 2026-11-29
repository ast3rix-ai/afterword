import { useEffect, useState, type ReactNode } from 'react';
import { api } from '../lib/api.ts';
import { useApp } from '../lib/context.tsx';

/**
 * Custom title bar. Windows: drag region + Fluent-style caption buttons (the window is
 * undecorated). macOS: the native traffic lights sit over the left inset (titleBarStyle Overlay).
 */
export function TitleBar(props: { left?: ReactNode; title?: string; titleVisible?: boolean; tools?: ReactNode; divider?: boolean }) {
  const { t, info } = useApp();
  const [maximized, setMaximized] = useState(false);
  const windows = info.platform !== 'macos';

  useEffect(() => {
    if (!api.isTauri || !windows) return;
    let off: (() => void) | undefined;
    const sync = () => api.window.isMaximized().then(setMaximized).catch(() => {});
    sync();
    api.window.onResized(sync).then((u) => (off = u));
    return () => off?.();
  }, [windows]);

  return (
    <header className={`titlebar${props.divider ? ' has-divider' : ''}`} data-tauri-drag-region onDoubleClick={(e) => e.target === e.currentTarget && windows && api.window.toggleMaximize()}>
      {props.left}
      {props.title && <div className={`titlebar-title${props.titleVisible ? ' is-visible' : ''}`}>{props.title}</div>}
      <div className="titlebar-spacer" data-tauri-drag-region />
      {!info.backend.engine && <span className="preview-badge" title="Engine and AI modules are not wired in this build">{t('app.previewData')}</span>}
      <div className="titlebar-tools">{props.tools}</div>
      {windows && (
        <div className="win-controls">
          <button type="button" className="win-btn" aria-label={t('window.minimize')} onClick={() => api.window.minimize()}>
            <svg viewBox="0 0 10 10" aria-hidden>
              <path d="M0 5h10" stroke="currentColor" strokeWidth="1" />
            </svg>
          </button>
          <button type="button" className="win-btn" aria-label={maximized ? t('window.restore') : t('window.maximize')} onClick={() => api.window.toggleMaximize()}>
            {maximized ? (
              <svg viewBox="0 0 10 10" aria-hidden fill="none" stroke="currentColor" strokeWidth="1">
                <rect x="0.5" y="2.5" width="7" height="7" rx="1" />
                <path d="M2.5 2.5V1.5a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" />
              </svg>
            ) : (
              <svg viewBox="0 0 10 10" aria-hidden fill="none" stroke="currentColor" strokeWidth="1">
                <rect x="0.5" y="0.5" width="9" height="9" rx="1.2" />
              </svg>
            )}
          </button>
          <button type="button" className="win-btn close" aria-label={t('window.close')} onClick={() => api.window.close()}>
            <svg viewBox="0 0 10 10" aria-hidden>
              <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="currentColor" strokeWidth="1" />
            </svg>
          </button>
        </div>
      )}
    </header>
  );
}
