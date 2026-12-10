package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

/**
 * The management routes of the Agent API (ADR-0061), in the shapes they publish. Parsers return
 * null when the body is not the published document, so a screen shows "unknown" and never an empty
 * fake list. Nothing here decides a permission: the Agent decides, and these helpers only read its
 * answer.
 */

enum class Role(val wire: String, val rank: Int) {
    VIEWER("viewer", 0),
    OPERATOR("operator", 1),
    ADMINISTRATOR("administrator", 2),
    OWNER("owner", 3),
    ;

    fun can(need: Role): Boolean = rank >= need.rank

    companion object {
        fun parse(value: String?): Role? = entries.firstOrNull { it.wire == value }
    }
}

/** One `POST /v1/auth/login` or `/renew` answer. */
@Serializable
data class SessionGrant(
    val kind: String? = null,
    val session: String? = null,
    val operator: String? = null,
    val role: String? = null,
    @SerialName("expires_unix") val expiresUnix: Long? = null,
    val error: String? = null,
    val reason: String? = null,
    @SerialName("retry_after_s") val retryAfterS: Long? = null,
) {
    val roleOrNull: Role? get() = Role.parse(role)
}

/** `GET /v1/auth/whoami`. */
@Serializable
data class Identity(
    val kind: String? = null,
    val operator: String? = null,
    val role: String? = null,
    val permissions: List<String> = emptyList(),
    @SerialName("may_approve_privileged") val mayApprove: Boolean = false,
    @SerialName("expires_unix") val expiresUnix: Long? = null,
) {
    val roleOrNull: Role? get() = Role.parse(role)
    val isSession: Boolean get() = kind == "operator_session"
    val isToken: Boolean get() = kind == "agent_token"
}

/** One record of the operation ledger. */
@Serializable
data class OperationRecord(
    val id: String = "",
    val kind: String = "",
    val target: String? = null,
    @SerialName("idempotency_key") val idempotencyKey: String? = null,
    val state: String = "",
    @SerialName("started_unix") val startedUnix: Long? = null,
    @SerialName("updated_unix") val updatedUnix: Long? = null,
    @SerialName("duration_s") val durationS: Long? = null,
    val detail: String? = null,
    val result: JsonElement? = null,
) {
    val isFinal: Boolean get() = state in FINAL_STATES

    /** The Agent's own summary: its `detail`, else a string field of the recorded result. */
    val summary: String?
        get() {
            detail?.trim()?.takeIf { it.isNotEmpty() }?.let { return it }
            val object3 = result as? JsonObject ?: return null
            for (key in listOf("error", "reason", "result", "detail")) {
                val value = (object3[key] as? JsonPrimitive)?.contentOrNull?.trim()
                if (!value.isNullOrEmpty()) return value
            }
            return null
        }

    companion object {
        val FINAL_STATES = setOf("succeeded", "failed", "cancelled")
        val STATES = listOf("queued", "running", "succeeded", "failed", "cancelled", "interrupted")
        val KINDS = listOf("tunnel.lifecycle", "tunnel.edit", "tunnel.remove", "setup.apply")

        /** `interrupted` is never success: the Agent stopped before the work finished. */
        fun isSuccess(state: String): Boolean = state == "succeeded"
    }
}

/** `GET /v1/operations`. */
@Serializable
data class OperationPage(
    val operations: List<OperationRecord> = emptyList(),
    val total: Int = 0,
    val returned: Int = 0,
    val limit: Int = 0,
    val offset: Int = 0,
    @SerialName("next_offset") val nextOffset: Int? = null,
)

@Serializable
data class FleetInstance(
    val name: String = "",
    val tunnel: String? = null,
    val integrity: String? = null,
    val health: String? = null,
)

@Serializable
data class FleetNode(
    @SerialName("node_id") val nodeId: String = "",
    val freshness: String? = null,
    @SerialName("age_s") val ageS: Long? = null,
    val version: String? = null,
    val update: String? = null,
    val instances: List<FleetInstance> = emptyList(),
    // Forward-compatible fields for the Node onboarding/pairing slice (ADR-0051).
    // The Agent does not publish them yet; they stay null (unknown) until it does.
    @SerialName("display_name") val displayName: String? = null,
    val country: String? = null,
    val ip: String? = null,
    @SerialName("installed_engines") val installedEngines: List<String> = emptyList(),
    @SerialName("tunnel_count") val tunnelCount: Int? = null,
) {
    /** Only a live node's measured fields are trusted; a stale node shows nothing measured. */
    val live: Boolean get() = freshness == "live"

    /** A node without an id is not a node: it is never shown as a registered Node. */
    val isValid: Boolean get() = nodeId.isNotBlank()
}

@Serializable
data class FleetHub(
    val configured: Boolean = false,
    val listener: Boolean = false,
    @SerialName("restart_required") val restartRequired: Boolean = false,
    val listen: String? = null,
)

@Serializable
data class EnrollOffer(
    val id: String = "",
    @SerialName("node_id") val nodeId: String? = null,
    val state: String? = null,
    @SerialName("expires") val expires: Long? = null,
)

/** `GET /v1/fleet/nodes` plus the enrollment list of `GET /v1/fleet/enroll`. */
@Serializable
data class FleetList(
    val nodes: List<FleetNode> = emptyList(),
    @SerialName("latest_tag") val latestTag: String? = null,
    val hub: FleetHub? = null,
    val offers: List<EnrollOffer> = emptyList(),
)

/** One `GET /v1/operators` row. It never carries a password, a hash or a session secret. */
@Serializable
data class OperatorAccount(
    val operator: String = "",
    val role: String = "",
    val disabled: Boolean = false,
    @SerialName("active_sessions") val activeSessions: Int = 0,
    val locked: Boolean = false,
    @SerialName("created_unix") val createdUnix: Long? = null,
) {
    val roleOrNull: Role? get() = Role.parse(role)
}

@Serializable
data class OperatorList(
    val operators: List<OperatorAccount> = emptyList(),
    val count: Int = 0,
)

/** A refusal or a change answer. `error` holds the Agent's own phrase. */
@Serializable
data class ManagementAnswer(
    val error: String? = null,
    val detail: String? = null,
    @SerialName("revoked_sessions") val revokedSessions: Int? = null,
    val created: Boolean = false,
)

object ManagementJson {
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    private fun root(text: String): JsonObject? = try {
        json.parseToJsonElement(text) as? JsonObject
    } catch (_: Exception) {
        null
    }

    fun parseSession(text: String): SessionGrant? = root(text)?.let(::decodeSession)

    private fun decodeSession(node: JsonObject): SessionGrant? = try {
        json.decodeFromJsonElement(SessionGrant.serializer(), node)
    } catch (_: Exception) {
        null
    }

    /** Null when the body has no `reason` field, so a 401 reason is read without inventing one. */
    fun parseReason(text: String): String? {
        val node = root(text) ?: return null
        return node["reason"]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
    }

    /** Null when the body has no `kind`: an error body is not an identity. */
    fun parseIdentity(text: String): Identity? {
        val node = root(text) ?: return null
        if (node["kind"]?.jsonPrimitive?.contentOrNull.isNullOrBlank()) return null
        return try {
            json.decodeFromJsonElement(Identity.serializer(), node)
        } catch (_: Exception) {
            null
        }
    }

    /** Null when the body has no `operations` array, so an error body is not an empty ledger. */
    fun parseOperations(text: String): OperationPage? {
        val node = root(text) ?: return null
        if (!node.containsKey("operations")) return null
        return try {
            json.decodeFromJsonElement(OperationPage.serializer(), node)
        } catch (_: Exception) {
            null
        }
    }

    /** Null when the body has no `nodes` array. */
    fun parseFleet(text: String, offers: String? = null): FleetList? {
        val node = root(text) ?: return null
        if (!node.containsKey("nodes")) return null
        val list = try {
            json.decodeFromJsonElement(FleetList.serializer(), node)
        } catch (_: Exception) {
            return null
        }
        // A node without an id is not a registered Node; an error body must not become one.
        val cleanNodes = list.nodes.filter { it.isValid }
        val offerNode = offers?.let(::root) ?: return list.copy(nodes = cleanNodes)
        val raw = offerNode["offers"] as? JsonArray ?: return list.copy(nodes = cleanNodes)
        val parsed = raw.mapNotNull { element ->
            try {
                json.decodeFromJsonElement(EnrollOffer.serializer(), element)
            } catch (_: Exception) {
                null
            }
        }
        return list.copy(nodes = cleanNodes, offers = parsed.filter { it.id.isNotBlank() })
    }

    /** Null when the body has no `operators` array. */
    fun parseOperators(text: String): OperatorList? {
        val node = root(text) ?: return null
        if (!node.containsKey("operators")) return null
        return try {
            json.decodeFromJsonElement(OperatorList.serializer(), node)
        } catch (_: Exception) {
            null
        }
    }

    fun parseAnswer(text: String): ManagementAnswer? = root(text)?.let {
        try {
            json.decodeFromJsonElement(ManagementAnswer.serializer(), it)
        } catch (_: Exception) {
            null
        }
    }
}

/** Bodies the account routes accept. The password leaves here only, and is never stored. */
object ManagementRequests {
    fun login(operator: String, password: String): String = buildJsonObject {
        put("operator", operator)
        put("password", password)
    }.toString()

    fun newAccount(operator: String, role: Role, password: String): String = buildJsonObject {
        put("operator", operator)
        put("role", role.wire)
        put("password", password)
    }.toString()

    fun role(operator: String, role: Role): String = buildJsonObject {
        put("operator", operator)
        put("role", role.wire)
    }.toString()

    fun disabled(operator: String, disabled: Boolean): String = buildJsonObject {
        put("operator", operator)
        put("disabled", disabled)
    }.toString()

    fun revoke(operator: String): String = buildJsonObject {
        put("operator", operator)
    }.toString()
}

/**
 * `GET /v1/operations` query. Only the parameters the Agent accepts are sent; a value it would
 * refuse is left out instead of being sent as a request the Agent must reject.
 */
data class OperationsFilter(
    val kind: String? = null,
    val state: String? = null,
    val target: String? = null,
    val sinceUnix: Long? = null,
    val untilUnix: Long? = null,
    val limit: Int = 25,
    val offset: Int = 0,
) {
    fun query(): String {
        val safeLimit = if (limit in 1..100) limit else 25
        val parts = mutableListOf("limit=$safeLimit")
        if (offset > 0) parts += "offset=$offset"
        if (kind != null && kind in OperationRecord.KINDS) parts += "kind=$kind"
        if (state != null && state in OperationRecord.STATES) parts += "state=$state"
        target?.trim()?.takeIf { it.isNotEmpty() && it.length <= 64 }?.let {
            parts += "target=" + java.net.URLEncoder.encode(it, "UTF-8")
        }
        sinceUnix?.takeIf { it >= 0 }?.let { parts += "since=$it" }
        untilUnix?.takeIf { it >= 0 }?.let { parts += "until=$it" }
        return parts.joinToString("&")
    }

    companion object {
        fun fromDate(value: String): Long? {
            val match = Regex("^(\\d{4})-(\\d{2})-(\\d{2})$").matchEntire(value.trim()) ?: return null
            val (year, month, day) = match.destructured
            return try {
                val date = java.time.LocalDate.of(year.toInt(), month.toInt(), day.toInt())
                date.atStartOfDay(java.time.ZoneOffset.UTC).toEpochSecond()
            } catch (_: Exception) {
                null
            }
        }
    }
}

/** The rules for a session, kept in one place so both the app and its tests read the same answer. */
object AuthRules {
    const val SESSION_PREFIX = "btops_"

    /** Session lifetime and hard limit as the Agent defines them (ADR-0061). */
    const val LIFETIME_S = 12L * 60 * 60
    const val MAX_LIFETIME_S = 7L * 24 * 60 * 60

    /** A sign-in is accepted only with 200, the Agent's token prefix and a known role. */
    fun accepted(grant: SessionGrant?, httpStatus: Int): Boolean =
        httpStatus == 200 &&
            grant != null &&
            grant.session.orEmpty().startsWith(SESSION_PREFIX) &&
            grant.roleOrNull != null

    enum class Failure {
        NONE,
        BAD_CREDENTIALS,
        EXPIRED,
        REVOKED,
        DISABLED,
        FORBIDDEN,
        LOCKED,
        NO_STORE,
        OTHER,
    }

    /** The reason code the Agent sends decides the message; a bare 401 stays "bad credentials". */
    fun failure(httpStatus: Int?, reason: String? = null): Failure = when (httpStatus) {
        401 -> when (reason) {
            "session_expired" -> Failure.EXPIRED
            "session_revoked" -> Failure.REVOKED
            "account_disabled" -> Failure.DISABLED
            else -> Failure.BAD_CREDENTIALS
        }
        403 -> Failure.FORBIDDEN
        429 -> Failure.LOCKED
        503 -> Failure.NO_STORE
        null -> Failure.OTHER
        else -> if (httpStatus == 500) Failure.OTHER else Failure.OTHER
    }

    enum class Expiry { UNKNOWN, LIVE, RENEW_SOON, EXPIRED }

    /** Never guesses: no expiry in the document is UNKNOWN, not "valid forever". */
    fun expiry(expiresUnix: Long?, nowUnix: Long): Expiry {
        if (expiresUnix == null) return Expiry.UNKNOWN
        val left = expiresUnix - nowUnix
        return when {
            left <= 0 -> Expiry.EXPIRED
            left <= LIFETIME_S / 4 -> Expiry.RENEW_SOON
            else -> Expiry.LIVE
        }
    }

    fun needsRenewal(expiresUnix: Long?, nowUnix: Long): Boolean = expiry(expiresUnix, nowUnix) == Expiry.RENEW_SOON
}

/** The single fact a status pill shows for one operation state. */
enum class StateKind { OK, BAD, WARN, INFO, UNKNOWN;

    companion object {
        fun of(state: String): StateKind = when (state) {
            "succeeded" -> OK
            "failed" -> BAD
            "cancelled", "interrupted" -> WARN
            "running" -> INFO
            else -> UNKNOWN
        }
    }
}
