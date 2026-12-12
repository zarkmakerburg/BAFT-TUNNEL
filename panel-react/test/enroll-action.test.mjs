// The shared outcome decision (`confirm` and `deny`) must report every Agent answer: success, the
// Agent's own error, a bare HTTP status, or no answer at all. Two of these tests came from the
// deny-only slice (#551) and guard the page wiring it introduced; they are kept here so the
// consolidated change carries that slice's coverage as well.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { actionOutcome } from '../src/enroll-action.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('only confirm accepts an issued-unconfirmed receipt, and only deny accepts closed', () => {
  const issued = { status: 202, body: { state: 'issued-unconfirmed' } };
  const closed = { status: 200, body: { state: 'closed' } };
  assert.deepEqual(actionOutcome(issued, 'confirm'), { ok: true, reason: '' });
  assert.deepEqual(actionOutcome(closed, 'deny'), { ok: true, reason: '' });
  assert.equal(actionOutcome(issued, 'deny').ok, false);
  assert.equal(actionOutcome(issued).ok, false);
  assert.equal(actionOutcome(closed, 'confirm').ok, false);
  for (const bad of [
    { status: 200, body: { state: 'enrolled' } },
    { status: 200, body: issued.body },
    { status: 202, body: closed.body },
    { status: 202, body: { state: 'enrolled' } },
    { ...issued, body: { ...issued.body, error: 'failed' } },
    { ...closed, body: { ...closed.body, error: 'failed' } },
    { status: 202 }, { status: 200 },
  ]) {
    for (const action of ['confirm', 'deny']) assert.equal(actionOutcome(bad, action).ok, false);
  }
});

test('both languages describe the outstanding first report after a confirm receipt', () => {
  const page = source('pages/AddServer.tsx');
  const i18n = source('i18n.ts');
  assert.match(page, /actionOutcome\(r, 'confirm'\)/);
  assert.match(page, /fleet\.add\.issued/);
  assert.doesNotMatch(page, /fleet\.add\.done/);
  assert.match(i18n, /'fleet\.add\.issued': '.*first report/);
  assert.match(i18n, /'fleet\.add\.issued': '.*نخستین گزارش/);
});

test('an Agent error string is the reason, not a generic failure', () => {
  assert.deepEqual(actionOutcome({ status: 404, body: { error: 'unknown offer' } }), {
    ok: false,
    reason: 'unknown offer',
  });
  assert.deepEqual(actionOutcome({ status: 401, body: { error: 'unauthorized' } }), {
    ok: false,
    reason: 'unauthorized',
  });
  assert.deepEqual(actionOutcome({ status: 410, body: { error: 'offer expired' } }), {
    ok: false,
    reason: 'offer expired',
  });
  assert.deepEqual(actionOutcome({ status: 503, body: { error: 'signing is not available on this host' } }), {
    ok: false,
    reason: 'signing is not available on this host',
  });
});

test('a status without a usable error still names the status', () => {
  assert.deepEqual(actionOutcome({ status: 500, body: {} }), { ok: false, reason: 'HTTP 500' });
  assert.deepEqual(actionOutcome({ status: 503, body: { error: '   ' } }), { ok: false, reason: 'HTTP 503' });
});

test('no answer at all is a failure, not a success', () => {
  assert.equal(actionOutcome(undefined).ok, false);
  assert.equal(actionOutcome(null).ok, false);
  assert.deepEqual(actionOutcome({}), { ok: false, reason: 'no answer' });
});

test('the deny handler reports the answer instead of discarding it', () => {
  const page = source('pages/AddServer.tsx');
  const start = page.indexOf('const deny = async');
  assert.ok(start > 0, 'the deny handler must exist');
  const handler = page.slice(start, page.indexOf('};', start));
  assert.match(handler, /actionOutcome\(/, 'the deny answer must go through the shared decision');
  assert.doesNotMatch(
    handler,
    /try\s*{\s*await call\('POST', '\/v1\/fleet\/enroll\/deny'/,
    'the deny answer is ignored again',
  );
  assert.match(handler, /fleet\.add\.denied/, 'a successful cancellation needs its own confirmation');
});

test('both languages name the cancellation', () => {
  const i18n = source('i18n.ts');
  assert.equal(
    i18n.split("'fleet.add.denied'").length - 1,
    2,
    'fleet.add.denied must exist exactly once per language (fa and en)',
  );
});
