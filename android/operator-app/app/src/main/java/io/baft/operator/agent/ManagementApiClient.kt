package io.baft.operator.agent

import io.baft.operator.core.AuthRules
import io.baft.operator.core.FleetList
import io.baft.operator.core.Identity
import io.baft.operator.core.ManagementAnswer
import io.baft.operator.core.ManagementJson
import io.baft.operator.core.ManagementRequests
import io.baft.operator.core.OperationPage
import io.baft.operator.core.OperationsFilter
import io.baft.operator.core.OperatorList
import io.baft.operator.core.Role
import io.baft.operator.core.SessionGrant
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * One answer from the Agent: the HTTP status (null when nothing answered), the parsed document when
 * it was the published shape, and the Agent's own error phrase when it was not.
 */
data class AgentAnswer<T>(
    val status: Int? = null,
    val value: T? = null,
    val message: String? = null,
    val reason: String? = null,
) {
    val ok: Boolean get() = status != null && status in 200..299 && value != null
}

/**
 * The management routes of the Agent API over the same loopback forward the tunnel client uses.
 *
 * Nothing is retried here: a login, a role change or a revocation that timed out is reported as
 * unconfirmed, never repeated behind the operator's back.
 */
class ManagementApiClient(
    private val dispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val timeoutMs: Int = 8_000,
) {
    suspend fun login(port: Int, operator: String, password: String): AgentAnswer<SessionGrant> =
        post(port, null, "/v1/auth/login", ManagementRequests.login(operator, password)) {
            ManagementJson.parseSession(it)
        }

    /** Renewal needs the current session and rotates its secret; the caller must store the new one. */
    suspend fun renew(port: Int, session: String): AgentAnswer<SessionGrant> =
        post(port, session, "/v1/auth/renew", "") { ManagementJson.parseSession(it) }

    suspend fun logout(port: Int, session: String): AgentAnswer<ManagementAnswer> =
        post(port, session, "/v1/auth/logout", "") { ManagementJson.parseAnswer(it) }

    suspend fun whoAmI(port: Int, credential: String): AgentAnswer<Identity> =
        get(port, credential, "/v1/auth/whoami") { ManagementJson.parseIdentity(it) }

    suspend fun operations(
        port: Int,
        credential: String,
        filter: OperationsFilter,
    ): AgentAnswer<OperationPage> =
        get(port, credential, "/v1/operations?${filter.query()}") { ManagementJson.parseOperations(it) }

    suspend fun operation(port: Int, credential: String, id: String): AgentAnswer<OperationPage> {
        if (!ValidId.matches(id)) return AgentAnswer(status = null, message = "no operation id")
        return get(port, credential, "/v1/operations?id=$id") { ManagementJson.parseOperations(it) }
    }

    suspend fun fleet(port: Int, credential: String): AgentAnswer<FleetList> = withContext(dispatcher) {
        val nodes = rawGet(port, credential, "/v1/fleet/nodes")
        if (nodes.status != 200) {
            return@withContext AgentAnswer(nodes.status, null, nodes.message(), nodes.reason)
        }
        // The offer list is a second read; without it the screen shows nodes and no offers.
        val offers = rawGet(port, credential, "/v1/fleet/enroll")
        AgentAnswer(
            status = nodes.status,
            value = ManagementJson.parseFleet(nodes.body.orEmpty(), offers.body),
            message = nodes.message(),
            reason = nodes.reason,
        )
    }

    suspend fun operators(port: Int, credential: String): AgentAnswer<OperatorList> =
        get(port, credential, "/v1/operators") { ManagementJson.parseOperators(it) }

    suspend fun setRole(
        port: Int,
        credential: String,
        operator: String,
        role: Role,
    ): AgentAnswer<ManagementAnswer> =
        post(port, credential, "/v1/operators/role", ManagementRequests.role(operator, role)) {
            ManagementJson.parseAnswer(it)
        }

    suspend fun setDisabled(
        port: Int,
        credential: String,
        operator: String,
        disabled: Boolean,
    ): AgentAnswer<ManagementAnswer> =
        post(port, credential, "/v1/operators/disable", ManagementRequests.disabled(operator, disabled)) {
            ManagementJson.parseAnswer(it)
        }

    suspend fun revoke(
        port: Int,
        credential: String,
        operator: String,
    ): AgentAnswer<ManagementAnswer> =
        post(port, credential, "/v1/operators/revoke", ManagementRequests.revoke(operator)) {
            ManagementJson.parseAnswer(it)
        }

    suspend fun createAccount(
        port: Int,
        credential: String,
        operator: String,
        role: Role,
        password: String,
    ): AgentAnswer<ManagementAnswer> =
        post(
            port,
            credential,
            "/v1/operators",
            ManagementRequests.newAccount(operator, role, password),
        ) { ManagementJson.parseAnswer(it) }

    private suspend fun <T> get(
        port: Int,
        credential: String,
        path: String,
        parse: (String) -> T?,
    ): AgentAnswer<T> = withContext(dispatcher) {
        val raw = rawGet(port, credential, path)
        answer(raw, parse)
    }

    private suspend fun <T> post(
        port: Int,
        credential: String?,
        path: String,
        body: String,
        parse: (String) -> T?,
    ): AgentAnswer<T> = withContext(dispatcher) {
        answer(rawCall(port, "POST", path, credential, body), parse)
    }

    private fun <T> answer(raw: Raw, parse: (String) -> T?): AgentAnswer<T> {
        val value = if (!raw.body.isNullOrBlank()) parse(raw.body) else null
        return AgentAnswer(
            status = raw.status,
            value = value,
            message = raw.message(),
            reason = raw.reason,
        )
    }

    private fun rawGet(port: Int, credential: String, path: String): Raw =
        rawCall(port, "GET", path, credential, null)

    private fun rawCall(
        port: Int,
        method: String,
        path: String,
        credential: String?,
        body: String?,
    ): Raw {
        if (port !in 1..65535) return Raw(null, null, "no forwarded port")
        val connection = try {
            URL("http://127.0.0.1:$port$path").openConnection() as HttpURLConnection
        } catch (error: Exception) {
            return Raw(null, null, "agent did not answer on the forward")
        }
        connection.connectTimeout = timeoutMs
        connection.readTimeout = timeoutMs
        connection.requestMethod = method
        connection.setRequestProperty("Accept", "application/json")
        if (credential != null) connection.setRequestProperty("Authorization", "Bearer $credential")
        return try {
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json")
                connection.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            }
            val status = connection.responseCode
            val text = (if (status in 200..299) connection.inputStream else connection.errorStream)
                ?.bufferedReader()?.use { it.readText() }
            Raw(status, text, null)
        } catch (_: Exception) {
            Raw(null, null, "agent did not answer on the forward")
        } finally {
            connection.disconnect()
        }
    }

    private data class Raw(val status: Int?, val body: String?, val transport: String?) {
        val reason: String?
            get() = ManagementJson.parseReason(body.orEmpty())
                ?: ManagementJson.parseAnswer(body.orEmpty())?.error

        fun message(): String? {
            if (transport != null) return transport
            if (status == null) return "no answer"
            if (status in 200..299) return null
            val parsed = ManagementJson.parseAnswer(body.orEmpty())
            val phrase = parsed?.error ?: "HTTP $status"
            val detail = parsed?.detail
            return if (detail.isNullOrBlank()) phrase else "$phrase ($detail)"
        }
    }

    private object ValidId {
        private val shape = Regex("^[A-Za-z0-9_-]{8,64}$")
        fun matches(id: String): Boolean = shape.matches(id)
    }

}
