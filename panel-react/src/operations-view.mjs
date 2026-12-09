// The operation ledger as the panel reads it (ADR-0060 decision 4, ADR-0061).
//
// `GET /v1/operations` answers `{ operations, total, returned, limit, offset, next_offset }`.
// `total` counts the records that match the filter, so paging is over the filtered view. A record
// that the Agent marked `interrupted` has no known outcome and is never shown as success.

export const OP_STATES = ['queued', 'running', 'succeeded', 'failed', 'cancelled', 'interrupted'];
export const OP_KINDS = ['tunnel.lifecycle', 'tunnel.edit', 'tunnel.remove', 'setup.apply'];
export const PAGE_SIZES = [10, 25, 50, 100];

const FINAL = new Set(['succeeded', 'failed', 'cancelled']);

/**
 * Whether a state is an outcome the Agent will not change again.
 * @param {unknown} state
 * @returns {boolean}
 */
export function isFinal(state) {
  return typeof state === 'string' && FINAL.has(state);
}

/**
 * The pill kind for a state. `interrupted` is a warning, not a success and not a failure: the
 * process that owned the record went away before it finished.
 * @param {unknown} state
 * @returns {'ok' | 'bad' | 'warn' | 'info' | 'unknown'}
 */
export function stateKind(state) {
  switch (state) {
    case 'succeeded':
      return 'ok';
    case 'failed':
      return 'bad';
    case 'cancelled':
      return 'warn';
    case 'interrupted':
      return 'warn';
    case 'running':
      return 'info';
    case 'queued':
      return 'unknown';
    default:
      return 'unknown';
  }
}

/**
 * `YYYY-MM-DD` from a date input as unix seconds at 00:00 UTC, or null when the value is not a
 * date. The Agent compares `started_unix`, so the panel sends a real instant and never a guess.
 * @param {unknown} value
 * @returns {number | null}
 */
export function dateToUnix(value) {
  if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(value)) return null;
  const ms = Date.parse(`${value}T00:00:00Z`);
  return Number.isFinite(ms) ? Math.floor(ms / 1000) : null;
}

/**
 * The query string for `GET /v1/operations`. Only parameters the Agent accepts are sent, and a
 * value it would refuse (an unknown kind or state, a limit outside 1..100) is left out instead of
 * being sent as a request the Agent must reject.
 * @param {{ limit?: number, offset?: number, kind?: string, state?: string, target?: string, since?: string, until?: string } | null | undefined} filter
 * @returns {string}
 */
export function operationsQuery(filter) {
  const f = filter && typeof filter === 'object' ? filter : {};
  const parts = [];
  const limit = Number.isInteger(f.limit) ? Math.min(100, Math.max(1, f.limit)) : 25;
  parts.push(`limit=${limit}`);
  if (Number.isInteger(f.offset) && f.offset > 0) parts.push(`offset=${f.offset}`);
  if (OP_KINDS.includes(f.kind)) parts.push(`kind=${encodeURIComponent(f.kind)}`);
  if (OP_STATES.includes(f.state)) parts.push(`state=${f.state}`);
  const target = typeof f.target === 'string' ? f.target.trim() : '';
  if (target && target.length <= 64 && /^[\x21-\x7e]+$/.test(target)) parts.push(`target=${encodeURIComponent(target)}`);
  const since = dateToUnix(f.since);
  const until = dateToUnix(f.until);
  if (since !== null) parts.push(`since=${since}`);
  if (until !== null) parts.push(`until=${until}`);
  return parts.join('&');
}

/**
 * A page of the ledger. A body that is not the Agent's shape is an error, not an empty list: the
 * panel must not show "no operations" when it did not read an answer.
 * @param {any} body
 * @returns {{ items: any[], total: number, returned: number, limit: number, offset: number, nextOffset: number | null, error: string }}
 */
export function operationsPage(body) {
  const empty = { items: [], total: 0, returned: 0, limit: 0, offset: 0, nextOffset: null, error: '' };
  if (!body || typeof body !== 'object' || !Array.isArray(body.operations)) {
    return { ...empty, error: 'shape' };
  }
  const items = body.operations.filter((r) => r && typeof r === 'object' && typeof r.id === 'string');
  const total = Number.isInteger(body.total) ? body.total : items.length;
  const offset = Number.isInteger(body.offset) ? body.offset : 0;
  const nextOffset = Number.isInteger(body.next_offset) ? body.next_offset : null;
  return {
    items,
    total,
    returned: Number.isInteger(body.returned) ? body.returned : items.length,
    limit: Number.isInteger(body.limit) ? body.limit : items.length,
    offset,
    nextOffset,
    error: '',
  };
}

/**
 * How long an operation took, in seconds, or null when the Agent did not report it. A running
 * record's duration is the time since it started, which the Agent already computes.
 * @param {any} record
 * @returns {number | null}
 */
export function durationSeconds(record) {
  if (!record || typeof record !== 'object') return null;
  if (typeof record.duration_s === 'number' && Number.isFinite(record.duration_s) && record.duration_s >= 0) {
    return Math.round(record.duration_s);
  }
  return null;
}

/**
 * The one-line summary of a record's result: the Agent's own `detail`, else the `result` object's
 * `error` or `result` string. Nothing is invented when the record carries neither.
 * @param {any} record
 * @returns {string}
 */
export function resultSummary(record) {
  if (!record || typeof record !== 'object') return '';
  if (typeof record.detail === 'string' && record.detail.trim()) return record.detail.trim();
  const result = record.result;
  if (result && typeof result === 'object') {
    for (const key of ['error', 'reason', 'result', 'detail']) {
      if (typeof result[key] === 'string' && result[key].trim()) return result[key].trim();
    }
  }
  return '';
}
