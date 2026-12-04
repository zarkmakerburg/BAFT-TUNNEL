// A lifecycle action is success only when the Agent applied it. These tests pin the shared
// decision and pin the Tunnels and AutoPair pages to it, so a failed or rolled-back action cannot
// be toasted as done or shown as started.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { lifecycleOutcome, lifecycleSucceeded } from '../src/lifecycle-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('only 200 plus result=applied is success', () => {
  const body = { result: 'applied', id: 'rc-1', stage: 'start' };
  const got = lifecycleOutcome({ status: 200, body });
  assert.equal(got.ok, true);
  assert.deepEqual(got.receipt, body);
  assert.equal(got.reason, '');
  assert.equal(lifecycleSucceeded({ status: 200, body }), true);
});

test('a failed receipt is kept for display but is not success', () => {
  const body = {
    result: 'failed',
    id: 'rc-2',
    stage: 'restart',
    reason: 'verification failed',
    verification: [{ id: 'unit_active', result: 'fail', evidence: 'inactive' }],
  };
  const got = lifecycleOutcome({ status: 200, body });
  assert.equal(got.ok, false);
  assert.deepEqual(got.receipt, body, 'the page must still be able to show verification and rollback');
  assert.equal(got.reason, 'verification failed');
  assert.equal(lifecycleSucceeded({ status: 200, body }), false);
});

test('a rolled-back receipt is not success', () => {
  const got = lifecycleOutcome({
    status: 500,
    body: { result: 'rolled_back', reason: 'start did not verify; previous unit restored' },
  });
  assert.equal(got.ok, false);
  assert.equal(got.receipt?.result, 'rolled_back');
  assert.equal(got.reason, 'start did not verify; previous unit restored');
});

test('a 4xx/5xx error body is a failure with the Agent reason', () => {
  const got = lifecycleOutcome({ status: 409, body: { error: 'another lifecycle action is in progress' } });
  assert.equal(got.ok, false);
  assert.equal(got.receipt, null);
  assert.equal(got.reason, 'another lifecycle action is in progress');
  assert.equal(lifecycleOutcome({ status: 503, body: { detail: 'control helper unavailable' } }).reason, 'control helper unavailable');
});

test('a 200 with an unknown or missing result is not success', () => {
  assert.equal(lifecycleOutcome({ status: 200, body: { result: 'future-result' } }).ok, false);
  assert.equal(lifecycleOutcome({ status: 200, body: { ok: true } }).ok, false);
});

test('no usable answer is a failure and invents no reason', () => {
  for (const response of [undefined, null, {}, { status: 200 }, { status: 200, body: null }, { status: 200, body: 'applied' }]) {
    const got = lifecycleOutcome(response);
    assert.equal(got.ok, false);
    assert.equal(got.receipt, null);
    assert.equal(got.reason, '');
  }
});

test('Tunnels classifies the response before toasting or rendering it', () => {
  const page = source('pages/Tunnels.tsx');
  assert.match(page, /lifecycleOutcome\(r\)/, 'the page must use the shared decision');
  assert.match(page, /if \(outcome\.ok\) toast\(t\('life\.done'\), 'ok'\)/, 'success must be conditional on the shared decision');
  assert.match(page, /else toast\(outcome\.reason \|\| t\('fail'\), 'bad'\)/, 'failure must be shown, not left silent');
});

test('AutoPair reaches started only through the same decision', () => {
  const page = source('pages/AutoPair.tsx');
  assert.match(page, /lifecycleSucceeded\(r\)/, 'the page must use the shared decision');
  assert.match(page, /setPhase\(lifecycleSucceeded\(r\) \? 'started' : 'startfail'\)/);
  assert.doesNotMatch(page, /r\.status === 200 \? 'started' : 'startfail'/, 'a 200 with a failed receipt is not started');
});
