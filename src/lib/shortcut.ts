// Global shortcut: Tauri accelerator strings <-> key caps and keyboard events. Pure, unit-tested.

export type Platform = 'windows' | 'macos' | 'linux';

/** "CommandOrControl+Shift+R" → ["Ctrl", "Shift", "R"] on Windows, ["⌘", "⇧", "R"] on macOS. */
export function keyCaps(accel: string, platform: Platform): string[] {
  const mac = platform === 'macos';
  return accel.split('+').map((raw) => {
    const k = raw.trim().toLowerCase();
    switch (k) {
      case 'commandorcontrol':
      case 'cmdorctrl':
        return mac ? '⌘' : 'Ctrl';
      case 'command':
      case 'cmd':
      case 'super':
      case 'meta':
        return mac ? '⌘' : 'Win';
      case 'control':
      case 'ctrl':
        return mac ? '⌃' : 'Ctrl';
      case 'shift':
        return mac ? '⇧' : 'Shift';
      case 'alt':
      case 'option':
        return mac ? '⌥' : 'Alt';
      case 'space':
        return mac ? '␣' : 'Space';
      default:
        return raw.length === 1 ? raw.toUpperCase() : raw;
    }
  });
}

export interface KeyLike { key: string; code: string; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean }

/**
 * Keyboard event → accelerator, or null while only modifiers are held / no modifier is used.
 * The primary modifier is stored as CommandOrControl so one setting works on both platforms.
 */
export function eventToAccelerator(e: KeyLike, platform: Platform): string | null {
  const key = codeToKey(e.code);
  if (!key) return null;
  const primary = platform === 'macos' ? e.metaKey : e.ctrlKey;
  const parts: string[] = [];
  if (primary) parts.push('CommandOrControl');
  if (platform === 'macos' && e.ctrlKey) parts.push('Control');
  if (e.altKey) parts.push('Alt');
  if (e.shiftKey) parts.push('Shift');
  const isFn = /^F\d{1,2}$/.test(key);
  if (!parts.length && !isFn) return null;
  if (parts.length === 1 && parts[0] === 'Shift' && !isFn) return null;
  return [...parts, key].join('+');
}

function codeToKey(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^F\d{1,2}$/.test(code)) return code;
  if (code === 'Space') return 'Space';
  return null;
}
