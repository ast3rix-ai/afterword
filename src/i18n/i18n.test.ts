import { test } from 'node:test';
import assert from 'node:assert/strict';
import { COMPLETE_LANGUAGES, DICTIONARIES, resolveLang, translate, type Lang } from './index.ts';

const PLURAL = /_(zero|one|two|few|many|other)$/;
const base = (k: string) => k.replace(PLURAL, '');
const placeholders = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

/** Plural categories that whole numbers can actually select in a language (sk: one, few, other). */
function integerCategories(lang: Lang): Set<string> {
  const r = new Intl.PluralRules(lang);
  const out = new Set<string>();
  for (let n = 0; n <= 1000; n++) out.add(r.select(n));
  return out;
}

test('complete languages have the same keys (plural forms compared by base key)', () => {
  const en = DICTIONARIES.en;
  const enBases = new Set(Object.keys(en).map(base));
  for (const lang of COMPLETE_LANGUAGES) {
    const bases = new Set(Object.keys(DICTIONARIES[lang]).map(base));
    const missing = [...enBases].filter((k) => !bases.has(k));
    const extra = [...bases].filter((k) => !enBases.has(k));
    assert.deepEqual(missing, [], `${lang} is missing keys`);
    assert.deepEqual(extra, [], `${lang} has keys English does not`);
  }
});

test('every plural key has every integer category of its language', () => {
  for (const lang of COMPLETE_LANGUAGES) {
    const dict = DICTIONARIES[lang];
    const pluralBases = new Set(Object.keys(dict).filter((k) => PLURAL.test(k)).map(base));
    for (const b of pluralBases) {
      for (const cat of integerCategories(lang)) {
        assert.ok(`${b}_${cat}` in dict, `${lang}: ${b}_${cat} missing`);
      }
    }
  }
});

test('translations keep the same {placeholders} as English', () => {
  for (const lang of Object.keys(DICTIONARIES) as Lang[]) {
    for (const [k, v] of Object.entries(DICTIONARIES[lang])) {
      const enV = DICTIONARIES.en[k] ?? DICTIONARIES.en[`${base(k)}_other`];
      assert.ok(enV !== undefined, `${lang}: ${k} has no English source`);
      assert.deepEqual(placeholders(v), placeholders(enV), `${lang}: ${k}`);
    }
  }
});

test('no empty strings', () => {
  for (const lang of Object.keys(DICTIONARIES) as Lang[]) {
    for (const [k, v] of Object.entries(DICTIONARIES[lang])) assert.ok(v.trim().length > 0, `${lang}: ${k}`);
  }
});

test('plural selection and interpolation', () => {
  assert.equal(translate('en', 'meeting.speakers', { count: 1 }), '1 speaker');
  assert.equal(translate('en', 'meeting.speakers', { count: 3 }), '3 speakers');
  assert.equal(translate('sk', 'meeting.speakers', { count: 1 }), '1 rečník');
  assert.equal(translate('sk', 'meeting.speakers', { count: 3 }), '3 rečníci');
  assert.equal(translate('sk', 'meeting.speakers', { count: 5 }), '5 rečníkov');
  assert.equal(translate('en', 'export.saved', { name: 'notes.md' }), 'Saved to notes.md');
});

test('stubs fall back to English per key', () => {
  assert.equal(translate('de', 'home.drop.title'), 'Aufnahme hierher ziehen');
  assert.equal(translate('de', 'consent.title'), 'Before you record');
});

test('language follows the system unless chosen', () => {
  assert.equal(resolveLang('system', ['sk-SK', 'en-US']), 'sk');
  assert.equal(resolveLang('system', ['fr-FR']), 'en');
  assert.equal(resolveLang('system', ['de-AT']), 'de');
  assert.equal(resolveLang('en', ['sk-SK']), 'en');
});
