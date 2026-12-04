/** Types for `enroll-offers.mjs`. */

export type OfferState = 'waiting-for-node' | 'needs-confirmation' | 'enrolled' | 'closed' | 'expired';

export function offerState(
  offer: { state?: string; expires?: number } | null | undefined,
  now: number,
): string;

export function expiryUtc(expires: unknown): string;

export function withExpiry<T>(offers: T[] | null | undefined, now: number): T[];

export function offersWithHistory<T extends { id?: string }>(
  current: readonly T[] | null | undefined,
  previous: readonly T[] | null | undefined,
): (T & { unlisted?: boolean })[];
