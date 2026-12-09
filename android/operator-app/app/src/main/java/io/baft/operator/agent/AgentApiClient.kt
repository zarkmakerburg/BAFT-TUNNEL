package io.baft.operator.agent

import io.baft.operator.core.AgentStatusParser
import io.baft.operator.core.AgentStatusReport
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class AgentApiException(message: String, cause: Throwable? = null) : Exception(message, cause)

/**
 * Reads the local Agent API through the SSH forward. The Agent stays on its own loopback, so the
 * only address this client may use is 127.0.0.1 with the forwarded port.
 */
class AgentApiClient(
    private val dispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val timeoutMs: Int = 6_000,
) {
    suspend fun status(forwardedPort: Int, token: String): AgentStatusReport = withContext(dispatcher) {
        if (forwardedPort !in 1..65535) throw AgentApiException("no forwarded port")
        val connection = URL("http://127.0.0.1:$forwardedPort/v1/status").openConnection() as HttpURLConnection
        connection.connectTimeout = timeoutMs
        connection.readTimeout = timeoutMs
        connection.requestMethod = "GET"
        connection.setRequestProperty("Authorization", "Bearer $token")
        connection.setRequestProperty("Accept", "application/json")
        try {
            val code = connection.responseCode
            if (code != HttpURLConnection.HTTP_OK) throw AgentApiException("agent answered HTTP $code")
            val body = connection.inputStream.bufferedReader().use { it.readText() }
            AgentStatusParser.parseOrNull(body) ?: throw AgentApiException("agent status is not the published document")
        } catch (error: AgentApiException) {
            throw error
        } catch (error: Exception) {
            throw AgentApiException("agent did not answer on the forward", error)
        } finally {
            connection.disconnect()
        }
    }
}
