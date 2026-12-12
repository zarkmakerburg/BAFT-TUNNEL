/** Types for `enroll-action.mjs`. */

export interface AgentAnswer {
  status?: number;
  body?: unknown;
}

export interface ActionOutcome {
  ok: boolean;
  reason: string;
}

export function actionOutcome(response: AgentAnswer | null | undefined, action: 'confirm' | 'deny'): ActionOutcome;
