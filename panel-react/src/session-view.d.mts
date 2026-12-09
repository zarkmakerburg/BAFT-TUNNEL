/** Types for `session-view.mjs`. */

export type Role = 'viewer' | 'operator' | 'administrator' | 'owner';

export interface SessionOutcome {
  ok: boolean;
  token: string;
  operator: string;
  role: string;
  expires: number | null;
  reason: string;
  retryAfter: number | null;
}

export interface IdentityView {
  kind: 'operator_session' | 'agent_token' | 'unknown';
  operator: string;
  role: string;
  permissions: string[];
  mayApprove: boolean;
  expires: number | null;
}

export const ROLES: Role[];
export function roleRank(role: unknown): number;
export function can(role: unknown, need: string): boolean;
export function reasonOf(body: any): string;
export function sessionOutcome(response: { status?: number; body?: any } | null | undefined): SessionOutcome;
export function identityView(body: any): IdentityView;
export function authFailure(status: number | null | undefined, body: any): { key: string; vars: Record<string, string | number> };
export function sessionRemaining(expires: number | null | undefined, now: number): number | null;
export function shouldRenew(identity: { kind?: string; expires?: number | null } | null | undefined, now: number, lifetime: number): boolean;
