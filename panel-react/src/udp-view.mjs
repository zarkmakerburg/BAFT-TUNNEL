/**
 * The datagram plane's most recent failed session, read from the Agent's own
 * `/v1/status.udp.last_failure` (`{stage, at_unix}`) — the same shape and the same `Stage`
 * vocabulary the tunnel's `last_failure` uses. Nothing is derived or guessed: a plane that
 * published no failure has none, and a plane that is not available cannot claim one.
 */
export function udpFailure(u) {
  const f = u && u.available ? u.last_failure : null;
  if (!f || typeof f.stage !== 'string' || !f.stage) return null;
  return { stage: f.stage, at_unix: typeof f.at_unix === 'number' ? f.at_unix : null };
}

/**
 * Label for a recorded failure: the stage through the panel's existing `tier.*` names plus when it
 * happened. Returns null when the plane recorded nothing, so a caller never prints an empty label.
 */
export function udpFailureText(u, stageLabel, when) {
  const f = udpFailure(u);
  if (!f) return null;
  const stage = stageLabel(f.stage);
  return f.at_unix == null ? stage : `${stage} · ${when(f.at_unix)}`;
}

/**
 * The datagram plane's counters, as the Agent publishes them. Returns null when the plane is not
 * available, so a caller never renders a measured-looking zero for a plane nobody observed.
 * `not_applicable` names the counters this plane's mode cannot move at all (a `0` there means
 * "not possible here", not "did not happen"); it is preserved verbatim, never guessed.
 */
export function udpCounters(u) {
  if (!u || !u.available) return null;
  const c = u.counters;
  if (!c || typeof c !== 'object') return null;
  return {
    received: typeof c.received === 'number' ? c.received : null,
    forwarded: typeof c.forwarded === 'number' ? c.forwarded : null,
    replied: typeof c.replied === 'number' ? c.replied : null,
    dropped_rate: typeof c.dropped_rate === 'number' ? c.dropped_rate : null,
    dropped_malformed: typeof c.dropped_malformed === 'number' ? c.dropped_malformed : null,
    dropped_oversize: typeof c.dropped_oversize === 'number' ? c.dropped_oversize : null,
    dropped_no_session: typeof c.dropped_no_session === 'number' ? c.dropped_no_session : null,
    refused_flows: typeof c.refused_flows === 'number' ? c.refused_flows : null,
    not_applicable: Array.isArray(u.not_applicable) ? u.not_applicable : (u.not_applicable === null ? null : null),
  };
}

/**
 * Whether a given counter name is one this plane's mode cannot move at all. Reads from the Agent's
 * own `not_applicable` list; never infers from `mode`.
 */
export function udpCounterNotApplicable(u, name) {
  if (!u || !Array.isArray(u.not_applicable)) return false;
  return u.not_applicable.includes(name);
}

/**
 * The datagram plane's honest limits and mode, as the Agent publishes them. Returns null when the
 * plane is not available, so a caller never shows a limit that was not observed.
 */
export function udpLimits(u) {
  if (!u || !u.available) return null;
  return {
    mode: typeof u.mode === 'string' ? u.mode : null,
    max_datagram_bytes: typeof u.max_datagram_bytes === 'number' ? u.max_datagram_bytes : null,
    max_payload_bytes: typeof u.max_payload_bytes === 'number' ? u.max_payload_bytes : null,
    sessions_active: typeof u.sessions_active === 'number' ? u.sessions_active : null,
    sessions_total: typeof u.sessions_total === 'number' ? u.sessions_total : null,
    last_activity_unix: typeof u.last_activity_unix === 'number' ? u.last_activity_unix : null,
  };
}

/**
 * Whether the datagram plane is honestly a Preview transport: it is opt-in, Direct only, and makes
 * no stability claim. This is a constant property of the product, not something the Agent reports.
 */
export function udpIsPreview() {
  return true;
}
