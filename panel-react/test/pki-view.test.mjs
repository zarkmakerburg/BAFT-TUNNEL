import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  PEM_LIMITS,
  csrReceipt,
  csrRequestBody,
  expectedServerSan,
  installReceipt,
  installRequestBody,
  validatePem,
} from '../src/pki-view.mjs';

const CSR = '-----BEGIN CERTIFICATE REQUEST-----\nZmFrZQ==\n-----END CERTIFICATE REQUEST-----\n';
const CERT = '-----BEGIN CERTIFICATE-----\nZmFrZQ==\n-----END CERTIFICATE-----\n';
const CRL = '-----BEGIN X509 CRL-----\nZmFrZQ==\n-----END X509 CRL-----\n';
const ID = 'ui-csr-0123456789abcdef01234567';
const NODE = 'abroad-1';
const SAN = 'DNS:abroad.lab';

const csrOk = (over = {}) => ({
  result: 'created',
  operation: 'create_csr',
  request_id: ID,
  node_id: NODE,
  expected_server_san: SAN,
  public_key_sha256: 'a'.repeat(64),
  csr_pem: CSR,
  private_key_exported: false,
  ...over,
});

const installOk = (over = {}) => ({
  result: 'installed',
  node_id: NODE,
  certificate_sha256: 'b'.repeat(64),
  certificate_not_after: 1_800_000_000,
  crl_seconds_remaining: 7 * 24 * 3600,
  active_set: 'c'.repeat(64),
  service_restarted: false,
  private_key_exported: false,
  ...over,
});

test('the expected SAN is the Agent spelling for DNS and both IP families', () => {
  assert.deepEqual(expectedServerSan('abroad.lab'), { ok: true, san: 'DNS:abroad.lab' });
  assert.deepEqual(expectedServerSan('203.0.113.10'), { ok: true, san: 'IP:203.0.113.10' });
  assert.deepEqual(expectedServerSan('2001:db8::1'), { ok: true, san: 'IP:2001:db8::1' });
  assert.deepEqual(expectedServerSan('2001:0db8::1'), { ok: true, san: 'IP:2001:db8::1' });
  assert.deepEqual(expectedServerSan('::ffff:192.0.2.1'), { ok: true, san: 'IP:::ffff:192.0.2.1' });
  for (const bad of ['', '*.lab', 'bad_name', 'a..b', '-a.lab', '999.1.1.1']) {
    assert.equal(expectedServerSan(bad).ok, false, bad);
  }
});

test('a CSR request carries the engine, a fresh request id and confirm only for create', () => {
  const create = csrRequestBody({ requestId: ID, nodeId: NODE, serverName: 'abroad.lab', engine: 'tcp-tls', operation: 'create' });
  assert.equal(create.ok, true);
  assert.equal(create.body.confirm, true);
  assert.equal(create.body.engine, 'tcp-tls');
  assert.equal(create.body.server_name, 'abroad.lab');
  const read = csrRequestBody({ requestId: ID, nodeId: NODE, serverName: 'abroad.lab', engine: 'baft', operation: 'read' });
  assert.equal(read.ok, true);
  assert.equal('confirm' in read.body, false);
  assert.equal(csrRequestBody({ requestId: 'short', nodeId: NODE, serverName: 'abroad.lab', engine: 'baft', operation: 'create' }).ok, false);
  assert.equal(csrRequestBody({ requestId: ID, nodeId: NODE, serverName: 'abroad.lab', engine: 'noise-tcp', operation: 'create' }).ok, false);
  assert.equal(csrRequestBody({ requestId: ID, nodeId: NODE, serverName: '*.lab', engine: 'baft', operation: 'create' }).ok, false);
});

test('a CSR receipt must describe this request, node and SAN and must not leak a key', () => {
  const expected = { requestId: ID, nodeId: NODE, serverName: 'abroad.lab', operation: 'create' };
  assert.equal(csrReceipt(csrOk(), expected).ok, true);
  const read = csrReceipt(csrOk({ result: 'retrieved', operation: 'read_csr' }), { ...expected, operation: 'read' });
  assert.equal(read.ok, true);
  for (const bad of [
    csrOk({ result: 'retrieved' }),
    csrOk({ operation: 'read_csr' }),
    csrOk({ request_id: 'ui-csr-other' }),
    csrOk({ node_id: 'other' }),
    csrOk({ expected_server_san: 'DNS:other.lab' }),
    csrOk({ private_key_exported: true }),
    csrOk({ public_key_sha256: 'A'.repeat(64) }),
    csrOk({ csr_pem: 'not a csr' }),
    csrOk({ csr_pem: `${CSR}${CSR}` }),
    null,
  ]) {
    assert.equal(csrReceipt(bad, expected).ok, false, JSON.stringify(bad));
  }
});

test('PEM input is exactly one bounded public block and private keys are refused', () => {
  assert.deepEqual(validatePem(`  ${CERT.replace(/\n/g, '\r\n')}  `, 'leaf'), { ok: true, pem: CERT });
  assert.equal(validatePem(`-----BEGIN CERTIFICATE-----\nAA\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nBB\n-----END CERTIFICATE-----\n`, 'leaf').ok, false);
  assert.equal(validatePem('-----BEGIN PRIVATE KEY-----\nAA\n-----END PRIVATE KEY-----\n', 'leaf').ok, false);
  assert.equal(validatePem('-----BEGIN CERTIFICATE-----\nAA\n-----END CERTIFICATE-----\n', 'crl').ok, false);
  assert.equal(validatePem('', 'ca').ok, false);
  const huge = `-----BEGIN X509 CRL-----\n${'A'.repeat(PEM_LIMITS.crl)}\n-----END X509 CRL-----\n`;
  assert.equal(validatePem(huge, 'crl').ok, false);
});

test('installation requires confirmation, every PEM and the right identity', () => {
  const good = { requestId: ID, nodeId: NODE, serverName: 'abroad.lab', certificatePem: CERT, caPem: CERT, crlPem: CRL, confirm: true };
  const built = installRequestBody(good);
  assert.equal(built.ok, true);
  assert.equal(built.body.confirm, true);
  assert.equal(built.body.certificate_pem, CERT);
  assert.equal(installRequestBody({ ...good, confirm: false }).ok, false);
  assert.equal(installRequestBody({ ...good, certificatePem: '' }).ok, false);
  assert.equal(installRequestBody({ ...good, caPem: CRL }).ok, false);
  assert.equal(installRequestBody({ ...good, serverName: '*.lab' }).ok, false);
});

test('an install receipt must prove installation, no key export and no service restart', () => {
  assert.equal(installReceipt(installOk(), NODE).ok, true);
  for (const bad of [
    installOk({ result: 'refused' }),
    installOk({ node_id: 'other' }),
    installOk({ private_key_exported: true }),
    installOk({ service_restarted: true }),
    installOk({ certificate_sha256: 'B'.repeat(64) }),
    installOk({ active_set: 'not-a-digest' }),
    installOk({ certificate_not_after: 0 }),
    installOk({ crl_seconds_remaining: 3600 }),
    null,
  ]) {
    assert.equal(installReceipt(bad, NODE).ok, false, JSON.stringify(bad));
  }
});

test('the React wizard renders PKI only for tcp-tls/baft and uses the existing Agent routes', () => {
  const setup = readFileSync(new URL('../src/pages/Setup.tsx', import.meta.url), 'utf8');
  const pki = readFileSync(new URL('../src/pages/PkiEnroll.tsx', import.meta.url), 'utf8');
  assert.match(setup, /import \{ PkiEnroll \} from '\.\/PkiEnroll'/);
  assert.match(setup, /\{f\.engine && x509\(f\.engine\) && \(/);
  assert.match(setup, /<PkiEnroll node=\{f\.node\.trim\(\)\} certName=\{f\.localServerName\.trim\(\)\} engine=\{f\.engine\} \/>/);
  assert.match(setup, /if \(x509\(f\.engine\)\) b\.server_name = f\.serverName\.trim\(\);/);
  assert.match(setup, /txt\('localServerName', t\('f\.localserver'\)/);
  assert.match(pki, /\/v1\/pki\/csr\/\$\{operation\}/);
  assert.match(pki, /\/v1\/pki\/certificate\/install/);
  assert.match(pki, /csrReceipt\(r\.body/);
  assert.match(pki, /installReceipt\(r\.body, node\)/);
  assert.match(pki, /identityRef\.current/);
  assert.match(pki, /requestSeq\.current/);
  assert.match(pki, /fileSeq\.current/);
  assert.doesNotMatch(pki, /node\.key|private_key_pem|PRIVATE KEY/);
});

test('the new PKI labels exist in both languages', () => {
  const i18n = readFileSync(new URL('../src/i18n.ts', import.meta.url), 'utf8');
  for (const key of [
    'pki.csrReady', 'pki.csrfail', 'pki.copied',
    'pki.copyfail', 'pki.installfail', 'pki.badReceipt', 'pki.engine',
    'pki.fileEmpty', 'pki.confirmRequired',
  ]) {
    assert.equal((i18n.match(new RegExp(`'${key.replace(/\./g, '\\.')}':`, 'g')) ?? []).length, 2, key);
  }
});
