export interface Offer {
  id: string;
  node_id: string;
  state: string;
  fingerprint?: string | null;
  expires?: number;
  unlisted?: boolean;
}

/** `loading` is the page's own first state; `offersFrom` only ever answers `ok`, `unavailable` or `error`. */
export interface OffersList {
  status: 'loading' | 'ok' | 'unavailable' | 'error';
  offers: Offer[] | null;
  why: string;
}

type OffersResponse = { status: number; body?: any };

export function offersFrom(
  response: OffersResponse | null,
  previous?: OffersList | null,
): OffersList;

export function pollOffers(
  read: () => Promise<OffersResponse>,
  accept: (response: OffersResponse | null) => void,
  timeoutMs?: number,
): () => void;
