// The Agent already classifies its CRL (`GET /v1/security.crl_state`: ok / renew_soon / renew_now /
// expired / unknown, with the thresholds documented in `src/agent.rs`). The panel must show that
// classification as it is — an expired CRL means peers refuse every connection — and must never
// re-derive a friendlier state from the seconds count.

const KINDS = { ok: 'ok', renew_soon: 'warn', renew_now: 'warn', expired: 'bad', unknown: 'unknown' };
const ACTION = { renew_soon: true, renew_now: true, expired: true };

/**
 * @param {{ tls?: boolean, crl_state?: string } | null | undefined} security
 * @returns {{ state: keyof typeof KINDS, kind: 'ok' | 'warn' | 'bad' | 'unknown', needsAction: boolean }}
 */
export function crlView(security) {
  const raw = security && typeof security.crl_state === 'string' ? security.crl_state : '';
  const state = Object.prototype.hasOwnProperty.call(KINDS, raw) ? raw : 'unknown';
  return { state, kind: KINDS[state], needsAction: ACTION[state] === true };
}
