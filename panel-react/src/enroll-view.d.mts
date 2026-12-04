export interface Offer {
  id: string;
  node_id: string;
  state: string;
  fingerprint?: string | null;
  expires?: number;
}

/** `loading` is the page's own first state; `offersFrom` only ever answers `ok`, `unavailable` or `error`. */
export interface OffersList {
  status: 'loading' | 'ok' | 'unavailable' | 'error';
  offers: Offer[] | null;
  why: string;
}

export function offersFrom(
  response: { status: number; body?: any } | null,
  previous?: OffersList | null,
): OffersList;
