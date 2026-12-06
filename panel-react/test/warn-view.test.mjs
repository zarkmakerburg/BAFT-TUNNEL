// The React panel's warnings surface: the agent's severity, text and next are rendered as published,
// and the severity map plus the pill label keys come from the generated contract module rather than a
// table in the panel. Mutating contracts/crl_failure_surface.json without regenerating fails
// scripts/panel-contract/generate.mjs --check, and the first test here fails on the same drift.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

import {
  CRL_PANEL_SEVERITIES,
  CRL_SEVERITIES,
  CRL_SEVERITY_LABELS,
  CRL_SEVERITY_MAP
} from '../src/crl-contract.generated.mjs';
import { agentWarnings, warnLabel } from '../src/warn-view.mjs';

const contract = JSON.parse(fs.readFileSync(new URL('../../contracts/crl_failure_surface.json', import.meta.url), 'utf8'));
const readScript = (relative) => {
  const sandbox = { window: {} };
  vm.runInNewContext(fs.readFileSync(new URL(relative, import.meta.url), 'utf8'), sandbox, { filename: relative });
  return sandbox.window;
};
const t = (key) => ({ 'servers.this': 'this server' })[key] ?? key;
const warning = {
  id: 'crl',
  state: 'unknown',
  severity: contract.warning.severity_by_state.unknown,
  text: 'the CRL file cannot be used, so this node refuses every new connection: two CRLs from the same issuer',
  next: contract.remedies[0].text
};

test('the generated modules are the published contract', () => {
  assert.deepEqual(CRL_SEVERITIES, contract.warning.severity_values);
  assert.deepEqual(CRL_PANEL_SEVERITIES, contract.panel.panel_only_severities);
  assert.deepEqual({ ...CRL_SEVERITY_MAP }, contract.panel.severity_map);
  assert.deepEqual({ ...CRL_SEVERITY_LABELS }, contract.panel.severity_labels);
  // The classic module is loaded in its own realm, so compare by value rather than by prototype.
  const classic = readScript('../../panel/crl-contract.js').BAFT_CRL_CONTRACT;
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  assert.ok(same(classic.severityMap, contract.panel.severity_map), 'the classic panel reads a different map');
  assert.ok(same(classic.severityLabels, contract.panel.severity_labels), 'the classic panel reads different labels');
  assert.ok(same(classic.severities, contract.warning.severity_values));
  assert.ok(same(classic.panelOnly, contract.panel.panel_only_severities));
});

test('every published severity renders with the contract visual and label', () => {
  for (const severity of contract.warning.severity_values) {
    const [shown] = agentWarnings({ warnings: [{ ...warning, severity }] }, t);
    assert.equal(shown.sev, contract.panel.severity_map[severity], severity);
    assert.equal(warnLabel(shown.sev), contract.panel.severity_labels[shown.sev]);
  }
});

test('an agent warning is rendered verbatim, not re-derived', () => {
  const [shown] = agentWarnings({ warnings: [warning] }, t);
  assert.equal(shown.sev, 'bad');
  assert.equal(shown.text, warning.text);
  assert.equal(shown.next, warning.next, 'the panel substituted its own remedy');
  assert.equal(shown.res, 'CRL');
  assert.equal(shown.href, '#/servers');
});

test('a severity the contract does not publish is not invented', () => {
  const [shown] = agentWarnings({ warnings: [{ ...warning, severity: 'fatal' }] }, t);
  assert.equal(shown.sev, 'warn');
  assert.equal(shown.text, warning.text);
});

test('a panel-native severity passes through as itself', () => {
  const [shown] = agentWarnings({ warnings: [{ ...warning, severity: 'info' }] }, t);
  assert.equal(shown.sev, 'info');
});

test('no warnings list means the caller may derive locally', () => {
  assert.equal(agentWarnings({}, t), null);
  assert.equal(agentWarnings(null, t), null);
  assert.equal(agentWarnings({ warnings: 'error' }, t), null);
});

test('the panel derives a CRL warning only when the agent published none', () => {
  const derive = fs.readFileSync(new URL('../src/derive.ts', import.meta.url), 'utf8');
  assert.match(derive, /agentWarnings\(s, t\)/, 'the status warnings must be read');
  assert.match(derive, /if \(decided\)[\s\S]*else if \(sec\.tls\)/, 'the local derivation must be the fallback branch');
  const parts = fs.readFileSync(new URL('../src/pages/parts.tsx', import.meta.url), 'utf8');
  assert.doesNotMatch(parts, /sev\.(?:error|warning|info)/, 'the pill label must come from the generated contract');
  assert.match(parts, /warnLabel\(/, 'the pill must use the generated label');
});
