package io.baft.operator.core

import java.util.UUID
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray

/**
 * One row of `GET /v1/host/tunnels`: a systemd instance on the host. `current` marks the instance
 * the connected Agent controls, which is the only one its lifecycle, edit and remove routes act on.
 */
@Serializable
data class HostTunnel(
    val instance: String,
    val current: Boolean = false,
    val configured: Boolean = false,
    @SerialName("agent_listen") val agentListen: String? = null,
    val active: Boolean = false,
    val sub: String? = null,
    val enabled: Boolean = false,
    // Forward-compatible fields for the tunnel lifecycle slice. The Agent does not publish them
    // yet for /v1/host/tunnels; they stay null (unknown) until it does.
    val engine: String? = null,
    @SerialName("service_port") val servicePort: Int? = null,
    @SerialName("tunnel_port") val tunnelPort: Int? = null,
    val direction: String? = null,
    val peer: String? = null,
    val traffic: JsonObject? = null,
    val health: String? = null,
) {
    /** A tunnel row without an instance name is not a tunnel: it is never shown. */
    val isValid: Boolean get() = instance.isNotBlank()
}

@Serializable
data class HostTunnelList(
    val tunnels: List<HostTunnel> = emptyList(),
    val total: Int = 0,
    val truncated: Boolean = false,
)

/**
 * A receipt or a refusal from the tunnel routes. Which member is set says what happened:
 * `result` for a finished action, `error` for a refused request, `detail` for a field problem.
 */
@Serializable
data class TunnelReceipt(
    val result: String? = null,
    val replayed: Boolean = false,
    val reason: String? = null,
    val error: String? = null,
    val detail: String? = null,
)

/** The three actions `POST /v1/tunnel/lifecycle` accepts. */
enum class LifecycleAction(val wire: String) {
    START("start"),
    STOP("stop"),
    RESTART("restart"),
}

object TunnelJson {
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    /** Null when the body is not the published list, so the caller never shows an empty fake list. */
    fun parseList(text: String): HostTunnelList? = try {
        val root = json.parseToJsonElement(text) as? JsonObject
        if (root == null || !root.containsKey("tunnels")) {
            null
        } else {
            val parsed = json.decodeFromJsonElement(HostTunnelList.serializer(), root)
            parsed.copy(tunnels = parsed.tunnels.filter { it.isValid })
        }
    } catch (_: Exception) {
        null
    }

    /** Null when the body carries neither a result nor an error. */
    fun parseReceipt(text: String): TunnelReceipt? = try {
        val root = json.parseToJsonElement(text) as? JsonObject
        val parsed = root?.let { json.decodeFromJsonElement(TunnelReceipt.serializer(), it) }
        if (parsed == null || (parsed.result == null && parsed.error == null)) null else parsed
    } catch (_: Exception) {
        null
    }
}

object TunnelRequests {
    /**
     * A fresh key for one action. The Agent accepts 8-64 characters of `A-Z a-z 0-9 - _`, and a
     * repeated key with the same body is answered as a replay instead of running twice.
     */
    fun newIdempotencyKey(): String = UUID.randomUUID().toString().replace("-", "")

    fun lifecycle(action: LifecycleAction, key: String): String = buildJsonObject {
        put("action", action.wire)
        put("confirm", true)
        put("idempotency_key", key)
    }.toString()

    /** Only the peer address and its backups change; the Agent keeps ports, keys and identities. */
    fun edit(key: String, peerHost: String, backupPeerHosts: List<String>): String = buildJsonObject {
        put("confirm", true)
        put("idempotency_key", key)
        put("peer_host", peerHost)
        putJsonArray("backup_peer_hosts") {
            backupPeerHosts.forEach { add(JsonPrimitive(it)) }
        }
    }.toString()

    /** Remove needs the instance name typed again by the operator. */
    fun remove(key: String, confirmName: String): String = buildJsonObject {
        put("confirm", true)
        put("idempotency_key", key)
        put("confirm_name", confirmName)
    }.toString()
}

/**
 * The text the Install screen shows. The app never runs any of it: the server administrator runs
 * the command, and the release is verified by cosign inside `scripts/quick-install.sh` (ADR-0034).
 */
object InstallGuide {
    const val INSTALLER_URL =
        "https://raw.githubusercontent.com/zarkmakerburg/BAFT-TUNNEL/main/scripts/quick-install.sh"

    /** Root-only file that holds the Agent token; it is printed by the installer too. */
    const val AGENT_TOKEN_PATH = "/var/lib/baft-tunnel-agent/token"

    private val INSTANCE_NAME = Regex("^[A-Za-z0-9][A-Za-z0-9_-]{0,62}$")

    fun validInstanceName(name: String): Boolean = INSTANCE_NAME.matches(name)

    /** The signed release install line for one instance name. The name is checked first. */
    fun installCommand(name: String): String {
        require(validInstanceName(name)) { "invalid instance name" }
        return "curl -fsSL $INSTALLER_URL | sudo bash -s -- --register $name " +
            "--agent-listen 127.0.0.1:18080"
    }

    fun tokenCommand(): String = "sudo cat $AGENT_TOKEN_PATH"
}
