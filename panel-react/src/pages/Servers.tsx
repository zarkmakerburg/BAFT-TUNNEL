import { useApp } from '../app';
import { useData } from '../feed-context';
import { certView } from '../cert-view.mjs';
import { crlView } from '../crl-view.mjs';
import { ago, conf, fmtNum, life, listenState, roleLabel, stats, tunnelState } from '../derive';
import { Card, KV, Ltr, Pill } from '../components/ui';
import { CapPill, Flag, HostTunnels } from './parts';

/** This node plus the configured peer. The peer is never observed remotely, and the UI says so. */
export function Servers() {
  const { t, lang } = useApp();
  const { data: d, fetchedAt } = useData();
  if (!d?.status) return null;
  const s = d.status, c = conf(d), sec = d.security ?? {}, st = stats(d);
  const engines = ((d.engines?.engines ?? []) as any[]).map((e) => e.id).join(', ');
  const ls = s.tunnel ? tunnelState(s.tunnel, t) : listenState(s, t);
  const cert = certView(sec);
  const certNext = cert.needsAction ? <p className="muted">{t('cert.next.' + cert.state)}</p> : null;
  const crl = crlView(sec);
  const trust = sec.tls === false
    ? <p className="muted">{t('trust.noise')}</p>
    : d.meta.security !== 'ok' && d.meta.security !== undefined
      ? <p className="muted">{t('ui.err.security')}</p>
      : (
        <>
          <KV rows={[
            [t('trust.pin'), <Flag key="p" v={c.peer_certificate_pin_configured} bad="warn" />],
            [t('trust.ca'), <Flag key="c" v={c.ca_file_present} bad="bad" />],
            [t('trust.certfile'), <Flag key="f" v={c.certificate_file_present} bad="bad" />],
            [t('f.cert'), <span key="cert" className="row"><Pill kind={cert.kind}>{t('cert.state.' + cert.state)}</Pill> <span className="muted">{life(sec.certificate_seconds_remaining, lang, t) ?? t('unknown')}</span></span>],
            [t('f.crl'), sec.crl_error ? (
              <span key="crl" className="row">
                <Pill kind="bad">{t('crl.refused')}</Pill>
                <span className="muted" data-crl-reason="1">{sec.crl_error}</span>
                <span className="muted">{t('crl.next')}: </span>
                <span className="muted" data-crl-next="1">{sec.crl_next ?? '—'}</span>
              </span>
            ) : (
              <span key="crl" className="row"><Pill kind={crl.kind}>{t('crl.state.' + crl.state)}</Pill> <span className="muted">{life(sec.crl_seconds_remaining, lang, t) ?? t('unknown')}</span></span>
            )],
            [t('f.keysrc'), c.private_key_source ?? '—'],
          ]} />
          {certNext}
          {crl.needsAction && <p className="muted">{t('crl.next.' + crl.state)}</p>}
        </>
      );
  const role = c.mode ? roleLabel(c.mode, c.direction, t) : '—';
  // A median without a sample count is not 0% availability; the missing side stays unknown.
  const avail = st.avail == null ? t('unknown') : `${fmtNum(lang, st.avail, 1)}%`;
  const diag = st.med == null
    ? t('unknown')
    : `${t('f.latency')}: ${fmtNum(lang, st.med, 2)} ms · ${t('f.avail')}: ${avail}`;
  return (
    <div className="stack">
      <p className="muted">{t('servers.note')}</p>
      <div className="grid cols-2">
        <section className="card res">
          <div className="head">
            <div><div className="title"><Ltr>{c.local_identity}</Ltr></div><div className="sub">{t('servers.this')} · {role}</div></div>
            <Pill kind={ls.k}>{ls.l}</Pill>
          </div>
          <p className="sub">{t('state.why.local')}</p>
          <KV rows={[
            [t('f.lastseen'), t('checked', { ago: ago(lang, t, fetchedAt) })],
            [t('f.version'), <Ltr key="v">{'v' + s.version}</Ltr>],
            [t('f.engine'), <Ltr key="e">{s.engine}</Ltr>],
            [t('f.diag'), diag],
          ]} />
          <hr className="sep" />
          <h3>{t('f.caps')}</h3>
          <ul className="list">
            <li>{t('cap.engines', { l: engines || '—' })}</li>
            <li>{t('cap.audit')}: <CapPill state={d.meta.audit} /></li>
            <li>{t('cap.desired')}: <CapPill state={d.meta.desired} /></li>
          </ul>
          <p className="sub">{t('cap.setup.note')}</p>
          <hr className="sep" />
          <h3>{t('f.trust')}</h3>
          {trust}
        </section>
        <section className="card res">
          <div className="head">
            <div><div className="title"><Ltr>{c.peer_identity}</Ltr></div><div className="sub">{t('servers.peer')}</div></div>
            <Pill kind="unknown">{t('state.unknown')}</Pill>
          </div>
          <p className="sub">{t('servers.peer.note')}</p>
          <KV rows={[[t('f.lastseen'), t('notobserved')], [t('f.version'), t('unknown')], [t('f.caps'), t('unknown')]]} />
        </section>
      </div>
      <HostTunnels d={d} />
      <Card title={t('fleet.title')}>
        <p className="sub">{t('fleet.note')}</p>
        <KV rows={[[t('fleet.hub'), <Pill key="h" kind="unknown">{t('fleet.hub.none')}</Pill>], [t('fleet.nodes'), t('fleet.nodes.none')]]} />
        <p className="sub">{t('fleet.add')}</p>
      </Card>
    </div>
  );
}
