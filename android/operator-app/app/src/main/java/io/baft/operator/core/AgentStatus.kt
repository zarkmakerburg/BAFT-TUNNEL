package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/**
 * The members of `GET /v1/status` this build reads. Unknown members are ignored, and a missing
 * member stays `null` so the UI shows "unknown" instead of a made-up value.
 */
@Serializable
data class AgentStatusReport(
    val agent: String? = null,
    val version: String? = null,
    val engine: String? = null,
    @SerialName("listener_accepting") val listenerAccepting: Boolean? = null,
    val tunnel: JsonObject? = null,
    val warnings: List<String> = emptyList(),
) {
    /** `carrying_traffic`, `session_authorized`, `running_no_session`, `unknown` or null. */
    val tunnelState: String?
        get() = (tunnel?.get("state") as? JsonPrimitive)?.contentOrNull

    /** True when the Agent answered before setup, which is where `tunnel` is null. */
    val setupPending: Boolean
        get() = tunnel == null
}

object AgentStatusParser {
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    fun parse(text: String): AgentStatusReport = json.decodeFromString(text)

    /** Null for a body that is not the published document; the caller must not invent a state. */
    fun parseOrNull(text: String): AgentStatusReport? =
        try {
            parse(text)
        } catch (_: Exception) {
            null
        }
}
