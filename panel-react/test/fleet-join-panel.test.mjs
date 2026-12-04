// The two-host acceptance plan found that the panel could not run the Join path: the Hub form never
// sent `join_listen` (so a UI-provisioned Hub had no Join socket and every offer was refused), and
// the Add-server card rendered `token`/`nonce` that `fleet_api::offer` no longer returns instead of
// the one-time `join_offer` and the Agent-derived `fingerprint`. Pin both, so the acceptance run can
// use the panel and the loopback API workarounds stay out of the plan.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('the Hub form sends an optional Join listener', () => {
  const fleet = source('pages/Fleet.tsx');
  assert.match(fleet, /join_listen/, 'the provision request must carry join_listen');
  assert.match(fleet, /const join = joinListen\.trim\(\)/, 'the optional field is trimmed before use');
  assert.match(
    fleet,
    /\.\.\.\(join \? \{ join_listen: join \} : \{\}\)/,
    'a blank field must be omitted, not sent as an empty listen address',
  );
  assert.match(fleet, /fleet\.hub\.badjoinlisten/, 'a filled field is validated before the request');
  assert.match(fleet, /fleet\.hub\.joinlisten/, 'the field is labelled');
  assert.doesNotMatch(
    fleet,
    /disabled=\{[^}]*joinListen/,
    'the Join listener is optional, so it must not gate submission',
  );
});

test('the Add-server card shows the one-time Join code and the derived fingerprint', () => {
  const add = source('pages/AddServer.tsx');
  assert.match(add, /join_offer/, 'the response field the Member needs must be known');
  assert.match(add, /secrets\.join_offer/, 'the Join code must be rendered');
  assert.match(add, /o\.fingerprint/, 'the fingerprint the operator compares must be rendered');
  assert.match(add, /fleet\.enr\.fp\.hub/, 'the derived fingerprint is explained to the operator');
  assert.doesNotMatch(add, /secrets\.(token|nonce)/, 'the offer response no longer returns token/nonce');
  assert.doesNotMatch(
    add,
    /fleet\.add\.copy\.(token|nonce)/,
    'no copy button may remain for fields that are gone',
  );
});

test('the offer card labels every state the confirm flow passes through', () => {
  const add = source('pages/AddServer.tsx');
  for (const state of ['signing', 'issued-unconfirmed', 'awaiting-first-report', 'enrolled']) {
    assert.match(add, new RegExp(`'?${state}'?:`), `the card must label ${state}, not fall back to closed`);
  }
});

test('the Add-server card shows the offer id and expiry the run note records', () => {
  const add = source('pages/AddServer.tsx');
  assert.match(add, /secrets\.id/, 'the one-time banner must name the offer by id');
  assert.match(add, /expiryUtc\(/, "the expiry must come from the Agent's expires, not from a clock");
  assert.match(add, /t\('fleet\.enr\.id'\)/, 'the id is labelled');
  assert.match(add, /t\('fleet\.enr\.expires'\)/, 'the expiry is labelled');
  const i18n = source('i18n.ts');
  for (const key of ['fleet.enr.id', 'fleet.enr.expires']) {
    assert.equal(i18n.split(`'${key}'`).length - 1, 2, `${key} must exist in fa and en`);
  }
});

test('both languages carry the new labels and drop the dead ones', () => {
  const i18n = source('i18n.ts');
  const extra = i18n.split('const EXTRA:')[1];
  const fa = extra.split('  fa: {')[1].split('\n  },\n  en: {')[0];
  const en = extra.split('  en: {')[1].split('\n  },\n};')[0];
  const count = (block, key) =>
    (block.match(new RegExp(`'${key.replace(/\./g, '\\.')}':`, 'g')) ?? []).length;
  const added = [
    'fleet.hub.joinlisten',
    'fleet.hub.joinlisten.hint',
    'fleet.hub.badjoinlisten',
    'fleet.add.copy.offer',
    'fleet.add.copy.fp',
    'fleet.enr.fp.hub',
  ];
  for (const key of added) {
    assert.equal(count(fa, key), 1, `fa must define ${key} once`);
    assert.equal(count(en, key), 1, `en must define ${key} once`);
  }
  for (const key of ['fleet.add.copy.token', 'fleet.add.copy.nonce']) {
    assert.equal(count(fa, key), 0, `fa still defines ${key}`);
    assert.equal(count(en, key), 0, `en still defines ${key}`);
  }
});
