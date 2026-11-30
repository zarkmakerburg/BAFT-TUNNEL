// The Agent classifies its own node certificate (`GET /v1/security.certificate_state`: ok /
// renew_soon / renew_now / expired / unknown, thresholds documented in `src/agent.rs`). An expired
// certificate fails every TLS handshake, so the panel shows the classification as it is and never
// re-derives a friendlier state from `certificate_seconds_remaining` — an older Agent that predates
// the field reads `unknown`, not `ok`.

const KINDS = { ok: 'ok', renew_soon: 'warn', renew_now: 'warn', expired: 'bad', unknown: 'unknown' };
const ACTION = { renew_soon: true, renew_now: true, expired: true };

/**
 * @param {{ tls?: boolean, certificate_state?: string } | null | undefined} security
 * @returns {{ state: keyof typeof KINDS, kind: 'ok' | 'warn' | 'bad' | 'unknown', needsAction: boolean }}
 */
export function certView(security) {
  const raw = security && typeof security.certificate_state === 'string' ? security.certificate_state : '';
  const state = Object.prototype.hasOwnProperty.call(KINDS, raw) ? raw : 'unknown';
  return { state, kind: KINDS[state], needsAction: ACTION[state] === true };
}
