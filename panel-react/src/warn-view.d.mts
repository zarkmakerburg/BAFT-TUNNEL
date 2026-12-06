import type { CrlPanelSeverity } from './crl-contract.generated.mjs';

export interface AgentWarning {
  sev: CrlPanelSeverity;
  res: string;
  text: string;
  next: string;
  href?: string;
}

export declare function warnLabel(visual: CrlPanelSeverity): string;

export declare function agentWarnings(
  status: { warnings?: Array<Record<string, unknown>> } | null | undefined,
  t: (key: string) => string
): AgentWarning[] | null;
