// GET /v1/status warnings[], as the agent wrote them: the agent's severity through the published map,
// its text and next verbatim. The map and the pill label keys come from the generated contract module,
// so this panel cannot hold a second opinion about them; changing contracts/crl_failure_surface.json
// and regenerating is the only way to change them here.
//
// A status document with no warnings list at all is the one case where the caller derives a CRL or
// certificate warning locally (derive.ts), for an agent older than the field.
import { CRL_PANEL_SEVERITIES, CRL_SEVERITY_LABELS, CRL_SEVERITY_MAP } from './crl-contract.generated.mjs';

/** The dictionary key a visual severity's pill carries. */
export function warnLabel(visual) {
  return CRL_SEVERITY_LABELS[visual] ?? CRL_SEVERITY_LABELS.warn;
}

/** The panel's visual severity for a warning the agent published, or null when it named none we know. */
function visualFor(severity) {
  const visual = CRL_SEVERITY_MAP[severity];
  if (visual) return visual;
  // A panel-native name is already a visual; anything else is not invented, it is shown as a warning.
  return CRL_PANEL_SEVERITIES.includes(severity) ? severity : 'warn';
}

/**
 * @param {{ warnings?: Array<object> } | null | undefined} status
 * @param {(key: string) => string} t
 * @returns {Array<{ sev: string, res: string, text: string, next: string, href?: string }> | null}
 *   null when the agent publishes no warnings list, so the caller can fall back to its own derivation.
 */
export function agentWarnings(status, t) {
  const list = status?.warnings;
  if (!Array.isArray(list)) return null;
  return list.map((warning) => ({
    sev: visualFor(warning.severity),
    res: warning.id === 'crl' ? 'CRL' : t('servers.this'),
    text: warning.text == null ? '' : String(warning.text),
    next: warning.next == null ? '' : String(warning.next),
    href: warning.id === 'crl' || warning.id === 'certificate' ? '#/servers' : undefined
  }));
}
