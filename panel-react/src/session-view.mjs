// What the panel may claim about an operator session (ADR-0061).
//
// The Agent decides every request. These helpers only read the answers it gives, so the panel can
// show the right screen and the right message. A role shown here is never a permission: a hidden
// button is not a refusal, and the server still answers 403 to a request the role may not make.

export const ROLES = ['viewer', 'operator', 'administrator', 'owner'];

const RANK = { viewer: 0, operator: 1, administrator: 2, owner: 3 };

/**
 * Order of a role, or -1 when the value is not a role the Agent knows.
 * @param {unknown} role
 * @returns {number}
 */
export function roleRank(role) {
  return typeof role === 'string' && Object.hasOwn(RANK, role) ? RANK[role] : -1;
}

/**
 * Whether `role` reaches at least `need`. An unknown role reaches nothing.
 * @param {unknown} role
 * @param {string} need
 * @returns {boolean}
 */
export function can(role, need) {
  const have = roleRank(role);
  const want = roleRank(need);
  return have >= 0 && want >= 0 && have >= want;
}

const text = (value) => (typeof value === 'string' ? value.trim() : '');

/**
 * The reason the Agent gave for a refusal, as a short string. Never a secret: the Agent sends a
 * fixed phrase or a `reason` code, and this keeps only that.
 * @param {any} body
 * @returns {string}
 */
export function reasonOf(body) {
  if (!body || typeof body !== 'object') return '';
  return text(body.error) || text(body.reason) || text(body.detail);
}

/**
 * The result of `POST /v1/auth/login` or `POST /v1/auth/renew`.
 * Success needs status 200, a session token with the Agent's prefix, and a known role. Anything
 * else is a refusal, and the token is not kept.
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {{ ok: boolean, token: string, operator: string, role: string, expires: number | null, reason: string, retryAfter: number | null }}
 */
export function sessionOutcome(response) {
  const status = response && typeof response.status === 'number' ? response.status : null;
  const body = response && response.body && typeof response.body === 'object' ? response.body : {};
  const token = text(body.session);
  const role = ROLES.includes(body.role) ? body.role : '';
  const ok = status === 200 && token.startsWith('btops_') && role !== '';
  const retryAfter = typeof body.retry_after_s === 'number' && body.retry_after_s > 0 ? body.retry_after_s : null;
  return {
    ok,
    token: ok ? token : '',
    operator: ok ? text(body.operator) : '',
    role: ok ? role : '',
    expires: typeof body.expires_unix === 'number' ? body.expires_unix : null,
    reason: ok ? '' : reasonOf(body),
    retryAfter,
  };
}

/**
 * `GET /v1/auth/whoami`, as the panel needs it. An answer that is not one of the two credential
 * kinds is `unknown`, and then no role is claimed.
 * @param {any} body
 * @returns {{ kind: 'operator_session' | 'agent_token' | 'unknown', operator: string, role: string, permissions: string[], mayApprove: boolean, expires: number | null }}
 */
export function identityView(body) {
  const b = body && typeof body === 'object' ? body : {};
  const kind = b.kind === 'operator_session' || b.kind === 'agent_token' ? b.kind : 'unknown';
  return {
    kind,
    operator: text(b.operator),
    role: ROLES.includes(b.role) ? b.role : '',
    permissions: Array.isArray(b.permissions) ? b.permissions.filter((p) => typeof p === 'string') : [],
    mayApprove: b.may_approve_privileged === true,
    expires: typeof b.expires_unix === 'number' ? b.expires_unix : null,
  };
}

/**
 * The message key for a refused request. 401 and 403 are different problems and get different
 * words: one means "sign in again", the other means "this account may not do that".
 * @param {number | null | undefined} status
 * @param {any} body
 * @returns {{ key: string, vars: Record<string, string | number> }}
 */
export function authFailure(status, body) {
  const reason = text(body && body.reason);
  if (status === 401) {
    if (reason === 'session_expired') return { key: 'auth.err.expired', vars: {} };
    if (reason === 'session_revoked') return { key: 'auth.err.revoked', vars: {} };
    if (reason === 'account_disabled') return { key: 'auth.err.disabled', vars: {} };
    return { key: 'auth.err.bad', vars: {} };
  }
  if (status === 403) return { key: 'auth.err.forbidden', vars: {} };
  if (status === 429) {
    const s = body && typeof body.retry_after_s === 'number' ? body.retry_after_s : 0;
    return { key: 'auth.err.locked', vars: { s } };
  }
  if (status === 503) return { key: 'auth.err.nostore', vars: {} };
  return { key: 'fail', vars: {} };
}

/**
 * Seconds left on a session, or null when the Agent did not say. A negative value means expired.
 * @param {number | null | undefined} expires unix seconds
 * @param {number} now unix seconds
 * @returns {number | null}
 */
export function sessionRemaining(expires, now) {
  if (typeof expires !== 'number' || !Number.isFinite(expires)) return null;
  if (typeof now !== 'number' || !Number.isFinite(now)) return null;
  return Math.round(expires - now);
}

/**
 * Whether a session should be renewed now: it is a session, it has an expiry, and less than a
 * quarter of its life is left. The Agent caps every renewal at the session's hard limit.
 * @param {{ kind?: string, expires?: number | null } | null | undefined} identity
 * @param {number} now unix seconds
 * @param {number} lifetime seconds of one session
 * @returns {boolean}
 */
export function shouldRenew(identity, now, lifetime) {
  if (!identity || identity.kind !== 'operator_session') return false;
  const left = sessionRemaining(identity.expires, now);
  if (left === null) return false;
  return left <= Math.max(60, Math.floor(lifetime / 4));
}
