import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import {
  backupIntegrityOutcome,
  backupIntegritySucceeded,
  backupDirValid,
  restoreCommand,
  backupCommand,
} from '../src/backup-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

const PASS = { status: 200, body: { result: 'pass', bytes: 65536, sha256_match: true, duration_ms: 12, timestamp: 1_700_000_000, peer_id: 'peer-1', tunnel_id: 't-1', direction: 'direct', receipt_id: 'r-1', replayed: false } };
const FAIL = { status: 200, body: { result: 'fail', reason: 'integrity_mismatch', bytes: 0, sha256_match: false, duration_ms: 5, timestamp: 1_700_000_001 } };
const UNKNOWN = { status: 200, body: { result: 'unknown', reason: 'probe_failed', timestamp: 1_700_000_002 } };
const HTTPFAIL = { status: 500, body: { error: 'boom' } };

test('a passing probe reports success with all published fields', () => {
  const o = backupIntegrityOutcome(PASS);
  assert.equal(o.ok, true);
  assert.equal(o.result, 'pass');
  assert.equal(o.bytes, 65536);
  assert.equal(o.sha256_match, true);
  assert.equal(o.duration_ms, 12);
  assert.equal(o.timestamp, 1_700_000_000);
  assert.equal(o.peer_id, 'peer-1');
  assert.equal(o.tunnel_id, 't-1');
  assert.equal(o.direction, 'direct');
  assert.equal(o.receipt_id, 'r-1');
  assert.equal(o.replayed, false);
  assert.equal(o.reason, '');
  assert.equal(backupIntegritySucceeded(PASS), true);
});

test('a failing probe is never success, even on HTTP 200', () => {
  const o = backupIntegrityOutcome(FAIL);
  assert.equal(o.ok, false);
  assert.equal(o.result, 'fail');
  assert.equal(o.sha256_match, false);
  assert.equal(o.reason, 'integrity_mismatch');
  assert.equal(backupIntegritySucceeded(FAIL), false);
});

test('an unknown result is not success', () => {
  const o = backupIntegrityOutcome(UNKNOWN);
  assert.equal(o.ok, false);
  assert.equal(o.result, 'unknown');
  assert.equal(backupIntegritySucceeded(UNKNOWN), false);
});

test('a non-200 response is not success', () => {
  const o = backupIntegrityOutcome(HTTPFAIL);
  assert.equal(o.ok, false);
  assert.equal(o.status, 500);
  assert.equal(backupIntegritySucceeded(HTTPFAIL), false);
});

test('null/undefined/empty responses are unknown, not success', () => {
  for (const v of [null, undefined, {}, { status: 200 }]) {
    const o = backupIntegrityOutcome(v);
    assert.equal(o.ok, false, JSON.stringify(v));
    assert.equal(o.result, 'unknown', JSON.stringify(v));
  }
  assert.equal(backupIntegritySucceeded(null), false);
  assert.equal(backupIntegritySucceeded(undefined), false);
});

test('a pass without sha256_match is not success', () => {
  const r = { status: 200, body: { result: 'pass', bytes: 10, sha256_match: false } };
  assert.equal(backupIntegritySucceeded(r), false);
});

test('replayed is detected from the body', () => {
  const r = { status: 200, body: { result: 'pass', sha256_match: true, replayed: true } };
  assert.equal(backupIntegrityOutcome(r).replayed, true);
});

test('backupDirValid accepts an absolute clean path', () => {
  assert.deepEqual(backupDirValid('/var/backups/baft/2026-01-01'), { ok: true, value: '/var/backups/baft/2026-01-01', reason: '' });
});

test('backupDirValid rejects empty, relative, traversal, whitespace and bad chars', () => {
  assert.equal(backupDirValid('').ok, false);
  assert.equal(backupDirValid('   ').ok, false);
  assert.equal(backupDirValid('relative/path').ok, false);
  assert.equal(backupDirValid('/a/../b').ok, false);
  assert.equal(backupDirValid('/a b').ok, false);
  assert.equal(backupDirValid('/a;rm').ok, false);
  assert.equal(backupDirValid(null).ok, false);
  assert.equal(backupDirValid(42).ok, false);
});

test('restoreCommand builds the command only for a valid dir', () => {
  assert.equal(restoreCommand('/var/backups/baft/x'), 'sudo scripts/restore.sh --stop --yes /var/backups/baft/x');
  assert.equal(restoreCommand('bad'), null);
  assert.equal(restoreCommand(''), null);
});

test('backupCommand is the fixed backup invocation', () => {
  assert.equal(backupCommand(), 'sudo scripts/backup.sh');
});

test('the Diagnostics integrity card uses the helper for its verdict', () => {
  const diag = source('pages/Diagnostics.tsx');
  assert.match(diag, /backupIntegrityOutcome\(vOut\)/);
  assert.match(diag, /backupIntegritySucceeded\(vOut\)/);
});
