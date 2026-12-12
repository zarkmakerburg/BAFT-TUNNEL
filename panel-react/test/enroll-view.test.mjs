// The Add Server offer list must never report a failed read as an empty fleet. These tests pin the
// mapping from the Agent's answer to what the page is allowed to claim, and pin the page to it.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { offersFrom, pollOffers } from '../src/enroll-view.mjs';

const list = [{ id: 'o1', node_id: 'n1', state: 'waiting-for-node' }];
const shown = { status: 'ok', offers: list, why: '' };

test('a 500 is a failure, not an empty offer list', () => {
  const got = offersFrom({ status: 500, body: { error: 'internal error' } }, shown);
  assert.equal(got.status, 'error');
  assert.equal(got.why, 'internal error');
  assert.deepEqual(got.offers, list, 'the last list that was really read stays visible');
});

test('a 401 from the Agent is a failure carrying the status', () => {
  const got = offersFrom({ status: 401, body: {} }, shown);
  assert.equal(got.status, 'error');
  assert.equal(got.why, 'HTTP 401');
});

test('a body without an offers array is a failure, not zero offers', () => {
  const got = offersFrom({ status: 200, body: { ok: true } }, shown);
  assert.equal(got.status, 'error');
  assert.equal(got.why, 'HTTP 200');
});

test('malformed or ambiguous offer rows cannot turn stale data into a fresh read', () => {
  assert.equal(offersFrom({ status: 200, body: { offers: list, error: 'failed' } }, shown).status, 'error');
  for (const offers of [[null], [{}], [...list, ...list], [{ ...list[0], fingerprint: {} }], [{ ...list[0], expires: 'bad' }]]) {
    const got = offersFrom({ status: 200, body: { offers } }, shown);
    assert.equal(got.status, 'error');
    assert.equal(got.offers, shown.offers);
  }
});

test('a late read from before an action cannot overwrite the next list or its error', async () => {
  for (const current of [{ status: 200, body: { offers: [] } }, null]) {
    let resolve;
    const pending = new Promise((done) => { resolve = done; });
    const seen = [];
    const cancel = pollOffers(() => pending, (answer) => seen.push(answer));
    cancel();
    const stop = pollOffers(async () => {
      if (!current) throw new Error('offline');
      return current;
    }, (answer) => seen.push(answer));
    try {
      resolve({ status: 200, body: { offers: list } });
      await new Promise((done) => setImmediate(done));
      assert.deepEqual(seen, [current]);
    } finally { stop(); }
  }
});

test('a stalled list becomes stale and its late answer is ignored', async () => {
  let resolve;
  const pending = new Promise((done) => { resolve = done; });
  const seen = [];
  const stop = pollOffers(() => pending, (answer) => seen.push(answer), 0);
  try {
    await new Promise((done) => setTimeout(done, 10));
    assert.deepEqual(seen, [null]);
    resolve({ status: 200, body: { offers: list } });
    await new Promise((done) => setImmediate(done));
    assert.deepEqual(seen, [null]);
  } finally { stop(); }
});

test('a first read that fails claims nothing at all', () => {
  const got = offersFrom({ status: 503, body: { error: 'busy' } }, null);
  assert.equal(got.status, 'error');
  assert.equal(got.offers, null, 'no list is carried over, so the page shows none');
});

test('a 404 stays "this Agent has no enrollment interface"', () => {
  const got = offersFrom({ status: 404, body: { error: 'not found' } }, shown);
  assert.equal(got.status, 'unavailable');
  assert.equal(got.offers, null);
});

test('an unreachable Agent keeps the last list', () => {
  const got = offersFrom(null, shown);
  assert.equal(got.status, 'error');
  assert.deepEqual(got.offers, list);
  assert.equal(got.why, '', 'there is no HTTP status to report, the caller supplies the wording');
});

test('a real offer list is shown as-is', () => {
  const got = offersFrom({ status: 200, body: { offers: list } }, shown);
  assert.deepEqual(got, { status: 'ok', offers: list, why: '' });
});

test('an empty offer list from the Agent is an empty fleet, which is a real answer', () => {
  const got = offersFrom({ status: 200, body: { offers: [] } }, shown);
  assert.deepEqual(got, { status: 'ok', offers: [], why: '' });
});

test('a failure after a successful empty read invents no offers', () => {
  const got = offersFrom({ status: 502, body: {} }, { status: 'ok', offers: [], why: '' });
  assert.equal(got.status, 'error');
  assert.deepEqual(got.offers, [], 'still empty: a failed read adds nothing');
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
  assert.match(
    source,
    /offers\.length > 0 && <p className="sub">/,
    'a list from an earlier read is only described when there is one to show',
  );
});
