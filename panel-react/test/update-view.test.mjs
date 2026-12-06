import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

import { updateNoticeOutcome, updateAvailable, updateUnknownInstalled, updateCurrent, updateState, versionCompare, rollbackDirValid, rollbackCommand, updateCommand, updateView } from '../src/update-view.mjs';

const source = (path) => fs.readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8');

const UPDATE_AVAILABLE = {
  state: 'update_available',
  installed: '0.5.0',
  latest_tag: 'v0.6.0',
  checked_unix: 1_700_000_000,
  command: 'curl -fsSL ...',
};

const CURRENT = {
  state: 'current',
  installed: '0.6.0',
  latest_tag: 'v0.6.0',
  checked_unix: 1_700_000_000,
  command: null,
};

const UNKNOWN_INSTALLED = {
  state: 'unknown_installed',
  installed: '0.1.0',
  latest_tag: 'v0.6.0',
  checked_unix: 1_700_000_000,
  command: 'curl -fsSL ...',
};

test('an available update is reported honestly', () => {
  const o = updateNoticeOutcome(UPDATE_AVAILABLE);
  assert.equal(o.state, 'update_available');
  assert.equal(o.update_available, true);
  assert.equal(o.unknown_installed, false);
  assert.equal(o.current, false);
  assert.equal(o.installed, '0.5.0');
  assert.equal(o.latest_tag, 'v0.6.0');
  assert.equal(o.checked, true);
  assert.equal(updateAvailable(UPDATE_AVAILABLE), true);
  assert.equal(updateState(UPDATE_AVAILABLE), 'update_available');
});

test('a current node is not an update', () => {
  const o = updateNoticeOutcome(CURRENT);
  assert.equal(o.state, 'current');
  assert.equal(o.update_available, false);
  assert.equal(o.current, true);
  assert.equal(updateAvailable(CURRENT), false);
  assert.equal(updateCurrent(CURRENT), true);
});

test('an unknown installed version is reported, never as current', () => {
  const o = updateNoticeOutcome(UNKNOWN_INSTALLED);
  assert.equal(o.state, 'unknown_installed');
  assert.equal(o.update_available, false);
  assert.equal(o.unknown_installed, true);
  assert.equal(updateUnknownInstalled(UNKNOWN_INSTALLED), true);
});

test('a missing or malformed notice is unknown, never current or available', () => {
  assert.equal(updateNoticeOutcome(null).state, 'unknown');
  assert.equal(updateNoticeOutcome(undefined).state, 'unknown');
  assert.equal(updateNoticeOutcome({}).state, 'unknown');
  assert.equal(updateNoticeOutcome({ state: 'bogus' }).state, 'unknown');
  assert.equal(updateAvailable(null), false);
  assert.equal(updateAvailable({ state: 'bogus' }), false);
  assert.equal(updateNoticeOutcome({ state: 'bogus' }).reason, 'invalid_state');
});

test('versionCompare orders versions and refuses missing/unparseable input', () => {
  assert.equal(versionCompare('0.5.0', '0.6.0'), -1);
  assert.equal(versionCompare('0.6.0', '0.5.0'), 1);
  assert.equal(versionCompare('0.6.0', 'v0.6.0'), 0);
  assert.equal(versionCompare('', '0.6.0'), null);
  assert.equal(versionCompare('0.5.0', null), null);
  assert.equal(versionCompare('abc', '0.6.0'), null);
});

test('rollbackDirValid validates the return path', () => {
  assert.deepEqual(rollbackDirValid('/var/lib/baft-tunnel/backups/abc'), { ok: true, value: '/var/lib/baft-tunnel/backups/abc', reason: '' });
  assert.equal(rollbackDirValid('').ok, false);
  assert.equal(rollbackDirValid('relative/path').ok, false);
  assert.equal(rollbackDirValid('/tmp/../etc').ok, false);
  assert.equal(rollbackDirValid('/tmp/bad path').ok, false);
  assert.equal(rollbackDirValid('/tmp/bad;rm').ok, false);
});

test('rollbackCommand builds the command or null', () => {
  assert.equal(rollbackCommand('/var/lib/backup'), 'sudo scripts/rollback.sh /var/lib/backup');
  assert.equal(rollbackCommand('bad'), null);
});

test('updateCommand validates binary path and instance name', () => {
  assert.equal(updateCommand('/tmp/baft-tunnel', 'main'), 'sudo scripts/update.sh --binary /tmp/baft-tunnel --instance main');
  assert.equal(updateCommand('/tmp/baft-tunnel', ''), 'sudo scripts/update.sh --binary /tmp/baft-tunnel');
  assert.equal(updateCommand('baft-tunnel', 'main'), null);
  assert.equal(updateCommand('/tmp/bad path', 'main'), null);
  assert.equal(updateCommand('/tmp/baft-tunnel', 'bad name'), null);
});

test('derive.ts uses the helper for the update warning', () => {
  const derive = source('derive.ts');
  assert.match(derive, /updateNoticeOutcome\(d\.update\)/);
});

test('Settings renders the update notice through the helper', () => {
  const page = source('pages/Settings.tsx');
  assert.match(page, /updateNoticeOutcome\(d\?\.update\)/);
});
