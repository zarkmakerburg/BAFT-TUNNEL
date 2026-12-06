// Generates the panel's CRL severity surface from contracts/crl_failure_surface.json.
//
// Both panels render GET /v1/status warnings[] verbatim, so the agent severity -> panel visual
// severity mapping and the pill label keys are published data, not panel opinions. This script is the
// only place those values are written down for the panel: it emits a classic script for panel/ and an
// ES module (plus its declarations) for panel-react/. `--check` fails when a committed output no
// longer matches the contract, so a hand-edited mapping or a stale generated file cannot pass CI.
//
// Dependencies: node's own fs/path/vm. It runs at build/test time; the panel fetches nothing.
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';

const root = path.resolve(import.meta.dirname, '..', '..');
const contractPath = 'contracts/crl_failure_surface.json';
const contract = JSON.parse(fs.readFileSync(path.join(root, contractPath), 'utf8'));

function fail(message) {
  console.error('panel contract: ' + message);
  process.exit(1);
}

const panel = contract.panel ?? {};
const severities = contract.warning?.severity_values;
const panelOnly = panel.panel_only_severities;
const severityMap = panel.severity_map;
const labels = panel.severity_labels;
if (!Array.isArray(severities) || !severities.length) fail('warning.severity_values must list the severities the agent emits');
if (!Array.isArray(panelOnly) || !panelOnly.length) fail("panel.panel_only_severities must list the panel's own visuals");
for (const severity of severities) {
  const visual = severityMap?.[severity];
  if (!visual) fail(`panel.severity_map has no visual for agent severity ${severity}`);
  if (!panelOnly.includes(visual)) fail(`panel.severity_map sends ${severity} to ${visual}, which is not one of the panel's own severities`);
}
for (const visual of panelOnly) {
  if (typeof labels?.[visual] !== 'string' || !labels[visual]) fail(`panel.severity_labels has no label key for ${visual}`);
}
for (const severity of Object.keys(severityMap ?? {})) {
  if (!severities.includes(severity)) fail(`panel.severity_map maps ${severity}, which the contract never lets the agent emit`);
}

// Every label key must exist in the classic dictionary in both languages: a contract edit that points
// at a missing or empty key would otherwise put the raw key in the pill.
const sandbox = { window: {} };
vm.runInNewContext(fs.readFileSync(path.join(root, 'panel', 'i18n.js'), 'utf8'), sandbox, { filename: 'panel/i18n.js' });
const dictionary = sandbox.window.BAFT_I18N;
for (const lang of ['fa', 'en']) {
  if (!dictionary?.[lang]) fail(`panel/i18n.js has no ${lang} dictionary`);
  for (const visual of panelOnly) {
    const key = labels[visual];
    if (typeof dictionary[lang][key] !== 'string' || !dictionary[lang][key]) {
      fail(`panel/i18n.js ${lang} has no string for label ${key}`);
    }
  }
}

const quote = (value) => JSON.stringify(value);
const mapped = severities.filter((severity) => Object.prototype.hasOwnProperty.call(severityMap, severity));
const pairs = (object, keys, indent = '    ') => keys.map((key) => `${indent}${key}: ${quote(object[key])}`).join(',\n');

const classic = `/* GENERATED FILE — do not edit. Source: ${contractPath} (version ${contract.version}).
   Written by scripts/panel-contract/generate.mjs; \`--check\` fails when this file and the contract
   disagree. The panel renders the agent's warnings verbatim, so the agent severity -> panel visual
   mapping and the pill label keys are read from the contract instead of restated here. */
(function () {
  'use strict';
  window.BAFT_CRL_CONTRACT = {
    source: ${quote(contractPath)},
    version: ${contract.version},
    severities: [${severities.map(quote).join(', ')}],
    panelOnly: [${panelOnly.map(quote).join(', ')}],
    severityMap: {
${pairs(severityMap, mapped, '      ')}
    },
    severityLabels: {
${pairs(labels, panelOnly, '      ')}
    }
  };
})();
`;

const esm = `// GENERATED FILE — do not edit. Source: ${contractPath} (version ${contract.version}).
// Written by scripts/panel-contract/generate.mjs; \`--check\` fails when this file and the contract
// disagree. See panel/crl-contract.js for why these values come from the contract.
export const CRL_SEVERITIES = [${severities.map(quote).join(', ')}];
export const CRL_PANEL_SEVERITIES = [${panelOnly.map(quote).join(', ')}];
export const CRL_SEVERITY_MAP = {
${pairs(severityMap, mapped, '  ')}
};
export const CRL_SEVERITY_LABELS = {
${pairs(labels, panelOnly, '  ')}
};
`;

const types = `// GENERATED FILE — do not edit. Declarations for crl-contract.generated.mjs.
export type CrlAgentSeverity = ${severities.map(quote).join(' | ')};
export type CrlPanelSeverity = ${panelOnly.map(quote).join(' | ')};
export declare const CRL_SEVERITIES: readonly CrlAgentSeverity[];
export declare const CRL_PANEL_SEVERITIES: readonly CrlPanelSeverity[];
export declare const CRL_SEVERITY_MAP: Readonly<Record<CrlAgentSeverity, CrlPanelSeverity>>;
export declare const CRL_SEVERITY_LABELS: Readonly<Record<CrlPanelSeverity, string>>;
`;

const outputs = [
  ['panel/crl-contract.js', classic],
  ['panel-react/src/crl-contract.generated.mjs', esm],
  ['panel-react/src/crl-contract.generated.d.mts', types]
];

const check = process.argv.includes('--check');
let stale = 0;
for (const [file, body] of outputs) {
  const target = path.join(root, file);
  const current = fs.existsSync(target) ? fs.readFileSync(target, 'utf8') : null;
  if (current === body) {
    console.log('current: ' + file);
    continue;
  }
  if (check) {
    stale += 1;
    console.error(`stale: ${file} does not match ${contractPath} — run node scripts/panel-contract/generate.mjs`);
    continue;
  }
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, body);
  console.log('wrote: ' + file);
}
if (stale) process.exit(1);
