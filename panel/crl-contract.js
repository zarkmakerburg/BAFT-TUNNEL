/* GENERATED FILE — do not edit. Source: contracts/crl_failure_surface.json (version 1).
   Written by scripts/panel-contract/generate.mjs; `--check` fails when this file and the contract
   disagree. The panel renders the agent's warnings verbatim, so the agent severity -> panel visual
   mapping and the pill label keys are read from the contract instead of restated here. */
(function () {
  'use strict';
  window.BAFT_CRL_CONTRACT = {
    source: "contracts/crl_failure_surface.json",
    version: 1,
    severities: ["error", "warning"],
    panelOnly: ["bad", "warn", "info"],
    severityMap: {
      error: "bad",
      warning: "warn"
    },
    severityLabels: {
      bad: "sev.error",
      warn: "sev.warning",
      info: "sev.info"
    }
  };
})();
