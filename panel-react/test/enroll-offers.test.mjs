// The Add Server page used to show an offer whose time had passed as "Closed" (the Agent's list
// maps it to the same state as an operator deny), and after `Enroller::sweep` removed it the row
// simply disappeared. Both are real states the operator has to see.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { canActOnOffer, expiryUtc, offerState, offersWithHistory, withExpiry } from '../src/enroll-offers.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');
const NOW = 1_800_000_000;

test('a listed offer keeps its Agent state while its own expires is in the future', () => {
  assert.equal(offerState({ state: 'waiting-for-node', expires: NOW + 60 }, NOW), 'waiting-for-node');
  assert.equal(offerState({ state: 'needs-confirmation', expires: NOW + 60 }, NOW), 'needs-confirmation');
  assert.equal(offerState({ state: 'closed', expires: NOW + 60 }, NOW), 'closed');
  for (const state of ['signing', 'issued-unconfirmed', 'awaiting-first-report']) {
    assert.equal(withExpiry([{ state, expires: NOW + 60 }], NOW)[0].state, state);
  }
});

test('a gone offer is read-only history until the Agent lists it again', () => {
  const previous = [{ id: 'a', state: 'needs-confirmation', expires: NOW + 5 }];
  const history = offersWithHistory([], previous);
  assert.equal(withExpiry(history, NOW)[0].state, 'unlisted');
  assert.equal(withExpiry(history, NOW + 6)[0].state, 'unlisted');
  assert.equal(withExpiry(offersWithHistory(previous, history), NOW)[0].state, 'needs-confirmation');
});

test('only a current and unexpired request with a fingerprint can be confirmed', () => {
  const offer = { id: 'a', node_id: 'edge', state: 'needs-confirmation', fingerprint: 'abc', expires: NOW };
  const list = { status: 'ok', offers: [offer] };
  const allowed = (row, action, current = { ...list, offers: [row] }, now = NOW) =>
    canActOnOffer(current, row, action, now);
  assert.equal(allowed(offer, 'confirm'), true, 'the Agent accepts the last second');
  assert.equal(allowed({ ...offer, fingerprint: null }, 'confirm'), false);
  const waiting = { ...offer, state: 'waiting-for-node', fingerprint: null };
  assert.equal(allowed(waiting, 'deny'), true);
  assert.equal(allowed(waiting, 'confirm'), false);
  for (const action of ['confirm', 'deny']) {
    assert.equal(allowed(offer, action), true);
    assert.equal(allowed(null, action, list), false);
    assert.equal(allowed(offer, action, list, NOW + 1), false, 'expired since render');
    assert.equal(allowed(offer, action, { ...list, status: 'error' }), false);
    assert.equal(allowed(offer, action, { ...list, status: 'loading' }), false);
    assert.equal(allowed(offer, action, { ...list, offers: [] }), false);
    assert.equal(allowed({ ...offer, unlisted: true }, action), false);
    assert.equal(allowed({ ...offer, expires: undefined }, action), false);
    assert.equal(allowed({ ...offer, fingerprint: 'other' }, action, list), false);
    for (const state of ['signing', 'issued-unconfirmed', 'awaiting-first-report', 'closed', 'enrolled']) {
      assert.equal(allowed({ ...offer, state }, action), false);
    }
  }
});

test('a listed offer whose expires has passed is expired, not closed', () => {
  assert.equal(offerState({ state: 'closed', expires: NOW - 1 }, NOW), 'expired');
  assert.equal(offerState({ state: 'waiting-for-node', expires: NOW - 1 }, NOW), 'expired');
  assert.equal(offerState({ state: 'needs-confirmation', expires: NOW - 1 }, NOW), 'expired');
});

test('time alone does not override an enrolled offer or an absent timestamp', () => {
  assert.equal(offerState({ state: 'enrolled', expires: NOW - 1 }, NOW), 'enrolled');
  assert.equal(offerState({ state: 'waiting-for-node' }, NOW), 'waiting-for-node');
  assert.equal(offerState({ state: 'nonsense', expires: NOW }, NOW), 'closed');
  assert.equal(offerState(null, NOW), 'closed');
});

test('an expiry is quoted as the UTC instant the run note records', () => {
  assert.equal(expiryUtc(NOW), '2027-01-15 08:00 UTC');
  for (const bad of [undefined, null, NaN, Infinity, 0, -1, '1800000000', Number.MAX_SAFE_INTEGER]) {
    assert.equal(expiryUtc(bad), '', `${String(bad)} is not an expiry`);
  }
});

test('withExpiry corrects only the state and keeps every other field', () => {
  const rows = withExpiry(
    [
      { id: 'a', node_id: 'n1', state: 'closed', expires: NOW - 5, fingerprint: null },
      { id: 'b', node_id: 'n2', state: 'waiting-for-node', expires: NOW + 5 },
    ],
    NOW,
  );
  assert.deepEqual(rows[0], { id: 'a', node_id: 'n1', state: 'expired', expires: NOW - 5, fingerprint: null });
  assert.equal(rows[1].state, 'waiting-for-node');
  assert.deepEqual(withExpiry(null, NOW), []);
});

test('an offer that was listed before and is gone now is kept as unlisted', () => {
  const previous = [
    { id: 'a', node_id: 'n1', state: 'waiting-for-node', expires: NOW + 5 },
    { id: 'b', node_id: 'n2', state: 'expired', expires: NOW - 5 },
  ];
  const current = [{ id: 'a', node_id: 'n1', state: 'waiting-for-node', expires: NOW + 5 }];
  const rows = offersWithHistory(current, previous);
  assert.equal(rows.length, 2);
  assert.equal(rows[0].unlisted, undefined, 'a listed offer is not marked unlisted');
  assert.deepEqual(rows[1], {
    id: 'b',
    node_id: 'n2',
    state: 'expired',
    expires: NOW - 5,
    unlisted: true,
  });
});

test('the merge is idempotent, does not mutate its inputs and tolerates missing lists', () => {
  const previous = [{ id: 'b', node_id: 'n2', state: 'closed', expires: NOW - 5 }];
  const once = offersWithHistory([], previous);
  const twice = offersWithHistory(once, once);
  assert.equal(twice.length, 1, 'a gone offer is not duplicated');
  assert.equal(previous[0].unlisted, undefined, 'the previous list is not mutated');
  assert.deepEqual(offersWithHistory(null, null), []);
});

test('the page derives both states and never merges a failed read as an empty list', () => {
  const page = source('pages/AddServer.tsx');
  assert.match(page, /withExpiry[<(]/, 'a listed past-expiry offer must be shown as expired');
  assert.match(page, /offersWithHistory[<(]/, 'a vanished offer must stay visible as unlisted');
  assert.match(page, /expired: 'warn'/, 'an expired offer needs its own severity');
  assert.match(page, /unlisted: 'unknown'/, 'an unlisted offer must not borrow another state');
  assert.doesNotMatch(
    page,
    /r\.status === 404 \? null : \[\]/,
    'a failed read must not render as an empty fleet',
  );
});

test('both states are named, with a next step, in both languages', () => {
  const i18n = source('i18n.ts');
  for (const key of ['fleet.enr.expired', 'fleet.enr.unlisted', 'fleet.enr.expired.hint', 'fleet.enr.unlisted.hint']) {
    assert.equal(i18n.split(`'${key}'`).length - 1, 2, `${key} must exist in fa and en`);
  }
});

test('confirm reports its answer through the same decision as deny', () => {
  const page = source('pages/AddServer.tsx');
  for (const action of ['confirm', 'deny']) {
    const start = page.indexOf(`const ${action} = async`);
    assert.ok(start > 0, `the ${action} handler must exist`);
    const handler = page.slice(start, page.indexOf('};', start));
    assert.match(handler, /actionOutcome\(/, `${action} must use the shared outcome decision`);
    assert.match(handler, /canActOnOffer\(.*nowSeconds\(\)/, `${action} must check eligibility again on click`);
  }
  const confirm = page.slice(page.indexOf('const confirm = async'), page.indexOf('const deny = async'));
  assert.match(confirm, /fleet\.add\.nosigner/, 'the no-signer answer keeps its specific message');
});
