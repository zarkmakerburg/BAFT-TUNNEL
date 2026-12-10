package io.baft.operator.agent

import io.baft.operator.core.AgentStatusParser
import io.baft.operator.core.AgentStatusReport
import io.baft.operator.core.HostTunnelList
import io.baft.operator.core.TunnelJson
import io.baft.operator.core.TunnelReceipt
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

class AgentApiException(
    message: String,
    val httpCode: Int? = null,
    cause: Throwable? = null,
) : Exception(message, cause)

/**
 * Talks to the local Agent API through the SSH forward. The Agent stays on its own loopback, so the
 * only address this client may use is 127.0.0.1 with the forwarded port.
 *
 * Reads use [timeoutMs]. Start, stop, edit and remove use [actionTimeoutMs], because the Agent waits
 * for systemd before it answers with a receipt. A timeout does not mean the action was refused: the
 * Agent says so itself, and the caller must show that the operation is not confirmed.
 */
class AgentApiClient(
    private val dispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val timeoutMs: Int = 6_000,
    private val actionTimeoutMs: Int = 30_000,
) {
    suspend fun status(forwardedPort: Int, token: String): AgentStatusReport = withContext(dispatcher) {
        val body = call(forwardedPort, "GET", "/v1/status", token, null, timeoutMs)
        AgentStatusParser.parseOrNull(body)
            ?: throw AgentApiException("agent status is not the published document")
    }

    /** `GET /v1/health` needs no token. False means the port did not answer with the health body. */
    suspend fun health(forwardedPort: Int): Boolean = withContext(dispatcher) {
        try {
            val body = call(forwardedPort, "GET", "/v1/health", null, null, timeoutMs)
            (Json.parseToJsonElement(body) as? JsonObject)
                ?.get("ok")?.jsonPrimitive?.booleanOrNull == true
        } catch (_: AgentApiException) {
            false
        }
    }

    suspend fun tunnels(forwardedPort: Int, token: String): HostTunnelList = withContext(dispatcher) {
        val body = call(forwardedPort, "GET", "/v1/host/tunnels", token, null, timeoutMs)
        TunnelJson.parseList(body)
            ?: throw AgentApiException("the tunnel list is not the published document")
    }

    /** `GET /v1/engines`: the discovered catalog. Null on failure is never a fake catalog. */
    suspend fun engines(forwardedPort: Int, token: String): io.baft.operator.core.EnginesCatalog? = withContext(dispatcher) {
        try {
            val body = call(forwardedPort, "GET", "/v1/engines", token, null, timeoutMs)
            io.baft.operator.core.EnginesJson.parse(body)
        } catch (_: AgentApiException) {
            null
        }
    }

    /** `GET /v1/geo`: country only, never the address. Null on failure. */
    suspend fun geo(forwardedPort: Int, token: String): io.baft.operator.core.GeoReport? = withContext(dispatcher) {
        try {
            val body = call(forwardedPort, "GET", "/v1/geo", token, null, timeoutMs)
            io.baft.operator.core.GeoJson.parse(body)
        } catch (_: AgentApiException) {
            null
        }
    }

    /** `GET /v1/diagnostics`: the stored report. Null when the Agent has none. */
    suspend fun diagnostics(forwardedPort: Int, token: String): io.baft.operator.core.DiagnosticsReport? = withContext(dispatcher) {
        try {
            val body = call(forwardedPort, "GET", "/v1/diagnostics", token, null, timeoutMs)
            io.baft.operator.core.DiagnosticsJson.parse(body)
        } catch (_: AgentApiException) {
            null
        }
    }

    /** `POST /v1/diagnostics`: runs the tiers. Null when the Agent cannot run them. */
    suspend fun runDiagnostics(forwardedPort: Int, token: String): io.baft.operator.core.DiagnosticsReport? = withContext(dispatcher) {
        try {
            val body = call(forwardedPort, "POST", "/v1/diagnostics", token, "{}", actionTimeoutMs)
            io.baft.operator.core.DiagnosticsJson.parse(body)
        } catch (_: AgentApiException) {
            null
        }
    }

    suspend fun lifecycle(forwardedPort: Int, token: String, body: String): TunnelReceipt =
        action(forwardedPort, token, "/v1/tunnel/lifecycle", body)

    suspend fun editTunnel(forwardedPort: Int, token: String, body: String): TunnelReceipt =
        action(forwardedPort, token, "/v1/tunnel/edit", body)

    suspend fun removeTunnel(forwardedPort: Int, token: String, body: String): TunnelReceipt =
        action(forwardedPort, token, "/v1/tunnel/remove", body)

    private suspend fun action(
        forwardedPort: Int,
        token: String,
        path: String,
        body: String,
    ): TunnelReceipt = withContext(dispatcher) {
        val answer = call(forwardedPort, "POST", path, token, body, actionTimeoutMs)
        TunnelJson.parseReceipt(answer)
            ?: throw AgentApiException("the receipt is not the published document")
    }

    private fun call(
        forwardedPort: Int,
        method: String,
        path: String,
        token: String?,
        body: String?,
        timeout: Int,
    ): String {
        if (forwardedPort !in 1..65535) throw AgentApiException("no forwarded port")
        val connection =
            URL("http://127.0.0.1:$forwardedPort$path").openConnection() as HttpURLConnection
        connection.connectTimeout = timeout
        connection.readTimeout = timeout
        connection.requestMethod = method
        connection.setRequestProperty("Accept", "application/json")
        if (token != null) connection.setRequestProperty("Authorization", "Bearer $token")
        try {
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json")
                connection.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            }
            val code = connection.responseCode
            val text = (if (code in 200..299) connection.inputStream else connection.errorStream)
                ?.bufferedReader()?.use { it.readText() }
                .orEmpty()
            if (code == HttpURLConnection.HTTP_UNAUTHORIZED) {
                throw AgentApiException("the Agent refused the token", code)
            }
            if (code !in 200..299) {
                throw AgentApiException(agentMessage(text) ?: "agent answered HTTP $code", code)
            }
            return text
        } catch (error: AgentApiException) {
            throw error
        } catch (error: Exception) {
            throw AgentApiException("agent did not answer on the forward", null, error)
        } finally {
            connection.disconnect()
        }
    }

    /** The Agent sends `{"error": "…", "detail": "…"}` for a refusal, and nothing else is claimed. */
    private fun agentMessage(text: String): String? {
        val root = try {
            Json.parseToJsonElement(text) as? JsonObject
        } catch (_: Exception) {
            null
        } ?: return null
        val error = root["error"]?.jsonPrimitive?.contentOrNull ?: return null
        val detail = root["detail"]?.jsonPrimitive?.contentOrNull
        return if (detail.isNullOrBlank()) error else "$error ($detail)"
    }
}
