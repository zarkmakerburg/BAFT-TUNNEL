package io.baft.operator.core

import io.baft.operator.core.HostWire.digestPattern
import io.baft.operator.core.HostWire.identifierPattern
import io.baft.operator.core.HostWire.integer
import io.baft.operator.core.HostWire.strictString
import io.baft.operator.core.HostWire.text
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject

/** Captured locally after authentication. A response cannot establish or change this binding. */
internal data class HostInventoryContext(val profileId: String, val hostId: String, val generation: Long)

internal data class HostMetadata(val revision: String, val displayName: String, val countryOverride: String?)

internal enum class HostInstanceState(val wireName: String) {
    SETUP("setup"), UNKNOWN("unknown"), CONFIGURED("configured"),
}

internal enum class HostInstanceEngine(val wireName: String) {
    TCP_TLS("tcp-tls"), NOISE_TCP("noise-tcp"), BAFT("baft"),
}

internal enum class HostInstanceDirection(val wireName: String) {
    DIRECT("direct"), REVERSE("reverse"),
}

internal enum class HostInstanceRole(val wireName: String) {
    ENTRY("entry"), SERVICE("service"),
}

internal enum class HostConfigDrift(val wireName: String) {
    UNKNOWN("unknown"), MATCH("match"), CHANGED("changed"),
}

internal data class HostInstanceConfig(
    val revision: String,
    val configSha256: String,
    val observedSha256: String?,
    val tunnelId: String,
    val peerHostId: String?,
    val peerInstance: String?,
    val engine: HostInstanceEngine,
    val direction: HostInstanceDirection,
    val role: HostInstanceRole,
    val userPort: Int,
    val transportPort: Int,
    val servicePort: Int,
) {
    val drift: HostConfigDrift
        get() = when (observedSha256) {
            null -> HostConfigDrift.UNKNOWN
            configSha256 -> HostConfigDrift.MATCH
            else -> HostConfigDrift.CHANGED
        }
}

internal data class HostInstance(
    val instance: String,
    val agentListen: String?,
    val state: HostInstanceState,
    val config: HostInstanceConfig?,
    val lastVerifiedUnix: Long?,
)

internal data class HostInventory(
    val engineInventory: HostEngineInventory,
    val agentVersion: String,
    val metadata: HostMetadata,
    val capabilities: List<String>,
    val total: Int,
    val instances: List<HostInstance>,
) {
    val truncated: Boolean get() = total > instances.size
}

/** Proposed host-v2 snapshot. Neither advertised routes nor loopback addresses grant access. */
internal object HostInventoryDecoder {
    // A compact page of 32 configured instances with long IDs can exceed 32 KiB.
    private const val MAX_BODY_BYTES = 64 * 1024
    private const val MAX_INSTANCES = 32
    private val instanceName = Regex("[A-Za-z0-9][A-Za-z0-9_-]{0,62}")
    private val country = Regex("[A-Z]{2}")
    private val routeIds = setOf(
        "host_inventory", "engine_install", "tunnel_prepare", "tunnel_pair", "tunnel_commit",
        "tunnel_manage", "diagnostics_read", "diagnostics_run", "operation_detail", "operation_list",
        "workflow_list", "workflow_detail", "workflow_prepare", "workflow_manage", "metadata_update",
        "import_prepare", "import_commit",
    )
    private val metadataReader = HostV2ObjectReader(
        "HostV2Metadata", listOf("revision", "display_name", "country_override"),
    )
    private val configReader = HostV2ObjectReader(
        "HostV2InstanceConfig",
        listOf(
            "revision", "config_sha256", "observed_sha256", "tunnel_id", "peer_host_id", "peer_instance",
            "engine", "direction", "role", "user_port", "transport_port", "service_port",
        ),
    )
    private val instanceReader = HostV2ObjectReader(
        "HostV2Instance",
        listOf("instance", "agent_listen", "state", "config", "last_verified_unix"),
        nested = mapOf("config" to configReader),
        nullableNested = setOf("config"),
    )
    private val reader = HostV2ObjectReader(
        "HostV2Inventory",
        listOf(
            "contract_version", "host_id", "observed_unix", "platform", "engines",
            "agent_version", "metadata", "capabilities", "total", "instances",
        ),
        nested = mapOf("engines" to HostEngineInventoryDecoder.enginesReader, "metadata" to metadataReader),
        objectLists = mapOf("instances" to instanceReader),
    )

    fun decode(
        status: Int,
        body: String,
        request: HostInventoryContext,
        current: HostInventoryContext,
    ): HostInventory? {
        if (status != 200 || request != current || request.profileId.isEmpty() || request.generation < 0 ||
            body.length > MAX_BODY_BYTES || body.toByteArray(Charsets.UTF_8).size > MAX_BODY_BYTES
        ) return null
        return try {
            val report = Json.decodeFromString(reader, body)
            val engines = HostEngineInventoryDecoder.decodeWire(report, request.hostId) ?: return null
            val agentVersion = report.text("agent_version")
            require(HostEngineInventoryDecoder.versionLabel.matches(agentVersion))
            val capabilities = report.getValue("capabilities").jsonArray.map { it.strictString() }
            require("host_inventory" in capabilities && capabilities.all { it in routeIds })
            require(capabilities.distinct().size == capabilities.size)

            val total = report.integer("total")
            require(total <= Int.MAX_VALUE)
            val rows = report.getValue("instances").jsonArray
            require(rows.size == minOf(total.toInt(), MAX_INSTANCES))
            val names = mutableSetOf<String>()
            val endpoints = mutableSetOf<String>()
            val instances = rows.map {
                val instance = readInstance(it.jsonObject, engines)
                require(names.add(instance.instance))
                instance.agentListen?.let { endpoint -> require(endpoints.add(endpoint)) }
                instance
            }
            HostInventory(
                engines, agentVersion, readMetadata(report.getValue("metadata").jsonObject),
                capabilities, total.toInt(), instances,
            )
        } catch (_: IllegalArgumentException) {
            // Includes SerializationException. Invalid or stale input is never an empty inventory.
            null
        }
    }

    private fun JsonObject.nullableText(key: String) = if (this[key] == JsonNull) null else text(key)

    private fun readMetadata(value: JsonObject): HostMetadata {
        val revision = value.text("revision")
        val name = value.text("display_name")
        val countryOverride = value.nullableText("country_override")
        require(identifierPattern.matches(revision) && (countryOverride == null || country.matches(countryOverride)))
        require(name.toByteArray(Charsets.UTF_8).size <= 128)
        // Joiners can be meaningful in a Persian name, but cannot form a name on their own.
        require(name.any {
            !it.isWhitespace() && it !in '\u200b'..'\u200f' &&
                it != '\u00ad' && it != '\u061c' && it != '\u2060' && it != '\ufeff'
        })
        require(Charsets.UTF_8.newEncoder().canEncode(name))
        require(name.none {
            it.isISOControl() || it in '\u2028'..'\u202e' || it in '\u2066'..'\u2069'
        })
        return HostMetadata(revision, name, countryOverride)
    }

    private fun readInstance(row: JsonObject, host: HostEngineInventory): HostInstance {
        val name = row.text("instance")
        val endpoint = row.nullableText("agent_listen")
        require(instanceName.matches(name) && (endpoint == null || validLoopback(endpoint)))
        val state = requireNotNull(HostInstanceState.entries.firstOrNull { it.wireName == row.text("state") })
        val config = row.getValue("config").takeUnless { it == JsonNull }?.let {
            readConfig(it.jsonObject, host.hostId)
        }
        val verified = if (row["last_verified_unix"] == JsonNull) null else row.integer("last_verified_unix")
        require((state == HostInstanceState.CONFIGURED) == (config != null))
        require(verified == null || (config != null && verified <= host.observedUnix))
        return HostInstance(name, endpoint, state, config, verified)
    }

    // Compare canonical decimal text directly. Never resolve a supplied host name or connect here.
    private fun validLoopback(endpoint: String): Boolean {
        fun decimal(text: String, range: IntRange): Boolean {
            val number = text.toIntOrNull() ?: return false
            return number in range && number.toString() == text
        }
        if (!decimal(endpoint.substringAfterLast(':'), 1..65535)) return false
        val address = endpoint.substringBeforeLast(':')
        if (address == "[::1]") return true
        val octets = address.split('.')
        return octets.size == 4 && octets[0] == "127" && octets.all { decimal(it, 0..255) }
    }

    private fun readConfig(value: JsonObject, hostId: String): HostInstanceConfig {
        val revision = value.text("revision")
        val tunnel = value.text("tunnel_id")
        val canonical = value.text("config_sha256")
        val observed = value.nullableText("observed_sha256")
        require(identifierPattern.matches(revision) && identifierPattern.matches(tunnel))
        require(digestPattern.matches(canonical) && (observed == null || digestPattern.matches(observed)))
        val peer = value.nullableText("peer_host_id")
        val instance = value.nullableText("peer_instance")
        require((peer == null) == (instance == null))
        require(peer == null || (peer != hostId && identifierPattern.matches(peer)))
        require(instance == null || instanceName.matches(instance))

        val engine = requireNotNull(HostInstanceEngine.entries.firstOrNull { it.wireName == value.text("engine") })
        val direction = requireNotNull(HostInstanceDirection.entries.firstOrNull {
            it.wireName == value.text("direction")
        })
        val role = requireNotNull(HostInstanceRole.entries.firstOrNull { it.wireName == value.text("role") })
        require(direction != HostInstanceDirection.REVERSE || engine == HostInstanceEngine.TCP_TLS)
        fun port(key: String, min: Long): Int {
            val port = value.integer(key)
            require(port in min..65535L)
            return port.toInt()
        }
        return HostInstanceConfig(
            revision, canonical, observed, tunnel, peer, instance, engine, direction, role,
            port("user_port", 1024), port("transport_port", 1024), port("service_port", 1),
        )
    }
}
