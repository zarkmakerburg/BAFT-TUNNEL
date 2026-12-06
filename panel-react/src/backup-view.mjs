// Backup/Restore with integrity verification (M2 item 4).
//
// Backup and restore themselves run on the host through the CLI scripts
// (`scripts/backup.sh`, `scripts/restore.sh`); the React panel never runs them. What the panel
// can do is verify the system's integrity through the Agent's existing `POST /v1/verify`
// endpoint, and validate the restore input before an operator copies a command. This helper keeps
// that logic in one testable place so the panel never claims a backup/restore succeeded on a
// failed, unknown or in-progress probe.

/**
 * Honest outcome of an integrity probe (`POST /v1/verify`).
 *
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {{
 *   ok: boolean,
 *   status: number | null,
 *   result: string,
 *   bytes: number | null,
 *   sha256_match: boolean | null,
 *   duration_ms: number | null,
 *   timestamp: number | null,
 *   peer_id: string | null,
 *   tunnel_id: string | null,
 *   direction: string | null,
 *   receipt_id: string | null,
 *   replayed: boolean,
 *   reason: string,
 * }}
 */
export function backupIntegrityOutcome(response) {
  const status = response && typeof response.status === 'number' ? response.status : null;
  const body = response && response.body && typeof response.body === 'object' && !Array.isArray(response.body)
    ? response.body
    : null;
  const result = body && typeof body.result === 'string' ? body.result : null;
  const ok = status === 200 && result === 'pass' && body.sha256_match === true;
  const raw = body ? (body.detail ?? body.error ?? body.reason) : '';
  const reason = typeof raw === 'string' ? raw.trim() : '';
  return {
    ok,
    status,
    result: result ?? 'unknown',
    bytes: typeof body?.bytes === 'number' ? body.bytes : null,
    sha256_match: typeof body?.sha256_match === 'boolean' ? body.sha256_match : null,
    duration_ms: typeof body?.duration_ms === 'number' ? body.duration_ms : null,
    timestamp: typeof body?.timestamp === 'number' ? body.timestamp : null,
    peer_id: typeof body?.peer_id === 'string' ? body.peer_id : null,
    tunnel_id: typeof body?.tunnel_id === 'string' ? body.tunnel_id : null,
    direction: typeof body?.direction === 'string' ? body.direction : null,
    receipt_id: typeof body?.receipt_id === 'string' ? body.receipt_id : null,
    replayed: body?.replayed === true,
    reason: ok ? '' : reason,
  };
}

/**
 * @param {{ status?: number, body?: any } | null | undefined} response
 * @returns {boolean}
 */
export function backupIntegritySucceeded(response) {
  return backupIntegrityOutcome(response).ok;
}

/**
 * Validate a backup directory argument for the restore command.
 *
 * Returns `{ ok, value, reason }`. A valid value is an absolute path without
 * traversal segments or whitespace, so it cannot be injected into the shell command.
 *
 * @param {unknown} value
 * @returns {{ ok: boolean, value: string, reason: string }}
 */
export function backupDirValid(value) {
  const v = typeof value === 'string' ? value.trim() : '';
  if (!v) return { ok: false, value: '', reason: 'empty' };
  if (!v.startsWith('/')) return { ok: false, value: v, reason: 'not_absolute' };
  if (v.includes('..')) return { ok: false, value: v, reason: 'traversal' };
  if (/\s/.test(v)) return { ok: false, value: v, reason: 'whitespace' };
  if (!/^\/[A-Za-z0-9._\-/]+$/.test(v)) return { ok: false, value: v, reason: 'invalid_chars' };
  return { ok: true, value: v, reason: '' };
}

/**
 * Build the restore command for a validated backup directory, or null when invalid.
 *
 * @param {unknown} value
 * @returns {string | null}
 */
export function restoreCommand(value) {
  const r = backupDirValid(value);
  if (!r.ok) return null;
  return `sudo scripts/restore.sh --stop --yes ${r.value}`;
}

/**
 * Build the backup command. The backup takes no operator argument.
 *
 * @returns {string}
 */
export function backupCommand() {
  return 'sudo scripts/backup.sh';
}
