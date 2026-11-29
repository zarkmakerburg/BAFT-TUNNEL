// The Add Server offer list must never report a failed read as an empty fleet. These tests pin the
// mapping from the Agent's answer to what the page is allowed to claim, and pin the page to it.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { offersFrom } from '../src/enroll-view.mjs';

const list = [{ id: 'o1', node_id: 'n1', state: 'waiting-for-node' }];
const shown = { status: 'ok', offers: list, stale: false, why: '' };

test('a 500 is a failure, not an empty offer list', () => {
  const got = offersFrom({ status: 500, body: { error: 'internal error' } }, shown);
  assert.equal(got.status, 'error');
  assert.equal(got.why, 'internal error');
  assert.deepEqual(got.offers, list, 'the last list that was really read stays visible');
  assert.equal(got.stale, true, 'and it is marked stale, not presented as current');
});

test('a 401 from the Agent is a failure carrying the status', () => {
  const got = offersFrom({ status: 401, body: {} }, shown);
  assert.equal(got.status, 'error');
  assert.equal(got.why, 'HTTP 401');
  assert.equal(got.stale, true);
});

test('a body without an offers array is a failure, not zero offers', () => {
  const got = offersFrom({ status: 200, body: { ok: true } }, shown);
  assert.equal(got.status, 'error');
  assert.equal(got.why, 'HTTP 200');
});

test('a first read that fails claims nothing at all', () => {
  const got = offersFrom({ status: 503, body: { error: 'busy' } }, null);
  assert.equal(got.status, 'error');
  assert.equal(got.offers, null);
  assert.equal(got.stale, false, 'nothing was ever shown, so nothing can be stale');
});

test('a 404 stays "this Agent has no enrollment interface"', () => {
  const got = offersFrom({ status: 404, body: { error: 'not found' } }, shown);
  assert.equal(got.status, 'unavailable');
  assert.equal(got.offers, null);
  assert.equal(got.stale, false);
});

test('an unreachable Agent keeps the last list but marks it stale', () => {
  const got = offersFrom(null, shown);
  assert.equal(got.status, 'error');
  assert.deepEqual(got.offers, list);
  assert.equal(got.stale, true);
  assert.equal(got.why, '', 'there is no HTTP status to report, the caller supplies the wording');
});

test('a real offer list is shown as-is and is not stale', () => {
  const got = offersFrom({ status: 200, body: { offers: list } }, shown);
  assert.deepEqual(got, { status: 'ok', offers: list, stale: false, why: '' });
});

test('an empty offer list from the Agent is an empty fleet, which is a real answer', () => {
  const got = offersFrom({ status: 200, body: { offers: [] } }, shown);
  assert.deepEqual(got, { status: 'ok', offers: [], stale: false, why: '' });
});

test('the Add Server page reads its list through this decision and shows the failure', () => {
  const source = fs.readFileSync(new URL('../src/pages/AddServer.tsx', import.meta.url), 'utf8');
  assert.match(source, /offersFrom\(/, 'the page must use the shared decision');
  assert.doesNotMatch(
    source,
    /status === 404 \? null : \[\]/,
    'a non-200 answer must not become an empty offer list',
  );
  assert.match(source, /fleet\.add\.loadfail/, 'the failure must be shown to the operator');
  assert.match(source, /fleet\.add\.stale/, 'a list from an earlier read must be labelled stale');
});
