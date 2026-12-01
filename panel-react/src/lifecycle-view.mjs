// What the panel may claim after `POST /v1/tunnel/lifecycle`.
//
// The Agent answers 200 with `result: "applied"` when the action really took effect; a failed or
// rolled-back receipt can still carry `result`, verification and a reason, and 4xx/5xx answers are
// failures. A success toast or "started" state must therefore require both the status and the
// receipt result. Failed receipts stay available so the Tunnels page can render their verification
// and rollback details; they are never success.

/**
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {{ ok: boolean, receipt: any | null, reason: string }}
 */
export function lifecycleOutcome(response) {
  const status = response && typeof response.status === 'number' ? response.status : null;
  const body = response && response.body;
  const object = body && typeof body === 'object' && !Array.isArray(body);
  const receipt = object && typeof body.result === 'string' ? body : null;
  const ok = status === 200 && receipt?.result === 'applied';
  const raw = object ? (body.detail ?? body.error ?? body.reason) : '';
  const reason = typeof raw === 'string' ? raw.trim() : '';
  return { ok, receipt, reason: ok ? '' : reason };
}

/**
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {boolean}
 */
export function lifecycleSucceeded(response) {
  return lifecycleOutcome(response).ok;
}
