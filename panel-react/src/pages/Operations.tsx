import { useCallback, useEffect, useRef, useState } from 'react';
import { useApp } from '../app';
import { Banner, Card, Dialog, Empty, Ltr, Pill, Skeleton, Table } from '../components/ui';
import { fmtDate, fmtNum } from '../derive';
import { OP_KINDS, OP_STATES, PAGE_SIZES, durationSeconds, operationsPage, operationsQuery, resultSummary, stateKind } from '../operations-view.mjs';

/**
 * The node's own operation ledger (ADR-0060 decision 4). Every row is a record the Agent wrote;
 * nothing here is derived from a request the panel sent. `interrupted` means the Agent stopped
 * before the work finished, so the outcome is unknown and is shown as such.
 */
export function Operations() {
  const { t, lang, call } = useApp();
  const [kind, setKind] = useState('');
  const [state, setState] = useState('');
  const [target, setTarget] = useState('');
  const [since, setSince] = useState('');
  const [until, setUntil] = useState('');
  const [limit, setLimit] = useState(25);
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<ReturnType<typeof operationsPage> | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [detail, setDetail] = useState<any | null>(null);
  const gen = useRef(0);

  const load = useCallback(async () => {
    const mine = ++gen.current;
    setLoading(true);
    setError('');
    const query = operationsQuery({ limit, offset, kind, state, target, since, until });
    try {
      const r = await call('GET', `/v1/operations?${query}`);
      if (mine !== gen.current) return;
      if (r.status === 200) {
        const parsed = operationsPage(r.body);
        setPage(parsed);
        if (parsed.error) setError(t('ops.err.shape'));
      } else if (r.status === 404) {
        setPage(null);
        setError(t('ops.disabled'));
      } else if (r.status === 403) {
        setPage(null);
        setError(t('auth.err.forbidden'));
      } else {
        setPage(null);
        setError(t('ops.err'));
      }
    } catch {
      if (mine === gen.current) { setPage(null); setError(t('ops.err')); }
    } finally {
      if (mine === gen.current) setLoading(false);
    }
  }, [call, limit, offset, kind, state, target, since, until, t]);

  useEffect(() => { void load(); }, [load]);

  const reset = () => { setKind(''); setState(''); setTarget(''); setSince(''); setUntil(''); setOffset(0); };
  const rows = page?.items ?? [];
  const total = page?.total ?? 0;
  const from = total === 0 ? 0 : (page?.offset ?? 0) + 1;
  const to = (page?.offset ?? 0) + rows.length;

  return (
    <div className="stack">
      <Card title={t('ops.title')} action={<button type="button" className="ghost" onClick={() => void load()}>{t('ops.refresh')}</button>}>
        <p className="sub">{t('ops.note')}</p>
        <div className="toolbar">
          <div className="field inline"><label htmlFor="ops-kind">{t('ops.filter.kind')}</label>
            <select id="ops-kind" value={kind} onChange={(e) => { setKind(e.target.value); setOffset(0); }}>
              <option value="">{t('filter.all')}</option>
              {OP_KINDS.map((k) => <option key={k} value={k}>{t('ops.kind.' + k)}</option>)}
            </select></div>
          <div className="field inline"><label htmlFor="ops-state">{t('ops.filter.state')}</label>
            <select id="ops-state" value={state} onChange={(e) => { setState(e.target.value); setOffset(0); }}>
              <option value="">{t('filter.all')}</option>
              {OP_STATES.map((s) => <option key={s} value={s}>{t('ops.state.' + s)}</option>)}
            </select></div>
          <div className="field inline"><label htmlFor="ops-target">{t('ops.filter.target')}</label>
            <input id="ops-target" type="text" dir="ltr" value={target} onChange={(e) => { setTarget(e.target.value); setOffset(0); }} /></div>
          <div className="field inline"><label htmlFor="ops-since">{t('ops.filter.since')}</label>
            <input id="ops-since" type="date" value={since} onChange={(e) => { setSince(e.target.value); setOffset(0); }} /></div>
          <div className="field inline"><label htmlFor="ops-until">{t('ops.filter.until')}</label>
            <input id="ops-until" type="date" value={until} onChange={(e) => { setUntil(e.target.value); setOffset(0); }} /></div>
          <div className="field inline"><label htmlFor="ops-limit">{t('ops.filter.limit')}</label>
            <select id="ops-limit" value={limit} onChange={(e) => { setLimit(Number(e.target.value)); setOffset(0); }}>
              {PAGE_SIZES.map((n) => <option key={n} value={n}>{fmtNum(lang, n, 0)}</option>)}
            </select></div>
          <button type="button" className="ghost" onClick={reset}>{t('ops.filter.reset')}</button>
        </div>
        {error && <Banner kind="bad" title={t('ops.err.title')} action={<button type="button" onClick={() => void load()}>{t('ui.retry')}</button>}><p>{error}</p></Banner>}
        {loading && !page ? <Skeleton /> : null}
        {!loading && !error && rows.length === 0 ? <Empty>{t('ops.empty')}</Empty> : null}
        {rows.length > 0 && (
          <>
            <Table caption={t('ops.title')} cols={['ops.col.id', 'ops.col.kind', 'ops.col.target', 'ops.col.state', 'ops.col.started', 'ops.col.duration', 'ops.col.detail'].map((k) => t(k))}
              rows={rows.map((r) => [
                <button key="id" type="button" className="link" onClick={() => setDetail(r)}><Ltr>{String(r.id).slice(0, 8)}</Ltr></button>,
                t('ops.kind.' + r.kind) === 'ops.kind.' + r.kind ? <Ltr key="k">{String(r.kind)}</Ltr> : t('ops.kind.' + r.kind),
                r.target ? <Ltr key="t">{String(r.target)}</Ltr> : '—',
                <Pill key="s" kind={stateKind(r.state)}>{t('ops.state.' + r.state) === 'ops.state.' + r.state ? String(r.state) : t('ops.state.' + r.state)}</Pill>,
                typeof r.started_unix === 'number' ? fmtDate(lang, r.started_unix) : '—',
                durationSeconds(r) === null ? '—' : t('ops.duration', { s: fmtNum(lang, durationSeconds(r) as number, 0) }),
                resultSummary(r) ? <Ltr key="d">{resultSummary(r)}</Ltr> : '—',
              ])} />
            <div className="toolbar">
              <span className="sub">{t('ops.page', { from: fmtNum(lang, from, 0), to: fmtNum(lang, to, 0), total: fmtNum(lang, total, 0) })}</span>
              <button type="button" className="ghost" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - limit))}>{t('ops.prev')}</button>
              <button type="button" className="ghost" disabled={page?.nextOffset == null} onClick={() => setOffset(page?.nextOffset ?? offset)}>{t('ops.next')}</button>
            </div>
          </>
        )}
      </Card>
      <Dialog open={detail !== null} onClose={() => setDetail(null)} label={t('ops.detail.title')}>
        {detail && (
          <div className="dlg">
            <h2>{t('ops.detail.title')}</h2>
            <dl className="kv">
              <dt>{t('ops.col.id')}</dt><dd><Ltr>{String(detail.id)}</Ltr></dd>
              <dt>{t('ops.col.kind')}</dt><dd><Ltr>{String(detail.kind)}</Ltr></dd>
              <dt>{t('ops.col.target')}</dt><dd>{detail.target ? <Ltr>{String(detail.target)}</Ltr> : '—'}</dd>
              <dt>{t('ops.col.state')}</dt><dd><Pill kind={stateKind(detail.state)}>{t('ops.state.' + detail.state) === 'ops.state.' + detail.state ? String(detail.state) : t('ops.state.' + detail.state)}</Pill></dd>
              <dt>{t('ops.col.started')}</dt><dd>{typeof detail.started_unix === 'number' ? fmtDate(lang, detail.started_unix) : '—'}</dd>
              <dt>{t('ops.col.updated')}</dt><dd>{typeof detail.updated_unix === 'number' ? fmtDate(lang, detail.updated_unix) : '—'}</dd>
              <dt>{t('ops.col.duration')}</dt><dd>{durationSeconds(detail) === null ? '—' : t('ops.duration', { s: fmtNum(lang, durationSeconds(detail) as number, 0) })}</dd>
              <dt>{t('ops.detail.idem')}</dt><dd>{detail.idempotency_key ? <Ltr>{String(detail.idempotency_key)}</Ltr> : '—'}</dd>
              <dt>{t('ops.col.detail')}</dt><dd>{resultSummary(detail) ? <Ltr>{resultSummary(detail)}</Ltr> : '—'}</dd>
            </dl>
            {detail.state === 'interrupted' && <Banner kind="warn"><p>{t('ops.interrupted.note')}</p></Banner>}
            {detail.state === 'failed' && <Banner kind="bad"><p>{t('ops.failed.note')}</p></Banner>}
            <h3>{t('ops.detail.result')}</h3>
            {detail.result ? <pre className="code" dir="ltr">{JSON.stringify(detail.result, null, 2)}</pre> : <p className="muted">{t('ops.detail.none')}</p>}
            <div className="row"><button type="button" onClick={() => setDetail(null)}>{t('ui.close')}</button></div>
          </div>
        )}
      </Dialog>
    </div>
  );
}
