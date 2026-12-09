/** Types for `operators-view.mjs`. */

export interface Account {
  operator: string;
  role: string;
  disabled: boolean;
  activeSessions: number;
  locked: boolean;
  created: number | null;
}

export interface AccountOutcome {
  ok: boolean;
  status: number | null;
  reason: string;
  revoked: number | null;
}

export const ACCOUNT_ROLES: string[];
export function accountsList(body: any): { accounts: Account[]; error: string };
export function accountOutcome(response: { status?: number; body?: any } | null | undefined): AccountOutcome;
export function canManageAccounts(role: unknown): boolean;
export function isLastEnabledOwner(accounts: Account[], operator: string): boolean;
