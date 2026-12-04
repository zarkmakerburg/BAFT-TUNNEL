// The AutoPair page must report a rejected approval instead of leaving the operator at an
// unchanged prompt. Success is the Agent's explicit `{"ok": true}` on a 200; every other answer
// is a failure with a truthful reason, and the running view has to show it.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { approveOutcome } from '../src/pair-approve.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

test('only 200 plus ok:true is an accepted decision', () => {
  assert.deepEqual(approveOutcome({ status: 200, body: { ok: true } }), { ok: true, reason: '' });
});

test('an Agent refusal keeps its reason', () => {
  assert.deepEqual(approveOutcome({ status: 409, body: { error: 'approval nonce does not match' } }), {
    ok: false,
    reason: 'approval nonce does not match',
  });
  assert.deepEqual(approveOutcome({ status: 422, body: { detail: 'invalid request' } }), {
    ok: false,
    reason: 'invalid request',
  });
});

test('a malformed 200 is a failure, never an approval', () => {
  for (const body of [undefined, null, {}, { ok: false }, { ok: 'true' }, [], 'ok']) {
    const got = approveOutcome({ status: 200, body });
    assert.equal(got.ok, false, `${JSON.stringify(body)} must not approve`);
    assert.equal(got.reason, 'HTTP 200');
  }
});

test('no answer at all is a failure, not success', () => {
  assert.deepEqual(approveOutcome(undefined), { ok: false, reason: 'no answer' });
  assert.deepEqual(approveOutcome(null), { ok: false, reason: 'no answer' });
  assert.deepEqual(approveOutcome({}), { ok: false, reason: 'no answer' });
});

test('the page classifies approval, disables both decisions in flight, and shows the failure', () => {
  const page = source('pages/AutoPair.tsx');
  assert.match(page, /import \{ approveOutcome \} from '\.\.\/pair-approve\.mjs'/, 'the page must use the shared decision');

  const start = page.indexOf('const decide =');
  assert.ok(start > 0, 'the decide handler must exist');
  const handler = page.slice(start, page.indexOf('};', start));
  assert.match(handler, /approveOutcome\(r\)/, 'the approval answer must go through the shared decision');
  assert.match(handler, /setErr\(out\.reason \|\| t\('fail'\)\)/, 'a refusal must become a visible error');
  assert.doesNotMatch(handler, /r\.status >= 300/, 'the page must not classify by status alone');
  assert.match(handler, /DECISION_TIMEOUT_MS/, 'a hung request needs a bounded recovery path');
  assert.match(handler, /auto\.appr\.timeout/, 'the timeout must be explained, not silently re-enable retry');
  assert.match(page, /\}, \[ps\?\.nonce\]\)/, 'a new pending join must invalidate the old guard and feedback');
  assert.match(page, /if \(ps\?\.nonce\) setErr\(''\)/, 'a terminal status without a nonce must keep its failure reason');
  assert.match(page, /const invalidateDecision = \(\) => \{[\s\S]*?decideSeq\.current\+\+;[\s\S]*?\};/, 'a terminal status must invalidate the pending decision');
  assert.match(page, /if \(st === 'failed'\) \{ invalidateDecision\(\);/, 'failure must invalidate before recording its reason');

  assert.equal(
    page.match(/disabled=\{deciding\}/g)?.length,
    2,
    'both approve and deny must be disabled while the request is in flight',
  );
  assert.equal(
    page.match(/\{err && <p className="fielderr" role="alert">\{err\}<\/p>\}/g)?.length,
    2,
    'the running approval view must render the error as well as the form',
  );

  const i18n = fs.readFileSync(new URL('../../panel/i18n.js', import.meta.url), 'utf8');
  assert.equal(
    i18n.split("'auto.appr.timeout'").length - 1,
    2,
    'the timeout message must exist exactly once per language (fa and en)',
  );
});
