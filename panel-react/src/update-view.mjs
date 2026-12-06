// Update/Rollback with version control and return path (M2 item 5).
//
// The Agent publishes an update notice at `GET /v1/update` (`state`, `installed`,
// `latest_tag`, `checked_unix`, `command`). The panel never installs or rolls back
// anything itself: it only reads that notice honestly and validates the backup
// directory an operator pastes into the manual rollback command, so a path can
// never be injected into the shell. This helper keeps that logic in one testable
// place, mirroring `backup-view.mjs` / `lifecycle-view.mjs`.

const UPDATE_STATES = new Set(['current', 'update_available', 'unknown_installed']);

/**
 * Honest outcome of the Agent's update notice.
 *
 * @param {any} update
 * @returns {{
 *   state: string,
 *   installed: string | null,
 *   latest_tag: string | null,
 *   checked_unix: number | null,
 *   command: string | null,
 *   update_available: boolean,
 *   unknown_installed: boolean,
 *   current: boolean,
 *   checked: boolean,
 *   reason: string,
 * }}
 */
export function updateNoticeOutcome(update) {
  const state = typeof update?.state === 'string' && UPDATE_STATES.has(update.state)
    ? update.state
    : 'unknown';
  const installed = typeof update?.installed === 'string' ? update.installed : null;
  const latest_tag = typeof update?.latest_tag === 'string' ? update.latest_tag : null;
  const checked_unix = typeof update?.checked_unix === 'number' ? update.checked_unix : null;
  const command = typeof update?.command === 'string' ? update.command : null;
  const update_available = state === 'update_available';
  const unknown_installed = state === 'unknown_installed';
  const current = state === 'current';
  const checked = checked_unix !== null;
  const reason = state === 'unknown' ? 'invalid_state' : '';
  return {
    state: state === 'unknown' ? 'unknown' : state,
    installed,
    latest_tag,
    checked_unix,
    command,
    update_available,
    unknown_installed,
    current,
    checked,
    reason,
  };
}

/** @param {any} update @returns {boolean} */
export function updateNotice(update) {
  return updateNoticeOutcome(update).state !== 'unknown';
}

/** @param {any} update @returns {boolean} */
export function updateAvailable(update) {
  return updateNoticeOutcome(update).update_available;
}

/** @param {any} update @returns {boolean} */
export function updateUnknownInstalled(update) {
  return updateNoticeOutcome(update).unknown_installed;
}

/** @param {any} update @returns {boolean} */
export function updateCurrent(update) {
  return updateNoticeOutcome(update).current;
}

/** @param {any} update @returns {string} */
export function updateState(update) {
  return updateNoticeOutcome(update).state;
}

/**
 * Compare two version strings. Returns -1/0/1 like Array.prototype.sort, or null when
 * either side is missing/unparseable. Never invents an ordering from a missing value.
 *
 * @param {unknown} installed
 * @param {unknown} latest
 * @returns {number | null}
 */
export function versionCompare(installed, latest) {
  const a = typeof installed === 'string' ? installed.trim() : '';
  const b = typeof latest === 'string' ? latest.trim() : '';
  if (!a || !b) return null;
  const pa = a.replace(/^v/i, '').split(/[.\-+]/).map((x) => parseInt(x, 10));
  const pb = b.replace(/^v/i, '').split(/[.\-+]/).map((x) => parseInt(x, 10));
  if (pa.some((n) => Number.isNaN(n)) || pb.some((n) => Number.isNaN(n))) return null;
  const n = Math.max(pa.length, pb.length);
  for (let i = 0; i < n; i++) {
    const x = pa[i] ?? 0;
    const y = pb[i] ?? 0;
    if (x < y) return -1;
    if (x > y) return 1;
  }
  return 0;
}

/**
 * Validate a backup directory argument for the rollback command (return path).
 * Same rules as `backupDirValid`: absolute, no traversal, no whitespace, safe chars.
 *
 * @param {unknown} value
 * @returns {{ ok: boolean, value: string, reason: string }}
 */
export function rollbackDirValid(value) {
  const v = typeof value === 'string' ? value.trim() : '';
  if (!v) return { ok: false, value: '', reason: 'empty' };
  if (!v.startsWith('/')) return { ok: false, value: v, reason: 'not_absolute' };
  if (v.includes('..')) return { ok: false, value: v, reason: 'traversal' };
  if (/\s/.test(v)) return { ok: false, value: v, reason: 'whitespace' };
  if (!/^\/[A-Za-z0-9._\-/]+$/.test(v)) return { ok: false, value: v, reason: 'invalid_chars' };
  return { ok: true, value: v, reason: '' };
}

/** @param {unknown} value @returns {string | null} */
export function rollbackCommand(value) {
  const r = rollbackDirValid(value);
  if (!r.ok) return null;
  return `sudo scripts/rollback.sh ${r.value}`;
}

/** Build the guarded update command. Validates the binary path and instance names. */
export function updateCommand(binary, instance) {
  const b = typeof binary === 'string' ? binary.trim() : '';
  const i = typeof instance === 'string' ? instance.trim() : '';
  if (!b) return null;
  if (!b.startsWith('/')) return null;
  if (/\s/.test(b) || b.includes('..')) return null;
  if (!/^\/[A-Za-z0-9._\-/]+$/.test(b)) return null;
  if (i && !/^[A-Za-z0-9][A-Za-z0-9_.-]{0,62}$/.test(i)) return null;
  const inst = i ? ` --instance ${i}` : '';
  return `sudo scripts/update.sh --binary ${b}${inst}`;
}

// Aliases mirroring other helpers' naming.
export const updateView = updateNoticeOutcome;
export const updateSucceeded = updateAvailable;
export const backupDirValid = rollbackDirValid;
