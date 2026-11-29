import React, { useEffect, useMemo, useState } from 'react';
import ReactDOM from 'react-dom/client';
import './styles/tokens.css';
import './styles/app.css';
import './styles/pill.css';
import './styles/print.css';
import { App } from './App.tsx';
import { Pill } from './components/Pill.tsx';
import { api } from './lib/api.ts';
import { makeT, resolveLang } from './i18n/index.ts';

const params = new URLSearchParams(location.search);
const theme = params.get('theme');
if (theme === 'dark' || theme === 'light') document.documentElement.dataset.theme = theme;

/** The recording pill window loads the same bundle with ?view=pill. */
function PillRoot() {
  const [pref, setPref] = useState('system');
  useEffect(() => {
    api.getSettings().then((s) => setPref(s.uiLanguage)).catch(() => {});
  }, []);
  const t = useMemo(() => makeT(resolveLang(pref, navigator.languages ?? [])), [pref]);
  return <Pill t={t} framed={!api.isTauri} />;
}

if (params.get('view') === 'pill' && api.isTauri) document.documentElement.classList.add('is-pill');

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>{params.get('view') === 'pill' ? <PillRoot /> : <App />}</React.StrictMode>,
);
