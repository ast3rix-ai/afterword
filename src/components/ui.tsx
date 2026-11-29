import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { ChevronsUpDown } from 'lucide-react';
import { keyCaps, type Platform } from '../lib/shortcut.ts';
import { initials } from '../lib/format.ts';
import { useDismiss } from '../lib/context.tsx';

export const ICON = { size: 16, strokeWidth: 1.75 } as const;

export function Select<V extends string>(props: {
  value: V;
  onChange(v: V): void;
  options: { value: V; label: string; group?: string }[];
  label: string;
  ghost?: boolean;
  disabled?: boolean;
}) {
  const groups = new Map<string | undefined, typeof props.options>();
  for (const o of props.options) groups.set(o.group, [...(groups.get(o.group) ?? []), o]);
  return (
    <span className={`select${props.ghost ? ' is-ghost' : ''}`}>
      <select aria-label={props.label} value={props.value} disabled={props.disabled} onChange={(e) => props.onChange(e.target.value as V)}>
        {[...groups.entries()].map(([g, opts]) =>
          g ? (
            <optgroup key={g} label={g}>
              {opts.map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
            </optgroup>
          ) : (
            opts.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))
          ),
        )}
      </select>
      <ChevronsUpDown size={13} strokeWidth={2} />
    </span>
  );
}

export function Switch(props: { checked: boolean; onChange(v: boolean): void; label: string }) {
  return <button type="button" role="switch" aria-checked={props.checked} aria-label={props.label} className="switch" onClick={() => props.onChange(!props.checked)} />;
}

export function Keycaps({ accel, platform }: { accel: string; platform: Platform }) {
  return (
    <span className="keycaps" aria-label={accel}>
      {keyCaps(accel, platform).map((k, i) => (
        <kbd className="keycap" key={i}>
          {k}
        </kbd>
      ))}
    </span>
  );
}

export function Avatar({ name, index, small }: { name: string; index: number | null; small?: boolean }) {
  return (
    <span className={`avatar${small ? ' sm' : ''}${index != null ? ` spk-${index}` : ''}`} aria-hidden>
      {initials(name)}
    </span>
  );
}

/** Circular stage progress; indeterminate while the fraction is unknown. */
export function Ring({ fraction, size = 22 }: { fraction: number | null; size?: number }) {
  const r = (size - 3) / 2;
  const c = 2 * Math.PI * r;
  const f = fraction == null ? 0.25 : Math.max(0.03, Math.min(1, fraction));
  return (
    <svg className={`ring${fraction == null ? ' is-indeterminate' : ''}`} width={size} height={size} viewBox={`0 0 ${size} ${size}`} aria-hidden>
      <circle className="track" cx={size / 2} cy={size / 2} r={r} />
      <circle className="arc" cx={size / 2} cy={size / 2} r={r} strokeDasharray={c} strokeDashoffset={c * (1 - f)} transform={`rotate(-90 ${size / 2} ${size / 2})`} />
    </svg>
  );
}

/** Scrolling level meter: the newest level enters on the right. */
export function Meter({ level, bars = 15, height = 22, active = true }: { level: number; bars?: number; height?: number; active?: boolean }) {
  const [history, setHistory] = useState<number[]>(() => Array(bars).fill(0));
  useEffect(() => {
    setHistory((h) => [...h.slice(1), active ? level : 0]);
  }, [level, active]);
  return (
    <span className="meter" style={{ height }} aria-hidden>
      {history.map((v, i) => {
        // Gentle curve so quiet speech still reads, centre-weighted like a waveform.
        const shaped = Math.pow(Math.min(1, v * 1.6), 0.65);
        return <i key={i} style={{ height: Math.max(3, shaped * height) }} />;
      })}
    </span>
  );
}

export interface MenuItem {
  label: string;
  icon?: ReactNode;
  onSelect(): void;
  danger?: boolean;
  separatorBefore?: boolean;
}

/** A small popover menu anchored to its trigger. Arrow keys move, Escape closes. */
export function Menu(props: { trigger: (p: { open: boolean; toggle(): void; id: string }) => ReactNode; items: MenuItem[]; label: string }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setOpen(false), []);
  useDismiss(open, close, ref);
  const id = `menu-${props.label.replace(/\W+/g, '-').toLowerCase()}`;
  useEffect(() => {
    if (open) ref.current?.querySelector<HTMLButtonElement>('.menu-item')?.focus();
  }, [open]);
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const items = [...(ref.current?.querySelectorAll<HTMLButtonElement>('.menu-item') ?? [])];
    const i = items.indexOf(document.activeElement as HTMLButtonElement);
    items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus();
  };
  return (
    <div className="menu-anchor" ref={ref}>
      {props.trigger({ open, toggle: () => setOpen((o) => !o), id })}
      {open && (
        <div className="menu" role="menu" id={id} aria-label={props.label} onKeyDown={onKey}>
          {props.items.map((it, i) => (
            <div key={i}>
              {it.separatorBefore && <div className="menu-sep" role="separator" />}
              <button
                type="button"
                role="menuitem"
                className={`menu-item${it.danger ? ' is-danger' : ''}`}
                onClick={() => {
                  setOpen(false);
                  it.onSelect();
                }}
              >
                {it.icon}
                {it.label}
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/** Focus trap-lite for sheets and alerts: focus the first control, Escape closes. */
export function useModal(close: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  const closeRef = useRef(close);
  closeRef.current = close;
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    const first = ref.current?.querySelector<HTMLElement>('[data-autofocus]') ?? ref.current?.querySelector<HTMLElement>('button, input, select, textarea');
    first?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        closeRef.current();
      }
      if (e.key === 'Tab' && ref.current) {
        const f = [...ref.current.querySelectorAll<HTMLElement>('button:not(:disabled), input, select, textarea, [tabindex="0"]')];
        if (!f.length) return;
        const idx = f.indexOf(document.activeElement as HTMLElement);
        if (e.shiftKey && idx <= 0) {
          e.preventDefault();
          f[f.length - 1].focus();
        } else if (!e.shiftKey && idx === f.length - 1) {
          e.preventDefault();
          f[0].focus();
        }
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      prev?.focus?.();
    };
  }, []);
  return ref;
}
