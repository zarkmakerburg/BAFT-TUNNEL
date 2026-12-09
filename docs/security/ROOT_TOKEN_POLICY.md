# Root Agent Token Policy

## Current policy

- The agent's own token is the root credential. A caller that presents it is always the owner.
- The token is read once at agent start from a regular file (default `/var/lib/baft-tunnel-agent/token`).
- The file must be mode `0600` and owned by the agent user; `read_token` rejects group/other access.
- The token is never stored in the operator store, never hashed into a session, and never written to audit or receipts.
- An operator session is a separate credential with the `btops_` prefix, so the two can never be confused.
- Renew and logout apply to sessions only. The agent token is not a session and returns `400 the agent token is not a session` for both.
- Sessions are revoked by session id or by disabling/revoking the operator account. The agent token is not subject to any of these.

## Revocation risk

- The agent token cannot be revoked through the session API. If it leaks, every session-based control stays available to the holder until the token is rotated.
- Rotation is not hot: the token is loaded at process start, so changing the file alone does not affect a running agent.
- Mitigations in place: file mode `0600`, loopback-only listener, no public endpoint, audit of refused requests, and role checks that still apply to session callers.

## Safe rotation

1. Generate a new token of at least 32 characters (the agent requires 32+) on the server.
2. Write it to the token file with mode `0600`, owned by the agent user. Do not print it in chat or logs.
3. Restart the agent unit (`systemctl restart baft-tunnel@<instance>`) so it reads the new token.
4. Update every client profile that stores the old token.
5. Revoke all operator sessions if a leak is suspected (`/v1/operators/revoke`), because sessions may have been created under the leaked token.
6. Keep the old token out of backups and version control.

## Not in scope for this mission

- No change to the token value, the token file path, or the agent's startup behavior.
- No production change. This document only records the existing policy.
