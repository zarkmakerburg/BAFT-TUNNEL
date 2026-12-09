# Android install guidance and tunnel management — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: `executing-plans` (the owner chose autonomous
> execution in the mission). Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** show the signed install command on the phone, then read and control the BAFT tunnel
through the SSH-forwarded Agent API.

**Architecture:** a pure-Kotlin model layer builds and parses the Agent's JSON; `AgentApiClient`
adds the tunnel routes next to the existing `status` call; `OperatorViewModel` holds the states and
runs them off the main thread; two Compose screens render them in the existing glass theme.

**Tech Stack:** Kotlin 2.1.0, Compose BOM 2024.12.01, kotlinx.serialization 1.7.3, JUnit 4.13.2,
`java.net.HttpURLConnection`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-09-android-install-and-tunnel-management-design.md`

## Global Constraints

- Every Agent call goes to `127.0.0.1:<forwarded port>` only. No other host, no public port.
- Install commands are shown, never run. No `sudo` call from the app. No root password.
- `idempotency_key`: 8-64 chars of `A-Za-z0-9-_`. Bodies always carry `"confirm": true` after an
  in-app confirmation.
- The Agent token stays in the sealed profile store, is shown masked, and never enters a log line.
- Persian and English for every new string; RTL follows the existing provider.
- Do not change Rust, workflows, or the release pipeline.
- Verified base: `android/glass-ui-first-connect-confirm` at `7fd0a95`.

## Review Focus

- A tunnel row that looks running while the receipt says refused → every action shows the receipt
  `result` and the list re-reads after it.
- The 401 path (wrong token) must say "token refused", not "Agent not installed".
- An Agent timeout must read "not confirmed", because the change may have happened.
- Remove must not fire on one tap; the instance name is typed again.
- A blank or over-long instance name must not reach the copyable install command.

---

### Task 1: Model and request layer

**Files:** Create `android/operator-app/app/src/main/java/io/baft/operator/core/TunnelManagement.kt`,
`android/operator-app/app/src/test/java/io/baft/operator/core/TunnelManagementTest.kt`

**Produces:**
- `data class HostTunnel(instance: String, current: Boolean, configured: Boolean, agentListen: String?, active: Boolean, sub: String?, enabled: Boolean)`
- `data class HostTunnelList(tunnels: List<HostTunnel>, total: Int, truncated: Boolean)`
- `data class TunnelReceipt(result: String?, replayed: Boolean, reason: String?, error: String?, detail: String?)`
- `enum class LifecycleAction(val wire: String) { START("start"), STOP("stop"), RESTART("restart") }`
- `object TunnelJson { fun parseList(text: String): HostTunnelList?; fun parseReceipt(text: String): TunnelReceipt? }`
- `object TunnelRequests { fun lifecycle(action, key): String; fun edit(key, peerHost, backups): String; fun remove(key, confirmName): String; fun newIdempotencyKey(): String }`
- `object InstallGuide { fun installCommand(name: String): String; fun tokenCommand(): String; fun validInstanceName(name: String): Boolean }`

**Tests** (real shapes from `src/agent.rs` tests): list with two rows and `truncated`; receipt
`applied` with `replayed`; refusal with `reason`; rollback with `result: rolled_back`; body of
`lifecycle` parsed back to `action=start, confirm=true, idempotency_key=<key>`; `edit` carries
`peer_host` and `backup_peer_hosts`; `remove` carries `confirm_name`; key is 32 chars of the allowed
set; install command holds the name and `--agent-listen 127.0.0.1:18080`; `validInstanceName`
rejects empty, `-x`, `a b`, 64 chars, and accepts `t1`.

- [ ] Write the tests, run them, see them fail (classes missing)
- [ ] Write the model and helpers, run the tests, see them pass
- [ ] Commit

### Task 2: Agent client routes

**Files:** Modify `android/operator-app/app/src/main/java/io/baft/operator/agent/AgentApiClient.kt`;
create `android/operator-app/app/src/test/java/io/baft/operator/agent/AgentApiClientTest.kt`

**Consumes:** Task 1 types. **Produces:**
- `suspend fun health(forwardedPort: Int): Boolean`
- `suspend fun tunnels(forwardedPort: Int, token: String): HostTunnelList`
- `suspend fun lifecycle(forwardedPort: Int, token: String, body: String): TunnelReceipt`
- `suspend fun editTunnel(forwardedPort: Int, token: String, body: String): TunnelReceipt`
- `suspend fun removeTunnel(forwardedPort: Int, token: String, body: String): TunnelReceipt`
- `class AgentApiException(message: String, val httpCode: Int? = null, cause: Throwable? = null)`

Reads use the 6 s timeout; actions use 30 s, because the Agent may wait for systemd.
`401` → message "the Agent refused the token"; other non-2xx → the Agent's `error` (and `detail`).
A `200` body that is not the documented document is an error, never a default value.

**Tests:** a local `com.sun.net.httpserver.HttpServer` answers 200/401/409/422; assert the parsed
list, the receipt, the exception messages and that the `Authorization` header is sent. A `PUT`/`GET`
mismatch and a 200 with garbage body are covered.

- [ ] Write the tests, see them fail
- [ ] Implement the client, see them pass
- [ ] Commit

### Task 3: ViewModel states and actions

**Files:** Modify `android/operator-app/app/src/main/java/io/baft/operator/ui/OperatorViewModel.kt`

**Produces:**
- `data class TunnelsState(loading: Boolean, tunnels: List<HostTunnel>, readAt: String?, error: String?, busyAction: String?, actionResult: String?, actionError: String?)`
- `var tunnels: TunnelsState`; `fun refreshTunnels()`; `fun tunnelAction(action: LifecycleAction)`; `fun editTunnel(peerHost: String, backups: List<String>)`; `fun removeTunnel(confirmName: String)`
- `enum class AgentCheck { IDLE, RUNNING, REACHABLE, SETUP_MODE, TOKEN_REFUSED, UNREACHABLE }`
- `var agentCheck: AgentCheck`; `fun verifyAgent()`
- `fun saveAgentToken(token: String)`

Rules: actions are refused while another action or the list load is running; each success logs one
redacted line and calls `refreshTunnels()`; `verifyAgent` runs `health` then `status`.

- [ ] Write the state code
- [ ] Build (`:app:compileDebugKotlin`)
- [ ] Commit

### Task 4: Strings

**Files:** Modify `android/operator-app/app/src/main/java/io/baft/operator/ui/i18n/Strings.kt`

Add to the data class and both languages: install title/body/steps, instance name field, token
field and hint, verify button and its five results, tunnels title/body, columns (instance, state,
enabled, agent listen), buttons start/stop/restart/edit/remove/refresh, confirmation texts, and the
error texts for no-instance, refused, rolled back, token refused, not confirmed.

- [ ] Add the fields in English and Persian
- [ ] Build, to prove every field is filled
- [ ] Commit

### Task 5: Install screen

**Files:** Modify `.../ui/Screens.kt` (`InstallScreen`), `.../ui/OperatorApp.kt` (pass `vm`)

Name field with validation; the command in a monospace box with Copy; the token command with Copy;
a masked token field with Save; a Verify button that shows the `agentCheck` result; a note that the
command is run by the server administrator. Copy uses `LocalClipboardManager`.

- [ ] Rewrite the screen, wire `vm`, `onOpenInstall` from Home when `agent.error != null`
- [ ] Build
- [ ] Commit

### Task 6: Tunnels screen

**Files:** Modify `.../ui/Screens.kt` (`TunnelsScreen` plus `TunnelEditDialog`,
`TunnelRemoveDialog`), `.../ui/OperatorApp.kt`

List from `vm.tunnels` with loading, empty, error and stale states; the current row marked; start,
stop and restart with a confirm dialog; edit with peer address and up to three backups; remove with
the type-the-name field. Receipt text and `actionError` shown as is.

- [ ] Rewrite the screen and dialogs
- [ ] Build
- [ ] Commit

### Task 7: Docs

**Files:** Modify `android/README.md`; amend `docs/ADR-0059-android-multiserver-operator-app.md` on
branch `docs/adr-0059-android-multiserver-operator-app` (single ADR copy lives there).

Record: the install guidance decision (no privileged install from the app), the token paste rule,
the one-instance limit, and the create-tunnel deferral.

- [ ] Update the README screens, security list and evidence
- [ ] Amend ADR-0059 and push that branch on its own
- [ ] Commit

### Task 8: Checks and CI

- [ ] `:app:testDebugUnitTest`, `:app:assembleDebug`, `:app:lintDebug`, `:app:assembleDebugAndroidTest`
- [ ] Push the branch, watch the `android` run to success, note the artifact id
- [ ] Report: SHA, runs, artifact, device status, what stays unproven
