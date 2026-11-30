// The shared outcome decision (`confirm` and `deny`) must report every Agent answer: success, the
// Agent's own error, a bare HTTP status, or no answer at all.
import test from 'node:test';
import assert from 'node:assert/strict';

import { actionOutcome } from '../src/enroll-action.mjs';

test('a 200 answer is the only success', () => {
  assert.deepEqual(actionOutcome({ status: 200, body: { state: 'closed' } }), { ok: true, reason: '' });
  assert.deepEqual(actionOutcome({ status: 200, body: { state: 'enrolled' } }), { ok: true, reason: '' });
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
