import { useState } from 'react';
import { useApp } from '../app';
import { Icon, Mark } from '../components/icons';

export function LangButton() {
  const { lang, setLang, t } = useApp();
  const other = lang === 'fa' ? 'en' : 'fa';
  const otherLabel = other === 'en' ? 'انگلیسی' : 'فارسی';
  return (
    <button type="button" className="ghost lang-btn" lang={other} aria-label={t('ui.lang.switch', { l: otherLabel })} onClick={() => setLang(other)}>
      <Icon name="globe" /><span>{otherLabel}</span>
    </button>
  );
}

type Mode = 'operator' | 'token';

/**
 * Two ways in, both on the Agent's own API (ADR-0061): an operator account with a password, or the
 * Agent token. The password is sent once to `POST /v1/auth/login` and never stored; the session
 * token that comes back is kept in session storage only.
 */
export function Login() {
  const { t, signIn, signInOperator } = useApp();
  const [mode, setMode] = useState<Mode>('operator');
  const [operator, setOperator] = useState('');
  const [password, setPassword] = useState('');
  const [value, setValue] = useState('');
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);

  const goOperator = async () => {
    const name = operator.trim();
    if (!name || !password) { setErr(t('ui.login.empty')); return; }
    setBusy(true);
    setErr('');
    const r = await signInOperator(name, password);
    setBusy(false);
    setPassword('');
    if (!r.ok) setErr(t(r.key ?? 'fail', r.vars));
  };

  const goToken = async () => {
    const tok = value.trim();
    if (!tok) { setErr(t('ui.login.empty')); return; }
    setBusy(true);
    setErr('');
    const r = await signIn(tok);
    setBusy(false);
    if (r !== 'ok') setErr(r === 'bad' ? t('badtoken') : r === 'offline' ? t('ui.login.offline') : t('fail'));
  };

  return (
    <main className="login">
      <form className="card login-card" onSubmit={(e) => { e.preventDefault(); void (mode === 'operator' ? goOperator() : goToken()); }}>
        <div className="brand"><Mark /><span className="brand-name">{t('app')}</span></div>
        <p className="sub">{mode === 'operator' ? t('ui.login.lead.operator') : t('ui.login.lead')}</p>
        <div className="segmented" role="group" aria-label={t('ui.login.mode')}>
          <button type="button" aria-pressed={mode === 'operator'} onClick={() => { setMode('operator'); setErr(''); }}>{t('ui.login.mode.operator')}</button>
          <button type="button" aria-pressed={mode === 'token'} onClick={() => { setMode('token'); setErr(''); }}>{t('ui.login.mode.token')}</button>
        </div>
        {mode === 'operator' ? (
          <>
            <label className="field" htmlFor="operator"><span>{t('ui.login.operator')}</span></label>
            <input id="operator" type="text" autoComplete="username" dir="ltr" autoFocus value={operator} onChange={(e) => setOperator(e.target.value)} />
            <label className="field" htmlFor="password"><span>{t('ui.login.password')}</span></label>
            <input id="password" type="password" autoComplete="current-password" dir="ltr" value={password} onChange={(e) => setPassword(e.target.value)} aria-describedby="password-hint" />
            <p className="sub" id="password-hint">{t('ui.login.password.hint')}</p>
          </>
        ) : (
          <>
            <label className="field" htmlFor="token"><span>{t('token')}</span></label>
            <input id="token" type="password" autoComplete="off" dir="ltr" autoFocus value={value} onChange={(e) => setValue(e.target.value)} aria-describedby="token-hint" />
            <p className="sub" id="token-hint">{t('ui.login.hint')}</p>
          </>
        )}
        <button className="primary" type="submit" disabled={busy}>{t('connect')}</button>
        {err && <p className="fielderr" role="alert">{err}</p>}
        <div className="login-foot"><LangButton /></div>
      </form>
    </main>
  );
}
