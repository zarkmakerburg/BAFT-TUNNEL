/**
 * What the Add Server page may claim about the enrollment offer list.
 *
 * The Agent is the only source: `GET /v1/fleet/enroll` answers `200 {offers}` when it can list,
 * `404` when this Agent has no enrollment interface, and anything else is a failure. A failure is
 * never "the fleet has no offers" — that would report a broken read as an empty fleet, and the
 * operator would go and re-pair a node that was already waiting. The last list that was actually
 * read is kept, but marked stale so it cannot pass for a current answer.
 */

/** @typedef {{ id: string, node_id: string, state: string, fingerprint?: string | null, expires?: number }} Offer */
/** @typedef {{ status: 'loading' | 'ok' | 'unavailable' | 'error', offers: Offer[] | null, stale: boolean, why: string }} OffersList */

const whyOf = (response) => {
  const error = response?.body?.error;
  return typeof error === 'string' && error.length > 0 ? error : `HTTP ${response.status}`;
};

/**
 * @param {{ status: number, body?: any } | null} response the Agent's answer, or `null` when the
 *   request never produced one (Agent unreachable, timeout, aborted fetch).
 * @param {OffersList | null} previous the state the page was already showing.
 * @returns {OffersList}
 */
export function offersFrom(response, previous = null) {
  const previousOffers = Array.isArray(previous?.offers) ? previous.offers : null;
  /** @param {string} why */
  const failed = (why) => ({
    status: /** @type {const} */ ('error'),
    offers: previousOffers,
    // Only a list that was read once can be stale; nothing was ever shown, nothing is left behind.
    stale: previousOffers !== null,
    why,
  });

  if (!response) return failed('');
  if (response.status === 404) {
    return { status: 'unavailable', offers: null, stale: false, why: '' };
  }
  if (response.status === 200) {
    const offers = response.body?.offers;
    if (Array.isArray(offers)) return { status: 'ok', offers, stale: false, why: '' };
    // A 200 that is not an offer list is a contract failure, not an empty fleet.
    return failed(whyOf(response));
  }
  return failed(whyOf(response));
}
