import { useEffect, useState } from 'react';
import { useApp } from '../app';
import { Banner, CopyButton, Field, Ltr, Pill } from '../components/ui';
import { actionOutcome } from '../enroll-action.mjs';
import { canActOnOffer, expiryUtc, offersWithHistory, validExpiry, withExpiry } from '../enroll-offers.mjs';
import type { Kind } from '../derive';
import { offersFrom, pollOffers, type Offer, type OffersList } from '../enroll-view.mjs';

interface Secrets { id: string; node_id: string; join_offer: string; expires: number }
const nowSeconds = () => Math.floor(Date.now() / 1000);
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
  const [retry, setRetry] = useState(0);
  const [now, setNow] = useState(nowSeconds);

  useEffect(() => {
    if (busy) return;
    return pollOffers(() => call('GET', '/v1/fleet/enroll'), (r) => {
      setNow(nowSeconds());
      setList((prev) => {
        const next = offersFrom(r, prev);
        if (next.status !== 'ok' || !next.offers) return next;
        return { ...next, offers: offersWithHistory(next.offers, prev.offers) };
      });
    });
  }, [call, busy, retry]);

  // Expiry still advances if the Agent stops answering.
  useEffect(() => {
    let next = secrets?.expires ?? Infinity;
    for (const o of list.offers ?? []) {
      if (!o.unlisted && o.state !== 'enrolled' && o.expires && o.expires >= now) next = Math.min(next, o.expires);
    }
    if (!Number.isFinite(next)) return;
    const delay = Math.min((next + 1) * 1000 - Date.now(), 2_147_483_647);
    const h = window.setTimeout(() => setNow(nowSeconds()), delay);
    return () => window.clearTimeout(h);
  }, [secrets, list.offers, now]);
  // A consumed, withdrawn or expired code can no longer be shared.
  useEffect(() => {
    if (!secrets) return;
    const offer = list.offers?.find((o) => o.id === secrets.id);
    if (now > secrets.expires || list.status === 'unavailable' ||
        (list.status === 'ok' && (offer?.state !== 'waiting-for-node' || offer.unlisted))) setSecrets(null);
  }, [list, now, secrets]);

  const finish = () => {
    // Keep pre-write rows read-only until the next poll returns, including after a lost answer.
    setList((prev) => ({ ...prev, status: 'loading', why: '' }));
    setBusy(false);
  };

  const why = (r: { body?: any; status: number }): string => (r.body?.error ? String(r.body.error) : t('fail'));
  const create = async () => {
    setErr('');
    if (!/^[a-z0-9][a-z0-9-]{0,62}$/.test(nodeId)) { setErr(t('fleet.add.badid')); return; }
    setBusy(true);
    try {
      const r = await call('POST', '/v1/fleet/enroll/offer', { node_id: nodeId });
      if (r.status === 200 && r.body?.error == null && r.body?.node_id === nodeId && typeof r.body.id === 'string' && r.body.id.trim() &&
          typeof r.body.join_offer === 'string' && r.body.join_offer.trim() &&
          validExpiry(r.body.expires) && nowSeconds() <= r.body.expires) {
        setSecrets(r.body);
        setNodeId('');
      } else setErr(why(r));
    } catch { setErr(t('fail')); }
    finally { finish(); }
  };
  const confirm = async (o: Offer) => {
    const fingerprint = (typed[o.id] ?? '').trim();
    if (busy || !fingerprint || !canActOnOffer(list, o, 'confirm', nowSeconds())) return;
    setBusy(true);
    try {
      const r = await call('POST', '/v1/fleet/enroll/confirm', { id: o.id, fingerprint });
      const out = actionOutcome(r, 'confirm');
      if (out.ok) toast(t('fleet.add.issued'), 'ok');
      else toast(r.status === 503 ? t('fleet.add.nosigner') : out.reason, 'bad');
    } catch { toast(t('fail'), 'bad'); }
    finally { finish(); }
  };
  const deny = async (o: Offer) => {
    if (busy || !canActOnOffer(list, o, 'deny', nowSeconds())) return;
    setBusy(true);
    try {
      const r = await call('POST', '/v1/fleet/enroll/deny', { id: o.id });
      const out = actionOutcome(r, 'deny');
      if (out.ok && secrets?.id === o.id) setSecrets(null);
      toast(out.ok ? t('fleet.add.denied') : out.reason, out.ok ? 'ok' : 'bad');
    } catch { toast(t('fail'), 'bad'); }
    finally { finish(); }
  };

  if (list.status === 'loading' && !list.offers && !secrets) return <p className="muted">{t('fleet.add.loading')}</p>;
  if (list.status === 'unavailable' && !secrets) return <p className="muted">{t('fleet.add.unavail')}</p>;
  const offers = withExpiry(list.offers, now);
  const createdExpiry = expiryUtc(secrets?.expires);
  return (
    <div className="stack">
      {list.status === 'error' && (
        <Banner kind="bad" title={t('fleet.add.loadfail', { why: list.why || t('fail') })}
          action={<button type="button" className="ghost" disabled={busy} onClick={() => setRetry((n) => n + 1)}>{t('ui.retry')}</button>}>
          {/* A kept list is only named if there is one; an empty last read has nothing to show. */}
          {offers.length > 0 && <p className="sub"><Pill kind="warn">{t('stale')}</Pill> {t('fleet.add.stale')}</p>}
        </Banner>
      )}
      {err && <Banner kind="warn">{err}</Banner>}
      {list.status === 'loading' && <p className="muted">{t('fleet.add.loading')}</p>}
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
            const canDeny = canActOnOffer(list, o, 'deny', now);
            return (
            <li key={o.id}>
              <div className="row"><Ltr>{o.node_id}</Ltr> <Pill kind={KIND[o.state] ?? 'unknown'}>{t('fleet.enr.' + (KIND[o.state] ? o.state : 'closed'))}</Pill></div>
              <p className="muted">{t('fleet.enr.id')}: <Ltr><code>{o.id}</code></Ltr>
                {expiry ? <> · {t('fleet.enr.expires')} <Ltr>{expiry}</Ltr></> : null}</p>
              {o.state === 'waiting-for-node' && canDeny && <p className="muted">{t('fleet.enr.waiting')}</p>}
              {o.state === 'expired' && <p className="muted">{t('fleet.enr.expired.hint')}</p>}
              {o.state === 'unlisted' && <p className="muted">{t('fleet.enr.unlisted.hint')}</p>}
              {canActOnOffer(list, o, 'confirm', now) && (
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
              {canDeny && (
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
