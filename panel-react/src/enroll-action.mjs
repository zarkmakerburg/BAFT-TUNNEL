// One decision for the outcome of an enrollment action (`confirm` / `deny`), so the page cannot
// show a failed request as if it worked. Kept in plain `.mjs` so it is testable without a DOM.

/**
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @param {'confirm' | 'deny'} action
 * @returns {{ ok: boolean, reason: string }}
 */
export function actionOutcome(response, action) {
  const body = response && response.body;
  const agentError = body && typeof body.error === 'string' ? body.error.trim() : '';
  const status = response && typeof response.status === 'number' ? response.status : null;
  // Signing only issues the certificate. Enrollment requires a later report from the node.
  const issued = action === 'confirm' && status === 202 && body?.state === 'issued-unconfirmed';
  const closed = action === 'deny' && status === 200 && body?.state === 'closed';
  if ((issued || closed) && body.error == null) return { ok: true, reason: '' };
  return { ok: false, reason: agentError || (status === null ? 'no answer' : `HTTP ${status}`) };
}
