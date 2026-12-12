package io.baft.operator.core

import io.baft.operator.core.HostWire.digestPattern
import io.baft.operator.core.HostWire.identifierPattern
import io.baft.operator.core.HostWire.integer
import io.baft.operator.core.HostWire.strictString
import io.baft.operator.core.HostWire.text
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject

internal enum class InventoryPlatform(val wireName: String) {
    LINUX_AMD64("linux-amd64"),
    LINUX_ARM64("linux-arm64"),
    OTHER("other"),
    UNKNOWN("unknown"),
}

internal enum class BuiltinState(val wireName: String) {
    BUNDLED("bundled"),
    UNKNOWN("unknown"),
}

internal enum class BaftState(val wireName: String) {
    INSTALLED_VERIFIED("installed_verified"),
    ABSENT("absent"),
    INCOMPATIBLE("incompatible"),
    UNSUPPORTED_PLATFORM("unsupported_platform"),
    VERIFICATION_FAILED("verification_failed"),
    UNKNOWN("unknown"),
}

internal data class BaftInstallation(
    val state: BaftState,
    val version: String?,
    val artifactSha256: String?,
)

internal data class HostEngineInventory(
    val hostId: String,
    val observedUnix: Long,
    val platform: InventoryPlatform,
    val tcpTls: BuiltinState,
    val noiseTcp: BuiltinState,
    val baft: BaftInstallation,
)

/** Proposed read-only observations. A missing or invalid report is never evidence of absence. */
internal object HostEngineInventoryDecoder {
    private const val MAX_BODY_BYTES = 4096
    val versionLabel = Regex("[0-9][A-Za-z0-9.+_-]{0,63}")
    private val baftReader = HostV2ObjectReader(
        "HostV2BaftInstallation", listOf("state", "version", "artifact_sha256"),
    )
    val enginesReader = HostV2ObjectReader(
        "HostV2Engines", listOf("tcp-tls", "noise-tcp", "baft"), mapOf("baft" to baftReader),
    )
    private val reader = HostV2ObjectReader(
        "HostV2EngineInventory",
        listOf("contract_version", "host_id", "observed_unix", "platform", "engines"),
        mapOf("engines" to enginesReader),
    )

    fun decode(status: Int, body: String, expectedHostId: String): HostEngineInventory? {
        if (status != 200 ||
            body.length > MAX_BODY_BYTES || body.toByteArray(Charsets.UTF_8).size > MAX_BODY_BYTES
        ) return null

        return try {
            decodeWire(Json.decodeFromString(reader, body), expectedHostId)
        } catch (_: SerializationException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    // Both envelope readers validate the same flat engine fields without a JSON round trip.
    fun decodeWire(report: JsonObject, expectedHostId: String): HostEngineInventory? {
        if (!identifierPattern.matches(expectedHostId) || report.integer("contract_version") != 2L ||
            report.text("host_id") != expectedHostId
        ) return null
        val platform = InventoryPlatform.entries.firstOrNull {
            it.wireName == report.text("platform")
        } ?: return null
        val engines = report["engines"] as? JsonObject ?: return null
        val external = engines["baft"] as? JsonObject ?: return null
        return HostEngineInventory(
            expectedHostId, report.integer("observed_unix"), platform,
            builtin(engines.text("tcp-tls")) ?: return null,
            builtin(engines.text("noise-tcp")) ?: return null,
            installation(external, platform) ?: return null,
        )
    }

    private fun builtin(name: String) = BuiltinState.entries.firstOrNull { it.wireName == name }

    private fun installation(value: JsonObject, platform: InventoryPlatform): BaftInstallation? {
        val state = BaftState.entries.firstOrNull { it.wireName == value.text("state") } ?: return null
        val supported = platform == InventoryPlatform.LINUX_AMD64
        if (state == BaftState.INSTALLED_VERIFIED) {
            val version = value["version"].strictString()
            val pin = value["artifact_sha256"].strictString()
            if (!supported || !versionLabel.matches(version) || !digestPattern.matches(pin)) return null
            return BaftInstallation(state, version, pin)
        }
        if (value["version"] != JsonNull || value["artifact_sha256"] != JsonNull) return null
        val consistent = when (state) {
            BaftState.UNKNOWN -> true
            BaftState.UNSUPPORTED_PLATFORM -> !supported && platform != InventoryPlatform.UNKNOWN
            else -> supported
        }
        return if (consistent) BaftInstallation(state, null, null) else null
    }
}
