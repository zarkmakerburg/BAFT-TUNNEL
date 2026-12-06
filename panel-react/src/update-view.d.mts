/** Types for `update-view.mjs`. */

export interface UpdateNoticeOutcome {
  state: string;
  installed: string | null;
  latest_tag: string | null;
  checked_unix: number | null;
  command: string | null;
  update_available: boolean;
  unknown_installed: boolean;
  current: boolean;
  checked: boolean;
  reason: string;
}

export interface RollbackDirValidation {
  ok: boolean;
  value: string;
  reason: string;
}

export function updateNoticeOutcome(update: any): UpdateNoticeOutcome;
export function updateNotice(update: any): boolean;
export function updateAvailable(update: any): boolean;
export function updateUnknownInstalled(update: any): boolean;
export function updateCurrent(update: any): boolean;
export function updateState(update: any): string;
export function versionCompare(installed: unknown, latest: unknown): number | null;
export function rollbackDirValid(value: unknown): RollbackDirValidation;
export function rollbackCommand(value: unknown): string | null;
export function updateCommand(binary: unknown, instance: unknown): string | null;
export const updateView: typeof updateNoticeOutcome;
export const updateSucceeded: typeof updateAvailable;
export const backupDirValid: typeof rollbackDirValid;
