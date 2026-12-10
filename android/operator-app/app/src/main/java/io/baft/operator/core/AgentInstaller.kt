package io.baft.operator.core

/**
 * What one read-only probe of a server found. Every field is what the server answered, so the screen
 * can tell "not installed" from "installed but stopped" instead of guessing.
 */
data class AgentProbe(
    val uid: Int?,
    val activeState: String?,
    val tokenPresent: Boolean,
    val version: String?,
    /** `loaded` when systemd knows the unit, `not-found` when it does not, null when unknown. */
    val loadState: String? = null,
) {
    val isRoot: Boolean get() = uid == 0

    /**
     * `systemctl is-active` answers `inactive` for a unit that does not exist, so the load state is
     * what separates "installed but stopped" from "not installed".
     */
    val presence: AgentPresence
        get() = when {
            loadState == "loaded" -> if (activeState == "active") {
                AgentPresence.RUNNING
            } else {
                AgentPresence.INSTALLED_STOPPED
            }
            loadState == "not-found" -> AgentPresence.NOT_INSTALLED
            // A masked or broken unit exists; a second install is not the answer to it.
            loadState != null -> AgentPresence.INSTALLED_STOPPED
            activeState == "active" -> AgentPresence.RUNNING
            activeState in STOPPED_STATES -> AgentPresence.INSTALLED_STOPPED
            else -> AgentPresence.NOT_INSTALLED
        }

    private companion object {
        val STOPPED_STATES = setOf("inactive", "failed", "activating", "deactivating")
    }
}

enum class AgentPresence { NOT_INSTALLED, INSTALLED_STOPPED, RUNNING }

/**
 * The commands the app runs over the already-approved SSH session, and the parser for their answer.
 *
 * The only value that reaches a command is an instance name that [InstallGuide.validInstanceName]
 * accepted (letters, digits, `_` and `-`), so no text from a field is joined to a shell line.
 */
object AgentInstaller {

    const val AGENT_LISTEN = "127.0.0.1:18080"
    const val TOKEN_PATH = InstallGuide.AGENT_TOKEN_PATH

    fun unit(instance: String): String {
        require(InstallGuide.validInstanceName(instance)) { "invalid instance name" }
        return "baft-tunnel-agent@$instance.service"
    }

    /**
     * Read-only. Prints the account id, the unit state, whether the token file has content, and the
     * binary version. `|| true` keeps a missing unit from hiding the other lines.
     */
    fun probeCommand(instance: String): String {
        require(InstallGuide.validInstanceName(instance)) { "invalid instance name" }
        return "id -u; " +
            "systemctl is-active '${unit(instance)}' 2>/dev/null || true; " +
            "systemctl show -p LoadState --value '${unit(instance)}' 2>/dev/null || true; " +
            "test -s '$TOKEN_PATH' && echo baft-token=present || echo baft-token=absent; " +
            "command -v baft-tunnel >/dev/null 2>&1 && baft-tunnel --version 2>/dev/null | head -n 1 || true"
    }

    /**
     * The same signed installer the manual section shows, run over the approved session. The
     * installer verifies the release with cosign before it writes anything (ADR-0034).
     */
    fun installCommand(instance: String): String {
        require(InstallGuide.validInstanceName(instance)) { "invalid instance name" }
        return "curl -fsSL ${InstallGuide.INSTALLER_URL} | bash -s -- " +
            "--register $instance --agent-listen $AGENT_LISTEN"
    }

    /** Reads the root-only token file. The answer is sealed on the device and never logged. */
    fun readTokenCommand(): String = "cat $TOKEN_PATH"

    /** A token is a single line without spaces. Anything else is a broken answer, not a token. */
    fun cleanToken(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        if (trimmed.any { it.isWhitespace() }) return null
        if (trimmed.length < 16 || trimmed.length > 512) return null
        return trimmed
    }

    fun parseProbe(output: String): AgentProbe {
        val lines = output.lines().map { it.trim() }.filter { it.isNotEmpty() }
        val uid = lines.firstOrNull()?.toIntOrNull()
        val state = lines.firstOrNull { it in UNIT_STATES }
        val load = lines.firstOrNull { it in LOAD_STATES }
        val token = lines.any { it == "baft-token=present" }
        val version = lines.firstOrNull { VERSION.matches(it) }
        return AgentProbe(
            uid = uid,
            activeState = state,
            tokenPresent = token,
            version = version,
            loadState = load,
        )
    }

    /** The last lines of an installer run, for the progress area; secrets are removed first. */
    fun tail(output: String, lines: Int = 6): List<String> =
        output.lines()
            .map { Redaction.line(it.trim()) }
            .filter { it.isNotEmpty() }
            .takeLast(lines)

    private val LOAD_STATES = setOf("loaded", "not-found", "masked", "error", "bad-setting")

    private val UNIT_STATES = setOf(
        "active", "inactive", "failed", "activating", "deactivating", "unknown", "reloading",
    )

    private val VERSION = Regex("""^[A-Za-z0-9._-]+ \d+\.\d+\.\d+([-+][A-Za-z0-9._-]+)?$""")
}
