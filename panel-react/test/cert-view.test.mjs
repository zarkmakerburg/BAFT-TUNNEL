// An expired node certificate fails every TLS handshake, and the Agent classifies it in
// `certificate_state`. The panel must repeat that classification and must not invent one from the
// seconds count — an older Agent without the field must read `unknown`, never `ok`.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { certView } from '../src/cert-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('each Agent state keeps its own severity and whether it needs action', () => {
  assert.deepEqual(certView({ certificate_state: 'ok' }), { state: 'ok', kind: 'ok', needsAction: false });
  assert.deepEqual(certView({ certificate_state: 'renew_soon' }), { state: 'renew_soon', kind: 'warn', needsAction: true });
  assert.deepEqual(certView({ certificate_state: 'renew_now' }), { state: 'renew_now', kind: 'warn', needsAction: true });
  assert.deepEqual(certView({ certificate_state: 'expired' }), { state: 'expired', kind: 'bad', needsAction: true });
});

test('a missing, unrecognised or non-string classification is unknown, never ok', () => {
  assert.equal(certView({}).state, 'unknown');
  assert.equal(certView({ certificate_state: 'fine' }).state, 'unknown');
  assert.equal(certView({ certificate_state: 200 }).state, 'unknown');
  assert.equal(certView({ certificate_state: 'toString' }).state, 'unknown');
  assert.equal(certView(null).state, 'unknown');
  assert.equal(certView(undefined).state, 'unknown');
  assert.equal(certView({ tls: false }).state, 'unknown');
});

test('the seconds count alone never becomes a state', () => {
  assert.equal(certView({ certificate_seconds_remaining: 10 * 24 * 3600 }).state, 'unknown');
  assert.equal(certView({ certificate_seconds_remaining: -5 }).state, 'unknown');
});

test('the Servers page renders the Agent classification, the countdown and the next step', () => {
  const page = source('pages/Servers.tsx');
  assert.match(page, /certView\(sec\)/, 'the page must use the shared decision');
  assert.match(page, /cert\.state\./, 'the state label must be the Agent classification');
  assert.match(page, /cert\.next\./, 'a state that needs action must carry its next step');
  assert.match(page, /certificate_seconds_remaining/, 'the countdown stays beside the state');
  assert.doesNotMatch(
    page,
    /\['f\.cert',\s*life\(sec\.certificate_seconds_remaining/,
    'the certificate row must not be a bare countdown again',
  );
});

test('every certificate label and next step exists in both languages', () => {
  const i18n = source('i18n.ts');
  const keys = [
    'cert.state.ok',
    'cert.state.renew_soon',
    'cert.state.renew_now',
    'cert.state.expired',
    'cert.state.unknown',
    'cert.next.renew_soon',
    'cert.next.renew_now',
    'cert.next.expired',
  ];
  for (const key of keys) {
    assert.equal(i18n.split(`'${key}'`).length - 1, 2, `${key} must exist once in fa and once in en`);
  }
});
