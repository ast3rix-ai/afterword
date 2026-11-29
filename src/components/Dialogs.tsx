import { useState } from 'react';
import { Languages, Mic } from 'lucide-react';
import { useApp } from '../lib/context.tsx';
import { languageName } from '../lib/format.ts';
import { capitalize } from '../i18n/index.ts';
import { Select, useModal } from './ui.tsx';

export const NOTE_LANGUAGES = ['sk', 'cs', 'en', 'de', 'es', 'fr', 'pl', 'hu', 'uk', 'it', 'pt', 'ja', 'zh'];

export function ConsentDialog({ onCancel, onConfirm }: { onCancel(): void; onConfirm(): void }) {
  const { t } = useApp();
  const ref = useModal(onCancel);
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <div className="alert" role="alertdialog" aria-modal="true" aria-labelledby="consent-title" aria-describedby="consent-body" ref={ref}>
        <div className="alert-icon" aria-hidden>
          <Mic size={22} strokeWidth={1.7} />
        </div>
        <h2 id="consent-title">{t('consent.title')}</h2>
        <p id="consent-body">{t('consent.body')}</p>
        <div className="alert-actions">
          <button type="button" className="btn btn-secondary" onClick={onCancel}>
            {t('consent.cancel')}
          </button>
          <button type="button" className="btn btn-primary" onClick={onConfirm} data-autofocus>
            {t('consent.confirm')}
          </button>
        </div>
      </div>
    </div>
  );
}

export function TranslateDialog({ current, onCancel, onTranslate }: { current: string; onCancel(): void; onTranslate(lang: string): void }) {
  const { t } = useApp();
  const ref = useModal(onCancel);
  const options = NOTE_LANGUAGES.filter((l) => l !== current).map((l) => ({ value: l, label: capitalize(languageName(l, t)) }));
  const [lang, setLang] = useState(current === 'en' ? 'sk' : 'en');
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <div className="alert" role="dialog" aria-modal="true" aria-labelledby="tr-title" ref={ref}>
        <div className="alert-icon is-accent" aria-hidden>
          <Languages size={22} strokeWidth={1.7} />
        </div>
        <h2 id="tr-title">{t('translate.title')}</h2>
        <p>{t('translate.body')}</p>
        <div className="field">
          <Select label={t('translate.title')} value={lang} onChange={setLang} options={options} />
        </div>
        <div className="alert-actions">
          <button type="button" className="btn btn-secondary" onClick={onCancel}>
            {t('translate.cancel')}
          </button>
          <button type="button" className="btn btn-primary" onClick={() => onTranslate(lang)}>
            {t('translate.action')}
          </button>
        </div>
      </div>
    </div>
  );
}
