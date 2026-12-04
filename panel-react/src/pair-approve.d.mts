/** Types for `pair-approve.mjs`. */

export interface PairApproveResponse {
  status?: number;
  body?: any;
}

export interface PairApproveOutcome {
  ok: boolean;
  reason: string;
}

export function approveOutcome(response: PairApproveResponse | null | undefined): PairApproveOutcome;
