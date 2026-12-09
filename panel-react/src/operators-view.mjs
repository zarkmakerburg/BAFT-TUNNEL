// Operator accounts as the panel reads them (ADR-0061).
//
// `GET /v1/operators` is owner-only and answers `{ operators: [{ operator, role, disabled,
// active_sessions, locked, created_unix }], count }`. The panel shows what the Agent reports and
// never a password, a hash or a session secret: the Agent does not send them.

import { ROLES, can } from './session-view.mjs';

export const ACCOUNT_ROLES = ROLES;

/**
 * The account list, normalised. A body that is not the Agent's shape is an error, not an empty
 * list, so the page can say "could not read" instead of "no accounts".
 * @param {any} body
 * @returns {{ accounts: { operator: string, role: string, disabled: boolean, activeSessions: number, locked: boolean, created: number | null }[], error: string }}
 */
export function accountsList(body) {
  if (!body || typeof body !== 'object' || !Array.isArray(body.operators)) {
    return { accounts: [], error: 'shape' };
  }
  const accounts = body.operators
    .filter((a) => a && typeof a === 'object' && typeof a.operator === 'string' && a.operator)
    .map((a) => ({
      operator: a.operator,
      role: ROLES.includes(a.role) ? a.role : '',
      disabled: a.disabled === true,
      activeSessions: Number.isInteger(a.active_sessions) && a.active_sessions >= 0 ? a.active_sessions : 0,
      locked: a.locked === true,
      created: typeof a.created_unix === 'number' ? a.created_unix : null,
    }));
  return { accounts, error: '' };
}

/**
 * The result of an account change (`POST /v1/operators`, `/role`, `/disable`, `/revoke`).
 * 200 and 201 are success. 409 carries the Agent's own phrase, for example the last owner rule.
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {{ ok: boolean, status: number | null, reason: string, revoked: number | null }}
 */
export function accountOutcome(response) {
  const status = response && typeof response.status === 'number' ? response.status : null;
  const body = response && response.body && typeof response.body === 'object' ? response.body : {};
  const ok = status === 200 || status === 201;
  const reason = typeof body.error === 'string' ? body.error.trim() : '';
  const revoked = typeof body.revoked_sessions === 'number' ? body.revoked_sessions : null;
  return { ok, status, reason: ok ? '' : reason, revoked };
}

/**
 * Only an owner may manage accounts. This hides the controls; the Agent still refuses the request
 * for any other role.
 * @param {unknown} role
 * @returns {boolean}
 */
export function canManageAccounts(role) {
  return can(role, 'owner');
}

/**
 * Whether a change would remove the last enabled owner, which the Agent refuses with 409. The
 * panel uses this to explain the rule before the request, not to replace the refusal.
 * @param {{ operator: string, role: string, disabled: boolean }[]} accounts
 * @param {string} operator
 * @returns {boolean}
 */
export function isLastEnabledOwner(accounts, operator) {
  if (!Array.isArray(accounts)) return false;
  const owners = accounts.filter((a) => a && a.role === 'owner' && !a.disabled);
  return owners.length === 1 && owners[0].operator === operator;
}
