// Four slices landed on the same dictionaries (#551's denial strings, #552's CRL states, #553's
// offer states, #557's certificate states). `check:i18n` compares the two languages but collapses duplicates with a Set, so a
// key defined twice in one language would silently keep its last value. Guard the consolidation:
// every key in a language appears once, and each key the merged slices rely on survives.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const i18n = fs.readFileSync(new URL('../src/i18n.ts', import.meta.url), 'utf8');
const extra = i18n.split('const EXTRA:')[1];
const faBlock = extra.split('  fa: {')[1].split('\n  },\n  en: {')[0];
const enBlock = extra.split('  en: {')[1].split('\n  },\n};')[0];
const keys = (source) => [...source.matchAll(/^\s*'((?:[^'\\]|\\.)+)'\s*:/gm)].map((m) => m[1].replace(/\\'/g, "'"));

test('no React EXTRA key is defined twice in one language', () => {
  for (const [lang, block] of [['fa', faBlock], ['en', enBlock]]) {
    const list = keys(block);
    const duplicated = [...new Set(list.filter((key, index) => list.indexOf(key) !== index))];
    assert.deepEqual(duplicated, [], `${lang} defines ${duplicated.join(', ')} more than once`);
  }
});

test('every key the merged slices rely on exists exactly once per language', () => {
  const required = [
    'fleet.add.denied',
    'fleet.enr.expired',
    'fleet.enr.expired.hint',
    'fleet.enr.unlisted',
    'fleet.enr.unlisted.hint',
    'crl.state.ok',
    'crl.state.renew_soon',
    'crl.state.renew_now',
    'crl.state.expired',
    'crl.state.unknown',
    'crl.next.renew_soon',
    'crl.next.renew_now',
    'crl.next.expired',
    'crl.refused',
    'crl.next',
    'cert.state.ok',
    'cert.state.renew_soon',
    'cert.state.renew_now',
    'cert.state.expired',
    'cert.state.unknown',
    'cert.next.renew_soon',
    'cert.next.renew_now',
    'cert.next.expired',
  ];
  for (const key of required) {
    assert.equal(keys(faBlock).filter((k) => k === key).length, 1, `fa must define ${key} once`);
    assert.equal(keys(enBlock).filter((k) => k === key).length, 1, `en must define ${key} once`);
  }
});
