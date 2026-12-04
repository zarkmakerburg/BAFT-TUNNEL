/** Types for `lifecycle-view.mjs`. */

export interface LifecycleResponse {
  status?: number;
  body?: any;
}

export interface LifecycleOutcome {
  ok: boolean;
  receipt: any | null;
  reason: string;
}

export function lifecycleOutcome(response: LifecycleResponse | null | undefined): LifecycleOutcome;
export function lifecycleSucceeded(response: LifecycleResponse | null | undefined): boolean;
