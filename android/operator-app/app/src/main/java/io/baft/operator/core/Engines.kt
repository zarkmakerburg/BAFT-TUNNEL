package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/**
 * The engine catalog of `GET /v1/engines` (the Rust capability contract, CONTRACT_VERSION 1).
 *
 * The catalog is discovered, never assumed: an engine the Agent did not list cannot be picked, and
 * a field the Agent did not send stays unknown instead of being invented. The one engine the
 * automatic pairing flow can create today is `tcp-tls` (ADR-0050); the others are shown with their
 * real maturity and, for BAFT, only when the Agent's own engine-store check passes.
 */
@Serializable
data class EngineInfo(
    val id: String = "",
    val status: String? = null,
    val directions: List<String> = emptyList(),
    val security: String? = null,
    val transport: JsonObject? = null,
    val identity: JsonObject? = null,
    val platform: JsonObject? = null,
    val evidence: JsonObject? = null,
    @SerialName("guided_setup") val guidedSetup: GuidedSetup? = null,
    val reverse: ReverseInfo? = null,
    val limits: JsonObject? = null,
) {
    /** `stable`, `preview`, `experimental` or null (unknown). Never "ready": the Agent owns that word. */
    val maturity: String? get() = status?.takeIf { it.isNotBlank() }

    val carrier: String? get() = str(transport, "carrier")
    val encapsulation: String? get() = str(transport, "encapsulation")
    val identityKind: String? get() = str(identity, "kind")
    val requiresCa: String? get() = str(identity, "requires_ca")
    /** IPv6 is a network fact, not a transport field; the contract does not publish it per engine. */
    val ipv6: String? get() = null
    val osList: String? get() = strList(platform, "os")
    val platformArch: String? get() = str(platform, "arch")
    val minAgent: String? get() = str(platform, "min_agent")

    /** True when the Agent offers guided setup for this engine on this host. */
    val guidedAvailable: Boolean get() = guidedSetup?.available == true

    /** The Agent's own reason when guided setup is not available (for example the BAFT store). */
    val guidedReason: String? get() = guidedSetup?.reason?.takeIf { it.isNotBlank() }

    val supportsDirect: Boolean get() = "direct" in directions
    val supportsReverse: Boolean get() = "reverse" in directions

    /** Reverse state as the contract states it: `preview` for tcp-tls, `unavailable` otherwise. */
    val reverseState: String? get() = reverse?.state?.takeIf { it.isNotBlank() }
    val reverseReason: String? get() = reverse?.reason?.takeIf { it.isNotBlank() }

    val engineStoreRequires: String? get() = guidedSetup?.requiresText()

    private fun str(obj: JsonObject?, key: String): String? =
        (obj?.get(key) as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() }

    private fun strList(obj: JsonObject?, key: String): String? {
        val arr = obj?.get(key) as? kotlinx.serialization.json.JsonArray ?: return null
        val parts = arr.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }.filter { it.isNotBlank() }
        return parts.joinToString(", ").ifBlank { null }
    }
}

@Serializable
data class GuidedSetup(
    val available: Boolean = false,
    val reason: String? = null,
    /** The contract sends a list (`["engine-store", ...]`); a string is read as one requirement. */
    val requires: List<String> = emptyList(),
) {
    fun requiresText(): String? = requires.filter { it.isNotBlank() }.joinToString(", ").ifBlank { null }
}

@Serializable
data class ReverseInfo(
    val state: String? = null,
    val reason: String? = null,
)

@Serializable
data class EnginesCatalog(
    @SerialName("contract_version") val contractVersion: Int? = null,
    @SerialName("agent_version") val agentVersion: String? = null,
    val platform: JsonObject? = null,
    val engines: List<EngineInfo> = emptyList(),
)

object EnginesJson {
    private val json = Json { ignoreUnknownKeys = true }

    /** Null when there is no engines array, so a screen shows "unknown" and never a fake catalog. */
    fun parse(text: String): EnginesCatalog? = try {
        val root = json.parseToJsonElement(text) as? JsonObject
        if (root == null || root["contract_version"] != JsonPrimitive(1) || !root.containsKey("engines")) {
            null
        } else {
            json.decodeFromJsonElement(EnginesCatalog.serializer(), root)
                .takeIf { catalog -> catalog.engines.none { it.id.isBlank() } }
        }
    } catch (_: Exception) {
        null
    }
}

/**
 * Plain descriptions for the three engines the catalog can list. These explain the engine to a
 * first-time user; the facts about maturity, directions and requirements always come from the
 * Agent document above, so this text can never upgrade an engine the Agent calls Preview.
 */
object EngineGuide {
    data class Guide(
        val titleKey: String,
        val what: String,
        val useCase: String,
        val roles: String,
    )

    private val GUIDES = mapOf(
        "tcp-tls" to Guide(
            titleKey = "tcp-tls",
            what = "TLS 1.3 with mutual certificates. The proven tunnel: two servers authenticate each other with certificates from a shared CA, then carry traffic in both directions.",
            useCase = "The default choice. Works direct and reverse (reverse is Preview). Automatic pairing and tunnel creation use this engine.",
            roles = "One side listens, the other dials out. Both roles work.",
        ),
        "noise-tcp" to Guide(
            titleKey = "noise-tcp",
            what = "Noise protocol (IK) with pinned static keys and no certificate authority. Experimental.",
            useCase = "Direct only. Reverse is not proven, so the app never offers it for a reverse tunnel.",
            roles = "One side listens, the other dials out. Direct only.",
        ),
        "baft" to Guide(
            titleKey = "baft",
            what = "The separate BAFT engine host: a pinned, verified external process supervised by this Agent. Preview, direct only.",
            useCase = "Direct only, and only when the signed engine is present in the Agent's engine store. Traffic counters and end-to-end status stay unknown for it.",
            roles = "One side listens, the other dials out. Direct only.",
        ),
    )

    fun guide(id: String): Guide? = GUIDES[id]

    /** The engine automatic pairing creates. Discovered from the catalog, never hardcoded as available. */
    const val PAIRING_ENGINE = "tcp-tls"

    fun supportsPairing(engine: EngineInfo?): Boolean =
        engine != null && engine.id == PAIRING_ENGINE && engine.guidedAvailable && engine.supportsDirect
}
