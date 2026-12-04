// The Agent's enrollment list carries every offer's `expires` (unix seconds) but maps an offer
// whose time has passed to `closed` — the same label the operator sees after pressing "deny" —
// and `Enroller::sweep` then drops it from the list entirely. These helpers keep the panel honest
// without inventing anything: a listed offer whose own `expires` is in the past is *expired*, and
// an offer that was read before and is no longer listed is kept as "no longer listed".

const LISTED = new Set(['waiting-for-node', 'needs-confirmation', 'enrolled', 'closed']);

/**
 * The operator-facing state of one listed offer.
 * `expires` comes from the Agent; a past value is the only thing that turns a state into `expired`.
 * @param {{ state?: string, expires?: number, id?: string } | null | undefined} offer
 * @param {number} now unix seconds
 * @returns {string}
 */
export function offerState(offer, now) {
  const state = offer && typeof offer.state === 'string' ? offer.state : '';
  if (state === 'enrolled') return 'enrolled';
  const expires = offer && typeof offer.expires === 'number' ? offer.expires : null;
  if (expires !== null && typeof now === 'number' && now > expires) return 'expired';
  return LISTED.has(state) ? state : 'closed';
}

/**
 * An offer's `expires` as the instant the run note can quote: `2026-12-04 12:34 UTC`.
 * The Agent reports unix seconds; anything that is not a positive finite number is not a time and
 * renders as an empty string, so the card never prints `Invalid Date` or a made-up value.
 * @param {unknown} expires
 * @returns {string}
 */
export function expiryUtc(expires) {
  if (typeof expires !== 'number' || !Number.isFinite(expires) || expires <= 0) return '';
  const iso = new Date(expires * 1000).toISOString();
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`;
}

/**
 * A listed page as the operator should see it: same rows, state corrected by each row's `expires`.
 * @template {{ state?: string, expires?: number }} T
 * @param {T[] | null | undefined} offers
 * @param {number} now unix seconds
 * @returns {T[]}
 */
export function withExpiry(offers, now) {
  if (!Array.isArray(offers)) return [];
  return offers.map((o) => ({ ...o, state: offerState(o, now) }));
}

/**
 * The current list plus the offers that were read before and are no longer listed by the Agent.
 * A gone offer keeps its last known fields and is marked `unlisted`; its state is not re-derived
 * (the Agent may have swept an enrolled or an expired offer alike).
 * @template {{ id?: string }} T
 * @param {T[] | null | undefined} current
 * @param {T[] | null | undefined} previous
 * @returns {(T & { unlisted?: boolean })[]}
 */
export function offersWithHistory(current, previous) {
  const list = Array.isArray(current) ? current : [];
  const seen = new Set(list.map((o) => (o && o.id) || ''));
  const gone = (Array.isArray(previous) ? previous : [])
    .filter((o) => o && o.id && !seen.has(o.id))
    .map((o) => ({ ...o, unlisted: true }));
  return [...list, ...gone];
}
