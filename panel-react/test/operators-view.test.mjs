// Operator account management, as the panel reads it (ADR-0061). Only an owner sees the controls,
// and the Agent still decides every change: a 403 or the last-owner 409 is shown, not hidden.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { accountOutcome, accountsList, canManageAccounts, isLastEnabledOwner } from '../src/operators-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('the account list keeps the Agent fields and adds nothing', () => {
  const body = {
    operators: [
      { operator: 'alice', role: 'owner', disabled: false, active_sessions: 2, locked: false, created_unix: 100 },
      { operator: 'bob', role: 'viewer', disabled: true, active_sessions: 0, locked: true, created_unix: 200 },
      { operator: 'broken' },
      { role: 'owner' },
    ],
    count: 4,
  };
  const { accounts, error } = accountsList(body);
  assert.equal(error, '');
  assert.deepEqual(accounts[0], { operator: 'alice', role: 'owner', disabled: false, activeSessions: 2, locked: false, created: 100 });
  assert.equal(accounts[1].disabled, true);
  assert.equal(accounts[2].role, '', 'an unknown or missing role is empty, never guessed');
  assert.equal(accounts[2].activeSessions, 0);
  assert.equal(accounts.length, 3, 'an entry without a name is not an account');
  // A body the Agent never sends is an error, not "no accounts".
  assert.equal(accountsList(null).error, 'shape');
  assert.equal(accountsList({ operators: 'x' }).error, 'shape');
});

test('a change is success only on 200 or 201, and the Agent phrase is kept', () => {
  assert.equal(accountOutcome({ status: 201, body: { created: true } }).ok, true);
  assert.equal(accountOutcome({ status: 200, body: {} }).ok, true);
  const refused = accountOutcome({ status: 409, body: { error: 'the last owner cannot be demoted' } });
  assert.equal(refused.ok, false);
  assert.equal(refused.reason, 'the last owner cannot be demoted');
  assert.equal(accountOutcome({ status: 403, body: {} }).ok, false);
  assert.equal(accountOutcome({ status: null, body: {} }).ok, false);
  assert.equal(accountOutcome({ status: 200, body: { revoked_sessions: 3 } }).revoked, 3);
});

test('only an owner manages accounts', () => {
  assert.equal(canManageAccounts('owner'), true);
  assert.equal(canManageAccounts('administrator'), false);
  assert.equal(canManageAccounts('viewer'), false);
  assert.equal(canManageAccounts(''), false);
});

test('the last enabled owner is recognised before the Agent refuses it', () => {
  const accounts = [
    { operator: 'root', role: 'owner', disabled: false },
    { operator: 'other', role: 'owner', disabled: true },
    { operator: 'admin', role: 'administrator', disabled: false },
  ];
  assert.equal(isLastEnabledOwner(accounts, 'root'), true);
  assert.equal(isLastEnabledOwner(accounts, 'admin'), false);
  assert.equal(isLastEnabledOwner([...accounts, { operator: 'second', role: 'owner', disabled: false }], 'root'), false);
  assert.equal(isLastEnabledOwner([], 'root'), false);
});

test('the accounts page is owner-only and sends the real routes', () => {
  const page = source('pages/Operators.tsx');
  assert.match(page, /call\('GET', '\/v1\/operators'\)/);
  assert.match(page, /'\/v1\/operators\/role'/);
  assert.match(page, /'\/v1\/operators\/disable'/);
  assert.match(page, /'\/v1\/operators\/revoke'/);
  assert.match(page, /'\/v1\/operators', \{ operator: form\.operator/);
  // No password is ever kept outside the form state, and nothing is logged.
  assert.doesNotMatch(page, /console\.|localStorage/);
  const shell = source('shell/Shell.tsx');
  // A page a role cannot open is not listed and is refused with a reason.
  assert.match(shell, /can\(r\.role \?\? 'viewer'\)/);
  assert.match(shell, /route\.role && !can\(route\.role\)/);
});
