// Tiny i18n layer: flat JSON dictionaries, {var} interpolation, CLDR plural suffixes
// (key_one / key_few / key_other) chosen with Intl.PluralRules, English fallback.
import en from './en.json' with { type: 'json' };
import sk from './sk.json' with { type: 'json' };
import cs from './cs.json' with { type: 'json' };
import de from './de.json' with { type: 'json' };

export type Lang = 'en' | 'sk' | 'cs' | 'de';
export const UI_LANGUAGES: Lang[] = ['en', 'sk', 'cs', 'de'];
/** Languages whose dictionaries are complete; the others fall back to English per key. */
export const COMPLETE_LANGUAGES: Lang[] = ['en', 'sk'];

type Dict = Record<string, string>;
export const DICTIONARIES: Record<Lang, Dict> = { en, sk, cs, de };

type EnKey = keyof typeof en;
type PluralBase<K> = K extends `${infer B}_one` ? B : never;
export type Key = Exclude<EnKey, `${string}_one` | `${string}_other`> | PluralBase<EnKey>;
export type Vars = Record<string, string | number>;

/** 'system' follows the OS (navigator.languages); otherwise the stored choice. */
export function resolveLang(pref: string, system: readonly string[]): Lang {
  if ((UI_LANGUAGES as string[]).includes(pref)) return pref as Lang;
  for (const tag of system) {
    const base = tag.toLowerCase().split(/[-_]/)[0];
    if ((UI_LANGUAGES as string[]).includes(base)) return base as Lang;
  }
  return 'en';
}

const pluralRules = new Map<Lang, Intl.PluralRules>();
function plural(lang: Lang, n: number): string {
  let r = pluralRules.get(lang);
  if (!r) {
    r = new Intl.PluralRules(lang);
    pluralRules.set(lang, r);
  }
  return r.select(n);
}

function lookup(lang: Lang, key: string): string | undefined {
  return DICTIONARIES[lang][key] ?? (lang === 'en' ? undefined : DICTIONARIES.en[key]);
}

export function translate(lang: Lang, key: Key | string, vars?: Vars): string {
  let s: string | undefined;
  if (vars && typeof vars.count === 'number') {
    s = DICTIONARIES[lang][`${key}_${plural(lang, vars.count)}`] ?? DICTIONARIES[lang][`${key}_other`];
    if (s === undefined && lang !== 'en') s = DICTIONARIES.en[`${key}_${plural('en', vars.count)}`] ?? DICTIONARIES.en[`${key}_other`];
  }
  s ??= lookup(lang, key) ?? key;
  if (!vars) return s;
  return s.replace(/\{(\w+)\}/g, (m, name: string) => (name in vars ? String(vars[name]) : m));
}

export type T = (key: Key, vars?: Vars) => string;
export const makeT = (lang: Lang): T => (key, vars) => translate(lang, key, vars);

/** "slovenčina" → "Slovenčina" for standalone list items. */
export const capitalize = (s: string) => (s ? s[0].toLocaleUpperCase() + s.slice(1) : s);
