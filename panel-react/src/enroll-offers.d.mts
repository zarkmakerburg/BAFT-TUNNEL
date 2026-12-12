/** Types for `enroll-offers.mjs`. */

import type { Offer, OffersList } from './enroll-view.mjs';

export type OfferState = 'waiting-for-node' | 'needs-confirmation' | 'signing' | 'issued-unconfirmed'
  | 'awaiting-first-report' | 'enrolled' | 'closed' | 'expired' | 'unlisted';

export function validExpiry(value: unknown): value is number;
export function canActOnOffer(list: OffersList, offer: Offer | null | undefined, action: 'confirm' | 'deny', now: number): boolean;

export function offerState(
  offer: { state?: string; expires?: number; unlisted?: boolean } | null | undefined,
  now: number,
): OfferState;

export function expiryUtc(expires: unknown): string;

export function withExpiry<T>(offers: T[] | null | undefined, now: number): T[];

export function offersWithHistory<T extends { id?: string }>(
  current: readonly T[] | null | undefined,
  previous: readonly T[] | null | undefined,
): (T & { unlisted?: boolean })[];
