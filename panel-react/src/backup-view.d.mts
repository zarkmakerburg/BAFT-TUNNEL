/** Types for `backup-view.mjs`. */

export interface BackupIntegrityOutcome {
  ok: boolean;
  status: number | null;
  result: string;
  bytes: number | null;
  sha256_match: boolean | null;
  duration_ms: number | null;
  timestamp: number | null;
  peer_id: string | null;
  tunnel_id: string | null;
  direction: string | null;
  receipt_id: string | null;
  replayed: boolean;
  reason: string;
}

export interface BackupDirValidation {
  ok: boolean;
  value: string;
  reason: string;
}

export function backupIntegrityOutcome(
  response: { status?: number; body?: any } | null | undefined,
): BackupIntegrityOutcome;

export function backupIntegritySucceeded(
  response: { status?: number; body?: any } | null | undefined,
): boolean;

export function backupDirValid(value: unknown): BackupDirValidation;

export function restoreCommand(value: unknown): string | null;

export function backupCommand(): string;
