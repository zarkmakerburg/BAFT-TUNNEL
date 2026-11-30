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
