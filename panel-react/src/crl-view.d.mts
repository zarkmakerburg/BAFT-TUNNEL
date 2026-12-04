/** Types for `crl-view.mjs`. */

export type CrlState = 'ok' | 'renew_soon' | 'renew_now' | 'expired' | 'unknown';

export interface CrlView {
  state: CrlState;
  kind: 'ok' | 'warn' | 'bad' | 'unknown';
  needsAction: boolean;
}

export function crlView(security: { tls?: boolean; crl_state?: string } | null | undefined): CrlView;
