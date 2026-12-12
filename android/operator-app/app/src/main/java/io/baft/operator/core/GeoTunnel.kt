package io.baft.operator.core

import java.util.UUID
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

/** One side of `GET /v1/geo`: country code or a reason it is unknown. Never an address. */
@Serializable
data class GeoSide(
    val country: String? = null,
    val source: String? = null,
    val reason: String? = null,
) {
    val code: String? get() = CountryCodes.normalize(country)
}

/** `GET /v1/geo`: the local node and the peer, each from the offline database on that node. */
@Serializable
data class GeoReport(
    val local: GeoSide? = null,
    val peer: GeoSide? = null,
    val attribution: String? = null,
)

object GeoJson {
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    /** Null when neither side is present, so the UI shows "unknown" and never a guessed country. */
    fun parse(text: String): GeoReport? = try {
        val root = json.parseToJsonElement(text) as? JsonObject
        if (root == null || (!root.containsKey("local") && !root.containsKey("peer"))) {
            null
        } else {
            json.decodeFromJsonElement(GeoReport.serializer(), root)
        }
    } catch (_: Exception) {
        null
    }
}

/**
 * The `GET /v1/pair/status` document: `idle`, `working`, `approval`, `waiting`, `done`, `failed`.
 * `code` is the one-time pairing code (waiting); `nonce` + `verify` belong to an approval.
 */
@Serializable
data class PairStatus(
    val state: String = "",
    val code: String? = null,
    val port: Int? = null,
    @kotlinx.serialization.SerialName("expires_in") val expiresIn: Long? = null,
    val nonce: String? = null,
    val verify: String? = null,
    val reason: String? = null,
) {
    val isWaiting: Boolean get() = state == "waiting" && !code.isNullOrBlank()
    val isApproval: Boolean get() = state == "approval" && !nonce.isNullOrBlank()
    val isDone: Boolean get() = state == "done"
    val isFailed: Boolean get() = state == "failed"
    val isWorking: Boolean get() = state == "working" || state == "approval"
}

object PairJson {
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    /** Null when the body has no state, so a poll never reads an error body as progress. */
    fun parse(text: String): PairStatus? = try {
        val root = json.parseToJsonElement(text) as? JsonObject
        val state = (root?.get("state") as? JsonPrimitive)?.contentOrNull
        if (state.isNullOrBlank()) {
            null
        } else {
            json.decodeFromJsonElement(PairStatus.serializer(), root)
        }
    } catch (_: Exception) {
        null
    }
}

/** Bodies for the pairing routes. The same shapes the web panel sends (ADR-0050). */
object PairRequests {
    fun offer(name: String, servicePort: Int, tunnelPort: Int, host: String?, reverse: Boolean): String =
        buildJsonObject {
            put("name", name)
            put("service_port", servicePort)
            put("tunnel_port", tunnelPort)
            if (!host.isNullOrBlank()) put("host", host.trim())
            if (reverse) put("direction", "reverse")
            put("confirm", true)
        }.toString()

    fun accept(code: String): String = buildJsonObject {
        put("code", code.trim())
        put("confirm", true)
    }.toString()

    fun approve(approve: Boolean, nonce: String): String = buildJsonObject {
        put("approve", approve)
        put("nonce", nonce)
    }.toString()
}

/**
 * One step of the guided tunnel ("Create tunnel") flow. The wizard holds these in memory, so an
 * engine install (or a trip to another tab) never loses the earlier choices.
 */
enum class WizardStep { NODES, TYPE, ENGINE, PORTS, REVIEW, RUNNING, DONE, FAILED }

data class TunnelDraft(
    val sourceId: String = "",
    val destinationId: String = "",
    /** "direct" or "reverse". The pairing offer defaults to direct when unset. */
    val direction: String = "direct",
    /** Preview reverse is offered only when the discovered catalog supports it. */
    val reversePreview: Boolean = false,
    val engineId: String = EngineGuide.PAIRING_ENGINE,
    /** User-facing port: where users reach the service on the entry side. */
    val servicePort: String = "8080",
    /** Inter-server transport port. The pairing default is 8443. */
    val tunnelPort: String = "8443",
    /** Optional host override for the offer; empty lets the Agent decide. */
    val host: String = "",
    val step: WizardStep = WizardStep.NODES,
    val busyMessage: String? = null,
    val error: String? = null,
) {
    val readyToReview: Boolean
        get() = sourceId.isNotBlank() && destinationId.isNotBlank() && sourceId != destinationId &&
            validPort(servicePort) && validPort(tunnelPort) &&
            servicePort.trim().toIntOrNull() != tunnelPort.trim().toIntOrNull()

    companion object {
        /** Ports the pairing flow accepts: both ends are unprivileged (>= 1024). */
        fun validPort(text: String): Boolean {
            val p = text.trim().toIntOrNull() ?: return false
            return p in 1024..65535
        }

        /** First free-looking unprivileged port near a base; the Agent reports real conflicts. */
        fun suggestion(base: Int, taken: Set<Int>): Int {
            var p = base.coerceIn(1024, 65535)
            while (p <= 65535 && p in taken) p++
            return if (p > 65535) base.coerceIn(1024, 65535) else p
        }
    }
}

/** A fresh idempotency key for one tunnel action; the Agent replays a repeated key. */
object TunnelWizardKeys {
    fun newKey(): String = UUID.randomUUID().toString().replace("-", "")
}
