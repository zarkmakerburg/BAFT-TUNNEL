// The panel's reading of the Agent's own auth answers (ADR-0061). These tests pin the rules that
// decide whether a sign-in is accepted, which role the page may trust, and which message a refusal
// gets. They also pin the panel to storing no password and no token outside session storage.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { authFailure, can, identityView, roleRank, sessionOutcome, sessionRemaining, shouldRenew } from '../src/session-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('a sign-in is success only with 200, a session token and a known role', () => {
  const body = { kind: 'operator_session', session: 'btops_0123456789abcdef_' + 'a'.repeat(64), operator: 'alice', role: 'administrator', expires_unix: 1000 };
  const got = sessionOutcome({ status: 200, body });
  assert.equal(got.ok, true);
  assert.equal(got.operator, 'alice');
  assert.equal(got.role, 'administrator');
  assert.equal(got.expires, 1000);
  assert.equal(got.token, body.session);

  // A body without the Agent's prefix, or with an unknown role, is not a session.
  assert.equal(sessionOutcome({ status: 200, body: { ...body, session: 'not-a-session' } }).ok, false);
  assert.equal(sessionOutcome({ status: 200, body: { ...body, role: 'root' } }).ok, false);
  assert.equal(sessionOutcome({ status: 200, body: { ...body, session: '' } }).token, '');
  // A refusal never yields a token, even if the body carries one.
  const refused = sessionOutcome({ status: 401, body: { error: 'invalid credentials', session: body.session } });
  assert.equal(refused.ok, false);
  assert.equal(refused.token, '');
  assert.equal(refused.reason, 'invalid credentials');
});

test('a lockout reports how long to wait', () => {
  const got = sessionOutcome({ status: 429, body: { error: 'too many failed attempts', retry_after_s: 60 } });
  assert.equal(got.ok, false);
  assert.equal(got.retryAfter, 60);
  assert.deepEqual(authFailure(429, { retry_after_s: 60 }), { key: 'auth.err.locked', vars: { s: 60 } });
});

test('401 and 403 get different messages, and the reason code is kept', () => {
  assert.deepEqual(authFailure(401, { reason: 'session_expired' }), { key: 'auth.err.expired', vars: {} });
  assert.deepEqual(authFailure(401, { reason: 'session_revoked' }), { key: 'auth.err.revoked', vars: {} });
  assert.deepEqual(authFailure(401, { reason: 'account_disabled' }), { key: 'auth.err.disabled', vars: {} });
  assert.deepEqual(authFailure(401, { error: 'invalid credentials' }), { key: 'auth.err.bad', vars: {} });
  assert.deepEqual(authFailure(403, { error: 'forbidden' }), { key: 'auth.err.forbidden', vars: {} });
  assert.deepEqual(authFailure(503, {}), { key: 'auth.err.nostore', vars: {} });
  assert.deepEqual(authFailure(500, {}), { key: 'fail', vars: {} });
});

test('roles are ordered and an unknown role reaches nothing', () => {
  assert.equal(roleRank('viewer'), 0);
  assert.equal(roleRank('owner'), 3);
  assert.equal(roleRank('root'), -1);
  assert.equal(can('administrator', 'operator'), true);
  assert.equal(can('operator', 'administrator'), false);
  assert.equal(can('owner', 'owner'), true);
  assert.equal(can('', 'viewer'), false);
  assert.equal(can(undefined, 'viewer'), false);
});

test('the identity view keeps the Agent facts and claims nothing more', () => {
  const session = identityView({
    kind: 'operator_session', operator: 'bob', role: 'operator',
    permissions: ['read', 'operate'], may_approve_privileged: false, expires_unix: 42,
  });
  assert.deepEqual(session, { kind: 'operator_session', operator: 'bob', role: 'operator', permissions: ['read', 'operate'], mayApprove: false, expires: 42 });

  const token = identityView({ kind: 'agent_token', operator: null, role: 'owner' });
  assert.equal(token.kind, 'agent_token');
  assert.equal(token.operator, '');
  assert.equal(token.role, 'owner');
  assert.equal(token.expires, null);

  const odd = identityView({ kind: 'something', role: 'root', permissions: [1, 'read'] });
  assert.equal(odd.kind, 'unknown');
  assert.equal(odd.role, '');
  assert.deepEqual(odd.permissions, ['read']);
});

test('renewal happens before the session runs out, and never for the token credential', () => {
  // 100 s left: renew now.
  assert.equal(shouldRenew({ kind: 'operator_session', expires: 1000 }, 900, 12 * 3600), true);
  // Nearly a full lifetime left: no renewal yet.
  assert.equal(shouldRenew({ kind: 'operator_session', expires: 100000 }, 1000, 12 * 3600), false);
  assert.equal(shouldRenew({ kind: 'agent_token', expires: null }, 100, 12 * 3600), false);
  assert.equal(shouldRenew(null, 100, 12 * 3600), false);
  assert.equal(sessionRemaining(1000, 900), 100);
  assert.equal(sessionRemaining(null, 900), null);
});

test('the panel keeps no password and stores the credential only in session storage', () => {
  const app = source('app.tsx');
  assert.match(app, /saveToken\(outcome\.token\)/);
  // The password leaves through the login request only.
  assert.match(app, /api\('POST', '\/v1\/auth\/login', '', \{ operator, password \}, true\)/);
  assert.doesNotMatch(app, /localStorage/);
  const api = source('api.ts');
  assert.match(api, /sessionStorage\.setItem/);
  assert.doesNotMatch(api, /localStorage/);
  const login = source('shell/Login.tsx');
  // The password field is cleared after the attempt and never written anywhere else.
  assert.match(login, /setPassword\(''\)/);
  assert.doesNotMatch(login, /console\./);
});

test('sign-out ends the session on the Agent before it clears the copy', () => {
  const app = source('app.tsx');
  const body = app.slice(app.indexOf('const signOut'), app.indexOf('const t = useCallback'));
  assert.match(body, /'POST', '\/v1\/auth\/logout'/);
  assert.ok(body.indexOf('/v1/auth/logout') < body.indexOf('saveToken(null)'), 'logout is sent before the token is dropped');
});
