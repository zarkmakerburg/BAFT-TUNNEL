import { useCallback, useEffect, useState } from 'react';
import { useApp } from '../app';
import { Banner, CopyButton, Field, Ltr, Pill } from '../components/ui';
import { actionOutcome } from '../enroll-action.mjs';
import { expiryUtc, offersWithHistory, withExpiry } from '../enroll-offers.mjs';
import type { Kind } from '../derive';
import { offersFrom, type Offer, type OffersList } from '../enroll-view.mjs';

interface Secrets { id: string; node_id: string; join_offer: string; expires?: number }
const KIND: Record<string, Kind> = {
  'waiting-for-node': 'info',
  'needs-confirmation': 'warn',
  signing: 'info',
  'issued-unconfirmed': 'info',
  'awaiting-first-report': 'warn',
  enrolled: 'ok',
  closed: 'unknown',
  expired: 'warn',
  unlisted: 'unknown',
};

/** Add server, Path A (ADR-0051): one-time offer, the operator compares the fingerprint the new node prints with the one the Agent derived and types it to sign. The Join code is shown once. */
export function AddServer() {
  const { t, call, toast } = useApp();
  const [nodeId, setNodeId] = useState('');
  // Only what the Agent actually answered: `ok`, `unavailable` (404, no enrollment interface) or
  // `error`. A failed read keeps the last list but labels it stale; it never reads as "no offers".
  const [list, setList] = useState<OffersList>({ status: 'loading', offers: null, why: '' });
  const [secrets, setSecrets] = useState<Secrets | null>(null);
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    // No answer at all (Agent down, request aborted) is a failure to report, not an empty fleet.
    const r = await call('GET', '/v1/fleet/enroll').catch(() => null);
    setList((prev) => {
      const next = offersFrom(r, prev);
      if (next.status !== 'ok' || !next.offers) return next;
      // A successful read also ages each row against `expires` and keeps a row the Agent no
      // longer lists as unlisted, so a cancel is not read as the node having vanished.
      const fresh = withExpiry(next.offers, Math.floor(Date.now() / 1000));
      return { ...next, offers: offersWithHistory(fresh, prev.offers) };
    });
  }, [call]);
  useEffect(() => {
    void refresh();
    const h = window.setInterval(() => void refresh(), 5000);
    return () => window.clearInterval(h);
  }, [refresh]);

  const why = (r: { body?: any; status: number }): string => (r.body?.error ? String(r.body.error) : t('fail'));
  const create = async () => {
    setErr('');
    if (!/^[a-z0-9][a-z0-9-]{0,62}$/.test(nodeId)) { setErr(t('fleet.add.badid')); return; }
    setBusy(true);
    try {
      const r = await call('POST', '/v1/fleet/enroll/offer', { node_id: nodeId });
      if (r.status === 200) { setSecrets(r.body); setNodeId(''); void refresh(); } else setErr(why(r));
    } catch { setErr(t('fail')); }
    setBusy(false);
  };
  const confirm = async (o: Offer) => {
    setBusy(true);
    try {
      const r = await call('POST', '/v1/fleet/enroll/confirm', { id: o.id, fingerprint: (typed[o.id] ?? '').trim() });
      const out = actionOutcome(r);
      if (out.ok) toast(t('fleet.add.done'), 'ok');
      else toast(r.status === 503 ? t('fleet.add.nosigner') : out.reason, 'bad');
    } catch { toast(t('fail'), 'bad'); }
    setBusy(false);
    void refresh();
  };
  const deny = async (o: Offer) => {
    setBusy(true);
    try {
      const out = actionOutcome(await call('POST', '/v1/fleet/enroll/deny', { id: o.id }));
      toast(out.ok ? t('fleet.add.denied') : out.reason, out.ok ? 'ok' : 'bad');
    } catch { toast(t('fail'), 'bad'); }
    setBusy(false);
    void refresh();
  };

  if (list.status === 'loading') return <p className="muted">{t('fleet.add.loading')}</p>;
  if (list.status === 'unavailable' && !secrets) return <p className="muted">{t('fleet.add.unavail')}</p>;
  const offers = list.offers ?? [];
  const createdExpiry = expiryUtc(secrets?.expires);
  return (
    <div className="stack">
      {list.status === 'error' && (
        <Banner kind="bad" title={t('fleet.add.loadfail', { why: list.why || t('fail') })}
          action={<button type="button" className="ghost" onClick={() => void refresh()}>{t('ui.retry')}</button>}>
          {/* A kept list is only named if there is one; an empty last read has nothing to show. */}
          {offers.length > 0 && <p className="sub"><Pill kind="warn">{t('stale')}</Pill> {t('fleet.add.stale')}</p>}
        </Banner>
      )}
      {err && <Banner kind="warn">{err}</Banner>}
      <Field label={t('fleet.add.nodeid')} hint={t('fleet.add.nodeid.hint')}>
        {(p) => <input {...p} dir="ltr" value={nodeId} autoComplete="off" onChange={(e) => setNodeId(e.target.value.toLowerCase())} />}
      </Field>
      <button type="button" className="primary" disabled={busy || !nodeId} onClick={() => void create()}>{t('fleet.add.create')}</button>
      {secrets && (
        <Banner kind="info" title={t('fleet.add.secrets', { id: secrets.node_id })}
          action={<button type="button" className="ghost" onClick={() => setSecrets(null)}>{t('fleet.add.hide')}</button>}>
          <p>{t('fleet.add.once')}</p>
          {/* The run note quotes the offer by id and expiry; both come from this one response. */}
          <p className="muted">{t('fleet.enr.id')}: <Ltr><code>{secrets.id}</code></Ltr>
            {createdExpiry ? <> · {t('fleet.enr.expires')} <Ltr>{createdExpiry}</Ltr></> : null}</p>
          <div className="row"><Ltr><code>{secrets.join_offer}</code></Ltr><CopyButton text={secrets.join_offer} label={t('fleet.add.copy.offer')} /></div>
        </Banner>
      )}
      {offers.length > 0 && (
        <ul className="list">
          {offers.map((o) => {
            const expiry = expiryUtc(o.expires);
            return (
            <li key={o.id}>
              <div className="row"><Ltr>{o.node_id}</Ltr> <Pill kind={KIND[o.state] ?? 'unknown'}>{t('fleet.enr.' + (KIND[o.state] ? o.state : 'closed'))}</Pill></div>
              <p className="muted">{t('fleet.enr.id')}: <Ltr><code>{o.id}</code></Ltr>
                {expiry ? <> · {t('fleet.enr.expires')} <Ltr>{expiry}</Ltr></> : null}</p>
              {o.state === 'waiting-for-node' && <p className="muted">{t('fleet.enr.waiting')}</p>}
              {o.state === 'expired' && <p className="muted">{t('fleet.enr.expired.hint')}</p>}
              {o.state === 'unlisted' && <p className="muted">{t('fleet.enr.unlisted.hint')}</p>}
              {o.state === 'needs-confirmation' && (
                <>
                  <p className="muted">{t('fleet.enr.type')}</p>
                  {o.fingerprint && (
                    <>
                      <p className="muted">{t('fleet.enr.fp.hub')}</p>
                      <div className="row"><Ltr><code>{o.fingerprint}</code></Ltr><CopyButton text={o.fingerprint} label={t('fleet.add.copy.fp')} /></div>
                    </>
                  )}
                  <Pill kind="info">{t('fleet.enr.preview')}</Pill>
                  <Field label={t('fleet.enr.fp')}>
                    {(p) => <input {...p} dir="ltr" value={typed[o.id] ?? ''} autoComplete="off" onChange={(e) => setTyped({ ...typed, [o.id]: e.target.value })} />}
                  </Field>
                  <button type="button" className="primary" disabled={busy || !(typed[o.id] ?? '').trim()} onClick={() => void confirm(o)}>{t('fleet.enr.confirm')}</button>
                </>
              )}
              {(o.state === 'waiting-for-node' || o.state === 'needs-confirmation') && (
                <button type="button" className="ghost" disabled={busy} onClick={() => void deny(o)}>{t('fleet.enr.deny')}</button>
              )}
            </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
