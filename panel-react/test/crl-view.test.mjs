// `/v1/security.crl_state` is the Agent's own classification (ok / renew_soon / renew_now /
// expired / unknown). The Servers page used to render only the seconds countdown, so an expired
// CRL — the state in which peers refuse every connection — looked like a negative duration, and
// `renew_now` (push-crl.sh refuses to distribute it) looked like any other number.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { crlView } from '../src/crl-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('each Agent state keeps its own severity', () => {
  assert.deepEqual(crlView({ tls: true, crl_state: 'ok' }), { state: 'ok', kind: 'ok', needsAction: false });
  assert.deepEqual(crlView({ tls: true, crl_state: 'renew_soon' }), {
    state: 'renew_soon',
    kind: 'warn',
    needsAction: true,
  });
  assert.deepEqual(crlView({ tls: true, crl_state: 'renew_now' }), {
    state: 'renew_now',
    kind: 'warn',
    needsAction: true,
  });
  assert.deepEqual(crlView({ tls: true, crl_state: 'expired' }), {
    state: 'expired',
    kind: 'bad',
    needsAction: true,
  });
});

test('a missing or unrecognised classification is unknown, never ok', () => {
  assert.equal(crlView({ tls: true, crl_state: 'unknown' }).state, 'unknown');
  assert.equal(crlView({ tls: true }).state, 'unknown');
  assert.equal(crlView({ tls: true, crl_state: 'VALID' }).state, 'unknown');
  assert.equal(crlView({ tls: true, crl_state: 'toString' }).state, 'unknown');
  assert.equal(crlView(null).state, 'unknown');
  assert.equal(crlView({ tls: true }).kind, 'unknown');
});

test('the seconds count alone never becomes a state', () => {
  // A healthy-looking countdown without the Agent's classification must not read "ok".
  assert.equal(crlView({ tls: true, crl_seconds_remaining: 900000 }).state, 'unknown');
  assert.equal(crlView({ tls: true, crl_seconds_remaining: -60 }).state, 'unknown');
});

test('the Servers page renders the Agent classification and its next step', () => {
  const page = source('pages/Servers.tsx');
  assert.match(page, /crlView\(/, 'the CRL row must use the shared view of crl_state');
  assert.match(page, /crl\.state\./, 'the CRL state needs its own label');
  assert.match(page, /crl\.next\./, 'a state that needs action needs a next step');
});

test('every CRL label exists in both languages', () => {
  const i18n = source('i18n.ts');
  for (const key of ['crl.state.ok', 'crl.state.renew_soon', 'crl.state.renew_now', 'crl.state.expired', 'crl.state.unknown']) {
    assert.equal(i18n.split(`'${key}'`).length - 1, 2, `${key} must exist in fa and en`);
  }
  for (const key of ['crl.next.renew_soon', 'crl.next.renew_now', 'crl.next.expired']) {
    assert.equal(i18n.split(`'${key}'`).length - 1, 2, `${key} must exist in fa and en`);
  }
});
