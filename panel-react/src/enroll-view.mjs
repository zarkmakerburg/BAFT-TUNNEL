/**
 * What the Add Server page may claim about the enrollment offer list.
 *
 * The Agent is the only source: `GET /v1/fleet/enroll` answers `200 {offers}` when it can list,
 * `404` when this Agent has no enrollment interface, and anything else is a failure. A failure is
 * never "the fleet has no offers" — that would report a broken read as an empty fleet, and the
 * operator would go and re-pair a node that was already waiting. So a failure keeps the last list
 * that was really read; the page shows it only alongside the failure, never as a current answer.
 */

import { validExpiry } from './enroll-offers.mjs';

/** @typedef {{ id: string, node_id: string, state: string, fingerprint?: string | null, expires?: number, unlisted?: boolean }} Offer */
/** @typedef {{ status: 'loading' | 'ok' | 'unavailable' | 'error', offers: Offer[] | null, why: string }} OffersList */

const whyOf = (response) => {
  const error = response?.body?.error;
  return typeof error === 'string' && error.length > 0 ? error : `HTTP ${response.status}`;
};

function isOfferList(offers) {
  if (!Array.isArray(offers)) return false;
  const seen = new Set();
  for (const row of offers) {
    if (!row || ![row.id, row.node_id, row.state].every((v) => typeof v === 'string' && v.trim()) ||
        seen.has(row.id) || (row.fingerprint != null && typeof row.fingerprint !== 'string') ||
        (row.expires !== undefined && !validExpiry(row.expires))) return false;
    seen.add(row.id);
  }
  return true;
}

/**
 * @param {{ status: number, body?: any } | null} response the Agent's answer, or `null` when the
 *   request never produced one (Agent unreachable, timeout, aborted fetch).
 * @param {OffersList | null} previous the state the page was already showing.
 * @returns {OffersList}
 */
export function offersFrom(response, previous = null) {
  // Only a list that was read once can be kept; nothing was ever shown, nothing is carried over.
  const previousOffers = Array.isArray(previous?.offers) ? previous.offers : null;
  /** @param {string} why */
  const failed = (why) => ({ status: /** @type {const} */ ('error'), offers: previousOffers, why });

  if (!response) return failed('');
  if (response.status === 404) {
    return { status: 'unavailable', offers: null, why: '' };
  }
  if (response.status === 200) {
    const offers = response.body?.offers;
    if (isOfferList(offers) && response.body.error == null) return { status: 'ok', offers, why: '' };
    // A 200 that is not an offer list is a contract failure, not an empty fleet.
    return failed(whyOf(response));
  }
  return failed(whyOf(response));
}

/**
 * Wait for a read or a timeout before scheduling another poll. Cancelling for a write,
 * retry or unmount invalidates any pending reply, even after the next read finishes.
 */
export function pollOffers(read, accept, timeoutMs = 15_000) {
  let stopped = false;
  let timer;
  async function poll() {
    const deadline = new Promise((resolve) => { timer = setTimeout(() => resolve(null), timeoutMs); });
    const response = await Promise.race([read(), deadline]).catch(() => null);
    clearTimeout(timer);
    if (stopped) return;
    accept(response);
    if (!stopped) timer = setTimeout(poll, 5000);
  }
  void poll();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}
