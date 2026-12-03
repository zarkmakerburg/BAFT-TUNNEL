// What the panel may claim after `POST /v1/pair/approve`.
//
// The Agent answers 200 `{"ok": true}` only after the root helper accepted the decision for the
// exact pending join request. A 4xx/5xx answer is a refusal; a 200 that does not carry `ok: true`
// is a contract failure and must not be reported as an approved pairing.

/**
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {{ ok: boolean, reason: string }}
 */
export function approveOutcome(response) {
  const status = response && typeof response.status === 'number' ? response.status : null;
  const body = response && response.body;
  const object = body && typeof body === 'object' && !Array.isArray(body);
  const ok = status === 200 && !!object && body.ok === true;
  const raw = object ? (body.error ?? body.detail ?? body.reason) : '';
  const reason = typeof raw === 'string' ? raw.trim() : '';
  return { ok, reason: ok ? '' : reason || (status === null ? 'no answer' : `HTTP ${status}`) };
}
