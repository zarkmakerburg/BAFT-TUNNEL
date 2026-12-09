import { useCallback, useEffect, useState } from 'react';
import { useApp } from '../app';
import { Banner, Card, Confirm, Empty, Field, Ltr, Pill, Skeleton, Table } from '../components/ui';
import { fmtDate, fmtNum } from '../derive';
import { ACCOUNT_ROLES, accountOutcome, accountsList, canManageAccounts, isLastEnabledOwner, type Account } from '../operators-view.mjs';

type Pending = { kind: 'disable' | 'enable' | 'revoke'; operator: string };

/**
 * Operator accounts (ADR-0061). `GET /v1/operators` is owner-only, so a lower role sees the
 * Agent's own 403 and no controls. Every change is a request the Agent decides; the panel only
 * shows the answer, including the last-owner refusal.
 */
export function Operators() {
  const { t, lang, call, role, toast, hold } = useApp();
  const [accounts, setAccounts] = useState<Account[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [form, setForm] = useState({ operator: '', role: 'operator', password: '' });
  const [formErr, setFormErr] = useState('');
  const manage = canManageAccounts(role);

  const load = useCallback(async () => {
    setLoading(true);
    setError('');
    try {
      const r = await call('GET', '/v1/operators');
      if (r.status === 200) {
        const parsed = accountsList(r.body);
        setAccounts(parsed.accounts);
        if (parsed.error) setError(t('acc.err.shape'));
      } else if (r.status === 403) {
        setAccounts(null);
        setError(t('acc.owner.only'));
      } else if (r.status === 503) {
        setAccounts(null);
        setError(t('auth.err.nostore'));
      } else {
        setAccounts(null);
        setError(t('acc.err'));
      }
    } catch {
      setAccounts(null);
      setError(t('acc.err'));
    } finally {
      setLoading(false);
    }
  }, [call, t]);

  useEffect(() => { void load(); }, [load]);

  const send = async (path: string, body: unknown, okText: string) => {
    setBusy(true);
    hold(true);
    try {
      const r = await call('POST', path, body);
      const outcome = accountOutcome(r);
      if (outcome.ok) {
        toast(okText, 'ok');
        await load();
        return true;
      }
      setError(outcome.reason || t('acc.err'));
      return false;
    } catch {
      setError(t('acc.err'));
      return false;
    } finally {
      hold(false);
      setBusy(false);
    }
  };

  const changeRole = async (operator: string, next: string) => {
    if (!manage) return;
    await send('/v1/operators/role', { operator, role: next }, t('acc.saved'));
  };

  const act = async (p: Pending) => {
    if (p.kind === 'revoke') await send('/v1/operators/revoke', { operator: p.operator }, t('acc.revoked'));
    else await send('/v1/operators/disable', { operator: p.operator, disabled: p.kind === 'disable' }, t('acc.saved'));
  };

  const create = async () => {
    setFormErr('');
    if (!/^[a-z0-9][a-z0-9._-]{0,31}$/.test(form.operator)) { setFormErr(t('acc.badname')); return; }
    if (form.password.length < 12) { setFormErr(t('acc.badpassword')); return; }
    const ok = await send('/v1/operators', { operator: form.operator, role: form.role, password: form.password }, t('acc.created'));
    if (ok) setForm({ operator: '', role: 'operator', password: '' });
  };

  const rows = accounts ?? [];
  return (
    <div className="stack">
      <Card title={t('acc.title')} action={<button type="button" className="ghost" onClick={() => void load()}>{t('ops.refresh')}</button>}>
        <p className="sub">{t('acc.note')}</p>
        {error && <Banner kind="bad" title={t('acc.err.title')}><p>{error}</p></Banner>}
        {loading && !accounts ? <Skeleton /> : null}
        {!loading && !error && rows.length === 0 ? <Empty>{t('acc.empty')}</Empty> : null}
        {rows.length > 0 && (
          <Table caption={t('acc.title')} cols={['acc.col.operator', 'acc.col.role', 'acc.col.state', 'acc.col.sessions', 'acc.col.created', 'acc.col.actions'].map((k) => t(k))}
            rows={rows.map((a) => [
              <Ltr key="o">{a.operator}</Ltr>,
              manage
                ? <select key="r" aria-label={t('acc.col.role')} value={a.role} disabled={busy} onChange={(e) => void changeRole(a.operator, e.target.value)}>
                    {ACCOUNT_ROLES.map((r) => <option key={r} value={r}>{t('role.' + r)}</option>)}
                  </select>
                : t('role.' + a.role) === 'role.' + a.role ? <Ltr key="r">{a.role}</Ltr> : t('role.' + a.role),
              <Pill key="s" kind={a.disabled ? 'bad' : a.locked ? 'warn' : 'ok'}>
                {a.disabled ? t('acc.state.disabled') : a.locked ? t('acc.state.locked') : t('acc.state.active')}
              </Pill>,
              fmtNum(lang, a.activeSessions, 0),
              a.created === null ? '—' : fmtDate(lang, a.created),
              manage
                ? <span key="a" className="row">
                    <button type="button" className="ghost" disabled={busy || isLastEnabledOwner(rows, a.operator)} onClick={() => setPending({ kind: a.disabled ? 'enable' : 'disable', operator: a.operator })}>
                      {a.disabled ? t('acc.enable') : t('acc.disable')}
                    </button>
                    <button type="button" className="ghost" disabled={busy || a.activeSessions === 0} onClick={() => setPending({ kind: 'revoke', operator: a.operator })}>{t('acc.revoke')}</button>
                  </span>
                : '—',
            ])} />
        )}
        {rows.some((a) => isLastEnabledOwner(rows, a.operator)) && <p className="sub">{t('acc.lastowner')}</p>}
      </Card>
      {manage && (
        <Card title={t('acc.create.title')}>
          <p className="sub">{t('acc.create.note')}</p>
          <Field label={t('acc.col.operator')} hint={t('acc.namehint')}>
            {(p) => <input {...p} dir="ltr" autoComplete="off" value={form.operator} onChange={(e) => setForm({ ...form, operator: e.target.value.toLowerCase() })} />}
          </Field>
          <Field label={t('acc.col.role')}>
            {(p) => <select {...p} value={form.role} onChange={(e) => setForm({ ...form, role: e.target.value })}>
              {ACCOUNT_ROLES.map((r) => <option key={r} value={r}>{t('role.' + r)}</option>)}
            </select>}
          </Field>
          <Field label={t('ui.login.password')} error={formErr || undefined} hint={t('acc.passwordhint')}>
            {(p) => <input {...p} type="password" dir="ltr" autoComplete="new-password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} />}
          </Field>
          <button type="button" className="primary" disabled={busy || !form.operator || !form.password} onClick={() => void create()}>{t('acc.create')}</button>
        </Card>
      )}
      <Confirm
        open={pending !== null}
        title={pending?.kind === 'revoke' ? t('acc.confirm.revoke') : pending?.kind === 'disable' ? t('acc.confirm.disable') : t('acc.confirm.enable')}
        body={pending ? t('acc.confirm.body', { o: pending.operator }) : ''}
        okLabel={t('ui.confirm')}
        danger={pending?.kind !== 'enable'}
        onResult={(ok) => { const p = pending; setPending(null); if (ok && p) void act(p); }}
      />
    </div>
  );
}
