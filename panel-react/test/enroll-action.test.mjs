// The Add Server page's deny action used to ignore the Agent's answer entirely (`await call(...)`
// with no status check), so a rejected or impossible cancellation looked like it worked. The
// decision lives in `enroll-action.mjs`; the page must route the answer through it.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { actionOutcome } from '../src/enroll-action.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('a 200 answer is the only success', () => {
  assert.deepEqual(actionOutcome({ status: 200, body: { state: 'closed' } }), { ok: true, reason: '' });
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
    'fleet.add.denied must exist in fa and en',
  );
});
