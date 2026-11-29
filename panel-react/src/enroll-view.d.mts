export interface Offer {
  id: string;
  node_id: string;
  state: string;
  fingerprint?: string | null;
  expires?: number;
}

export interface OffersList {
  status: 'loading' | 'ok' | 'unavailable' | 'error';
  offers: Offer[] | null;
  stale: boolean;
  why: string;
}

export function offersFrom(
  response: { status: number; body?: any } | null,
  previous?: OffersList | null,
): OffersList;
