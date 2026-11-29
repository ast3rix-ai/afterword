import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import type { Lang, T } from '../i18n/index.ts';
import type { AppInfo, Settings } from './appTypes.ts';

export interface AppCtx {
  lang: Lang;
  t: T;
  info: AppInfo;
  settings: Settings;
  setSettings(s: Settings): void;
  toast(message: string): void;
  openSettings(): void;
}

export const AppContext = createContext<AppCtx | null>(null);

export function useApp(): AppCtx {
  const c = useContext(AppContext);
  if (!c) throw new Error('AppContext missing');
  return c;
}

/** One toast at a time, replaced by the next, gone after 2.4 s. */
export function useToast(): [ReactNode, (m: string) => void] {
  const [msg, setMsg] = useState<{ text: string; key: number } | null>(null);
  const timer = useRef<number>();
  const show = useCallback((text: string) => {
    window.clearTimeout(timer.current);
    setMsg({ text, key: Date.now() });
    timer.current = window.setTimeout(() => setMsg(null), 2400);
  }, []);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const node = (
    <div className="toast-layer" aria-live="polite">
      {msg && (
        <div className="toast" key={msg.key} role="status">
          {msg.text}
        </div>
      )}
    </div>
  );
  return [node, show];
}

/** Close on Escape and on a click outside `ref`. */
export function useDismiss(open: boolean, close: () => void, ref: React.RefObject<HTMLElement>) {
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close();
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) close();
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('mousedown', onDown);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('mousedown', onDown);
    };
  }, [open, close, ref]);
}
