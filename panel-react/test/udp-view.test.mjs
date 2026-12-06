// The datagram plane's failure state that `/v1/status` carries must reach the operator surface.
// Logic lives in a plain `.mjs` helper so it is testable without a bundler; the card wiring is
// pinned by reading the component, the same way the other panel-defect tests pin presentation.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { udpFailure, udpFailureText, udpCounters, udpCounterNotApplicable, udpLimits } from '../src/udp-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

// Exactly the shape the Agent publishes (src/agent.rs `udp_status`).
const HEALTHY = {
  available: true,
  state: 'serving',
  sessions_active: 1,
  sessions_total: 1,
  counters: { received: 1, forwarded: 1, replied: 1 },
  last_activity_unix: 1_795_993_113,
  last_failure: null,
};
const FAILED = {
  available: true,
  state: 'listening',
  sessions_active: 0,
  sessions_total: 0,
  counters: { received: 1, replied: 0, dropped_no_session: 1 },
  last_activity_unix: null,
  last_failure: { stage: 'identity', at_unix: 1_795_993_075 },
};

test('a plane that recorded a failed session reports its stage and time', () => {
  assert.deepEqual(udpFailure(FAILED), { stage: 'identity', at_unix: 1_795_993_075 });
  assert.equal(
    udpFailureText(FAILED, (s) => `stage:${s}`, (at) => `when:${at}`),
    'stage:identity · when:1795993075',
  );
});

test('a healthy plane reports no failure', () => {
  assert.equal(udpFailure(HEALTHY), null);
  assert.equal(udpFailureText(HEALTHY, () => 'stage', () => 'when'), null);
});

test('an unavailable or silent plane cannot claim a failure', () => {
  assert.equal(udpFailure({ available: false, state: 'unknown' }), null);
  assert.equal(udpFailure({ available: false, state: 'not-configured' }), null);
  assert.equal(udpFailure(null), null);
  assert.equal(udpFailure(undefined), null);
  assert.equal(udpFailure({ available: true, last_failure: { stage: '' } }), null);
  assert.equal(udpFailure({ available: true, last_failure: { at_unix: 1 } }), null);
});

test('the Overview datagram card renders the Agent field, not a healthy-looking claim', () => {
  const card = source('pages/Overview.tsx');
  assert.match(card, /udpFailure\(s\.udp\)/, 'the card must read udp.last_failure');
  assert.match(card, /t\('ts\.lastfail'\)/, 'the card must label the failure row');
  assert.match(card, /t\('tier\.' \+ udpFail\.stage\)/, 'the stage must use the panel vocabulary');
  assert.match(card, /kinds?="bad"|kind="bad"/, 'a recorded failure must not render as a neutral pill');
  assert.match(card, /t\('ts\.nofail'\)/, 'a plane with no failure says so, rather than showing nothing');
});

test('udpCounters returns all published counters and preserves not_applicable', () => {
  const c = udpCounters(HEALTHY);
  assert.equal(c.received, 1);
  assert.equal(c.replied, 1);
  assert.equal(c.forwarded, 1);
  assert.deepEqual(c.not_applicable, null);
  const fc = udpCounters(FAILED);
  assert.equal(fc.dropped_no_session, 1);
  assert.equal(fc.received, 1);
});

test('udpCounters returns null for an unavailable plane', () => {
  assert.equal(udpCounters({ available: false, state: 'unknown' }), null);
  assert.equal(udpCounters(null), null);
  assert.equal(udpCounters(undefined), null);
});

test('udpCounterNotApplicable reads the Agent list, never infers from mode', () => {
  const u = { available: true, not_applicable: ['dropped_rate'] };
  assert.equal(udpCounterNotApplicable(u, 'dropped_rate'), true);
  assert.equal(udpCounterNotApplicable(u, 'dropped_malformed'), false);
  assert.equal(udpCounterNotApplicable({ available: false }, 'dropped_rate'), false);
});

test('udpLimits returns mode, ceilings and session counts honestly', () => {
  const l = udpLimits({ available: true, mode: 'forward', max_datagram_bytes: 1200, max_payload_bytes: 1181, sessions_active: 1, sessions_total: 3, last_activity_unix: 100 });
  assert.equal(l.mode, 'forward');
  assert.equal(l.max_datagram_bytes, 1200);
  assert.equal(l.max_payload_bytes, 1181);
  assert.equal(l.sessions_active, 1);
  assert.equal(l.sessions_total, 3);
  assert.equal(l.last_activity_unix, 100);
});

test('udpLimits returns null for an unavailable plane', () => {
  assert.equal(udpLimits({ available: false }), null);
  assert.equal(udpLimits(null), null);
});

test('the alerts channel repeats a recorded datagram failure', () => {
  const derive = source('derive.ts');
  assert.match(derive, /udpFailure\(s\.udp\)/, 'warnings must read the same Agent field');
  assert.match(derive, /warn\.udp\.fail/, 'warnings must name the datagram failure');
  assert.match(derive, /sev: 'bad'/, 'a recorded failure is an alert, not an info note');
});
