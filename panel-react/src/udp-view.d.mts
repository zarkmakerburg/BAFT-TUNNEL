/** Types for `udp-view.mjs`. */

export interface UdpFailure {
  stage: string;
  at_unix: number | null;
}

export function udpFailure(u: unknown): UdpFailure | null;

export function udpFailureText(
  u: unknown,
  stageLabel: (stage: string) => string,
  when: (atUnix: number) => string,
): string | null;
