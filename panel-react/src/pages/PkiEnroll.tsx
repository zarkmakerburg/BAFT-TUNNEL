import { useEffect, useState } from 'react';
import { useApp } from '../app';
import { useData } from '../feed-context';
import { newKey } from '../api';
import { Card, KV, Ltr } from '../components/ui';
import {
  PEM_LIMITS,
  csrReceipt,
  csrRequestBody,
  installReceipt,
  installRequestBody,
  validatePem,
  type PkiPemKind,
} from '../pki-view.mjs';

type Operation = 'create' | 'read';

const ERROR_KEYS: Record<string, string> = {
  identity: 'pki.identityRequired',
  engine: 'pki.engine',
  request: 'pki.csrfail',
  receipt: 'pki.badReceipt',
  'private-key': 'pki.badPem',
  'multi-block': 'pki.badPem',
  'bad-pem': 'pki.badPem',
  empty: 'pki.fileEmpty',
  'too-large': 'pki.fileSize',
  confirm: 'pki.confirmRequired',
};

const fileFor = (node: string) => `${node.replace(/[^A-Za-z0-9._-]/g, '_') || 'node'}.csr`;

/**
 * Pre-Init certificate enrollment for tcp-tls/baft. The private key is created and kept by the
 * root PKI helper; this component only carries the CSR out and the signed public set back in.
 */
export function PkiEnroll({ node, serverName, engine }: { node: string; serverName: string; engine: string }) {
  const { t, call, hold, toast } = useApp();
  const { refresh } = useData();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [csr, setCsr] = useState<any>(null);
  const [leaf, setLeaf] = useState('');
  const [ca, setCa] = useState('');
  const [crl, setCrl] = useState('');
  const [confirmed, setConfirmed] = useState(false);
  const [receipt, setReceipt] = useState<any>(null);

  // A receipt belongs to the identity that produced it; changing the form must not carry it over.
  useEffect(() => {
    setError('');
    setCsr(null);
    setLeaf('');
    setCa('');
    setCrl('');
    setConfirmed(false);
    setReceipt(null);
  }, [node, serverName, engine]);

  const errorText = (code: string) => t(ERROR_KEYS[code] ?? 'pki.badPem');
  const apiError = (body: any, fallback: string) => body?.detail ?? body?.error ?? fallback;

  const requestCsr = async (operation: Operation) => {
    const requestId = newKey('ui-csr-');
    const built = csrRequestBody({ requestId, nodeId: node, serverName, engine, operation });
    if (!built.ok) { setError(errorText(built.code)); return; }
    setBusy(true); hold(true); setError('');
    try {
      const r = await call('POST', `/v1/pki/csr/${operation}`, built.body);
      if (r.status !== 200 && r.status !== 201) { setError(apiError(r.body, t('pki.csrfail'))); return; }
      const checked = csrReceipt(r.body, { requestId, nodeId: node, serverName, operation });
      if (!checked.ok) { setError(t('pki.invalidCsrReceipt')); return; }
      setCsr(checked.receipt);
      toast(t('pki.csrReady'), 'ok');
    } catch (e) {
      setError(e instanceof Error ? e.message : t('pki.csrfail'));
    } finally {
      setBusy(false); hold(false);
    }
  };

  const load = async (kind: PkiPemKind, file: File | undefined, set: (value: string) => void) => {
    setError('');
    set('');
    if (!file) return;
    if (file.size <= 0 || file.size > PEM_LIMITS[kind]) { setError(t('pki.fileSize')); return; }
    try {
      const checked = validatePem(await file.text(), kind);
      if (!checked.ok) { setError(errorText(checked.code)); return; }
      set(checked.pem);
    } catch {
      setError(t('pki.fileRead'));
    }
  };

  const install = async () => {
    const requestId = newKey('ui-cert-');
    const built = installRequestBody({
      requestId, nodeId: node, serverName,
      certificatePem: leaf, caPem: ca, crlPem: crl, confirm: confirmed,
    });
    if (!built.ok) { setError(errorText(built.code)); return; }
    setBusy(true); hold(true); setError('');
    try {
      const r = await call('POST', '/v1/pki/certificate/install', built.body);
      if (r.status !== 200) { setError(apiError(r.body, t('pki.installfail'))); return; }
      const checked = installReceipt(r.body, node);
      if (!checked.ok) { setError(t('pki.badReceipt')); return; }
      setReceipt(checked.receipt);
      setLeaf(''); setCa(''); setCrl(''); setConfirmed(false);
      refresh();
      toast(t('pki.installed'), 'ok');
    } catch (e) {
      setError(e instanceof Error ? e.message : t('pki.installfail'));
    } finally {
      setBusy(false); hold(false);
    }
  };

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(csr.csr_pem);
      toast(t('pki.copied'), 'ok');
    } catch {
      setError(t('pki.copyfail'));
    }
  };

  const download = () => {
    const url = URL.createObjectURL(new Blob([csr.csr_pem], { type: 'application/pkcs10' }));
    const a = document.createElement('a');
    a.href = url;
    a.download = fileFor(node);
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  const fileField = (kind: PkiPemKind, label: string, set: (value: string) => void) => (
    <label className="field">
      <span>{label}</span>
      <input
        type="file"
        accept=".pem,.crt,.cer,.crl,application/x-pem-file,text/plain"
        aria-label={label}
        onChange={(e) => void load(kind, e.target.files?.[0], set)}
      />
      {kind === 'leaf' && leaf ? <span className="sub">{t('pki.fileLoaded')}</span> : null}
      {kind === 'ca' && ca ? <span className="sub">{t('pki.fileLoaded')}</span> : null}
      {kind === 'crl' && crl ? <span className="sub">{t('pki.fileLoaded')}</span> : null}
    </label>
  );

  return (
    <Card title={t('pki.title')}>
      <p className="sub">{t('pki.intro')}</p>
      {reactIdentity(node, serverName, t)}
      {error && <p className="fielderr" role="alert">{error}</p>}

      {!csr ? (
        <div className="row">
          <button type="button" className="primary" disabled={busy} onClick={() => void requestCsr('create')}>
            {busy ? t('pki.working') : t('pki.create')}
          </button>
          <button type="button" disabled={busy} onClick={() => void requestCsr('read')}>
            {busy ? t('pki.working') : t('pki.recover')}
          </button>
        </div>
      ) : (
        <>
          <KV rows={[
            [t('pki.node'), <Ltr key="n">{csr.node_id}</Ltr>],
            [t('pki.san'), <Ltr key="s">{csr.expected_server_san}</Ltr>],
            [t('pki.keyFingerprint'), <Ltr key="f">{csr.public_key_sha256}</Ltr>],
          ]} />
          <label className="field">
            <span>{t('pki.csr')}</span>
            <textarea rows={6} readOnly dir="ltr" aria-label={t('pki.csr')} value={csr.csr_pem} />
          </label>
          <div className="row">
            <button type="button" onClick={() => void copy()}>{t('pki.copy')}</button>
            <button type="button" onClick={download}>{t('pki.download')}</button>
          </div>
          <h3>{t('pki.offlineTitle')}</h3>
          <p className="sub">{t('pki.offlineBody')}</p>
          <pre dir="ltr">{`scripts/pki/baft-pki.sh ${engine === 'baft' ? 'issue-baft-node' : 'issue-node'} CA_DIR ${node} CSR_FILE OUTPUT_DIR ${serverName}`}</pre>

          <h3>{t('pki.uploadTitle')}</h3>
          <p className="sub">{t('pki.uploadBody')}</p>
          {fileField('leaf', t('pki.leaf'), setLeaf)}
          {fileField('ca', t('pki.ca'), setCa)}
          {fileField('crl', t('pki.crl'), setCrl)}
          <label className="field">
            <span>{t('pki.confirm')}</span>
            <input type="checkbox" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />
          </label>
          <button type="button" className="primary" disabled={busy || !leaf || !ca || !crl || !confirmed} onClick={() => void install()}>
            {busy ? t('pki.working') : t('pki.install')}
          </button>
          {receipt && (
            <div className="banner info" role="status">
              <strong>{t('pki.installed')}</strong>
              <p>{t('pki.fingerprint')}: <Ltr>{receipt.certificate_sha256}</Ltr></p>
              <p>{t('pki.validUntil')}: <Ltr>{new Date(receipt.certificate_not_after * 1000).toISOString()}</Ltr></p>
              <p>{t('pki.crlRemaining')}: {receipt.crl_seconds_remaining}s</p>
              <p>{t('pki.noRestart')}</p>
            </div>
          )}
        </>
      )}
    </Card>
  );
}

function reactIdentity(node: string, serverName: string, t: (key: string) => string) {
  if (node.trim() && serverName.trim()) return null;
  return <p className="fielderr" role="alert">{t('pki.identityRequired')}</p>;
}
