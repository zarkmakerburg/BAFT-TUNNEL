import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');

// A doc may only cite a file digest it actually matches. The parity row for the
// PKI migration relies on a reverse-mutation hash to show the evidence was
// produced against the shipped file; a stale hash there is a false claim.
test('PANEL_REDESIGN_PARITY cites the real SHA-256 of pki-view.mjs', () => {
  const doc = read('../../docs/PANEL_REDESIGN_PARITY.md');
  const source = read('../src/pki-view.mjs');
  const digest = createHash('sha256').update(source).digest('hex');
  const cited = [...doc.matchAll(/SHA-256[^`\n]*`([0-9a-f]{8,64})…?`/g)].map((m) => m[1]);

  assert.ok(cited.length > 0, 'the parity doc must cite the reverse-mutation hash it relies on');
  assert.ok(
    cited.some((prefix) => digest.startsWith(prefix)),
    `the parity doc cites ${cited.join(', ')}, but pki-view.mjs hashes to ${digest}`,
  );
});
