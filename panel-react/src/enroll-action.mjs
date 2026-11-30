// One decision for the outcome of an enrollment action (`confirm` / `deny`), so the page cannot
// show a failed request as if it worked. Kept in plain `.mjs` so it is testable without a DOM.

/**
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {{ ok: boolean, reason: string }}
 */
export function actionOutcome(response) {
  if (response && response.status === 200) return { ok: true, reason: '' };
  const body = response && response.body;
  const agentError = body && typeof body.error === 'string' ? body.error.trim() : '';
  const status = response && typeof response.status === 'number' ? response.status : null;
  return { ok: false, reason: agentError || (status === null ? 'no answer' : `HTTP ${status}`) };
}
