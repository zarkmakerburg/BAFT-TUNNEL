package io.baft.operator.core

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/**
 * One tier of `POST /v1/diagnostics` (and the stored copy `GET /v1/diagnostics` returns).
 * `next` is the Agent's own recommended action; it is shown as the Agent wrote it.
 */
@Serializable
data class DiagTier(
    val id: String = "",
    val result: String? = null,
    val source: String? = null,
    val evidence: String? = null,
    val code: String? = null,
    val next: String? = null,
    @kotlinx.serialization.SerialName("next_code") val nextCode: String? = null,
) {
    /** `pass`, `fail`, `unknown` or `not_applicable`; anything else reads as unknown. */
    val resultOrUnknown: String get() = result?.takeIf { it in RESULTS } ?: "unknown"

    companion object {
        val RESULTS = setOf("pass", "fail", "unknown", "not_applicable")
    }
}

@Serializable
data class DiagnosticsReport(
    @kotlinx.serialization.SerialName("diagnostics_version") val diagnosticsVersion: Int? = null,
    @kotlinx.serialization.SerialName("at_unix") val atUnix: Long? = null,
    val engine: String? = null,
    val unit: JsonObject? = null,
    val tiers: List<DiagTier> = emptyList(),
    @kotlinx.serialization.SerialName("highest_passed_tier") val highestPassedTier: String? = null,
    val verified: Boolean? = null,
    @kotlinx.serialization.SerialName("verified_unix") val verifiedUnix: Long? = null,
    @kotlinx.serialization.SerialName("next_action") val nextAction: JsonObject? = null,
) {
    val nextActionText: String?
        get() = (nextAction?.get("text") as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() }

    val isVerified: Boolean get() = verified == true

    fun tier(id: String): DiagTier? = tiers.firstOrNull { it.id == id }
}

object DiagnosticsJson {
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    /** Null when there is no tiers array, so a screen never shows fake diagnostic success. */
    fun parse(text: String): DiagnosticsReport? = try {
        val root = json.parseToJsonElement(text) as? JsonObject
        if (root == null || !root.containsKey("tiers")) {
            null
        } else {
            json.decodeFromJsonElement(DiagnosticsReport.serializer(), root)
        }
    } catch (_: Exception) {
        null
    }
}

/** ISO 3166-1 alpha-2 helpers: a flag emoji for a known code, nothing for an unknown one. */
object CountryCodes {
    private val KNOWN = setOf(
        "IR", "FR", "DE", "NL", "US", "GB", "AE", "TR", "SE", "FI", "CH", "AT",
        "PL", "ES", "IT", "CA", "JP", "SG", "HK", "RU", "CN", "IN", "BR", "AU",
    )

    fun normalize(code: String?): String? {
        val c = code?.trim()?.uppercase() ?: return null
        return if (c.length == 2 && c.all { it in 'A'..'Z' }) c else null
    }

    /** The flag for a code the app knows; unknown codes show no flag rather than a wrong one. */
    fun flag(code: String?): String {
        val c = normalize(code) ?: return ""
        if (c !in KNOWN) return ""
        val first = Character.codePointAt(c, 0) - 'A'.code + 0x1F1E6
        val second = Character.codePointAt(c, 1) - 'A'.code + 0x1F1E6
        return String(Character.toChars(first)) + String(Character.toChars(second))
    }

    /** Every code the picker offers, so a manual correction needs no network. */
    val CHOICES: List<String> = KNOWN.sorted()
}

/**
 * What the dashboard may say about one server. Online means a recent authenticated answer from
 * the Agent (`/v1/status` with the token, or a fleet report marked live); an SSH connection alone
 * is never online. Each state below is a fact the device actually observed.
 */
enum class NodeState {
    /** No profile selected / nothing observed yet. */
    UNKNOWN,

    /** SSH is being opened; the Agent has not answered. */
    CONNECTING,

    /** SSH is open but the Agent has not answered yet. */
    SSH_CONNECTED,

    /** The Agent answered with authentication: online. */
    ONLINE,

    /** The Agent answered before setup (`tunnel: null`): reachable, no tunnel yet. */
    SETUP_PENDING,

    /** The Agent refused the token: reachable, authentication failed. */
    AUTH_FAILED,

    /** SSH failed or the Agent did not answer: unreachable. */
    UNREACHABLE,

    /** The install flow is running on this server. */
    INSTALLING,
}

object NodeStatus {
    /**
     * Derives the state from evidence the app already holds. Priority: an install in flight, then
     * the Agent check, then the SSH phase. A selected but never-connected server is UNKNOWN and
     * never "online".
     */
    fun derive(
        connected: Boolean,
        connecting: Boolean,
        failed: Boolean,
        tokenRefused: Boolean,
        reachable: Boolean,
        setupMode: Boolean,
        unreachable: Boolean,
        installBusy: Boolean,
        statusSeen: Boolean,
        setupPending: Boolean,
    ): NodeState = when {
        installBusy -> NodeState.INSTALLING
        tokenRefused -> NodeState.AUTH_FAILED
        reachable -> NodeState.ONLINE
        setupMode -> NodeState.SETUP_PENDING
        statusSeen && setupPending -> NodeState.SETUP_PENDING
        statusSeen -> NodeState.ONLINE
        connecting -> NodeState.CONNECTING
        unreachable || (failed && !connected) -> NodeState.UNREACHABLE
        connected -> NodeState.SSH_CONNECTED
        else -> NodeState.UNKNOWN
    }
}
