/** Types for `udp-view.mjs`. */

export interface UdpFailure {
  stage: string;
  at_unix: number | null;
}

export interface UdpCounters {
  received: number | null;
  forwarded: number | null;
  replied: number | null;
  dropped_rate: number | null;
  dropped_malformed: number | null;
  dropped_oversize: number | null;
  dropped_no_session: number | null;
  refused_flows: number | null;
  not_applicable: string[] | null;
}

export interface UdpLimits {
  mode: string | null;
  max_datagram_bytes: number | null;
  max_payload_bytes: number | null;
  sessions_active: number | null;
  sessions_total: number | null;
  last_activity_unix: number | null;
}

export function udpFailure(u: unknown): UdpFailure | null;

export function udpFailureText(
  u: unknown,
  stageLabel: (stage: string) => string,
  when: (atUnix: number) => string,
): string | null;

export function udpCounters(u: unknown): UdpCounters | null;

export function udpCounterNotApplicable(u: unknown, name: string): boolean;

export function udpLimits(u: unknown): UdpLimits | null;

export function udpIsPreview(): boolean;
