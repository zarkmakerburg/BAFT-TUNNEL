/** Types for `cert-view.mjs`. */

export type CertState = 'ok' | 'renew_soon' | 'renew_now' | 'expired' | 'unknown';

export function certView(
  security: { tls?: boolean; certificate_state?: string } | null | undefined,
): { state: CertState; kind: 'ok' | 'warn' | 'bad' | 'unknown'; needsAction: boolean };
