package io.baft.operator.agent

import io.baft.operator.core.LifecycleAction
import io.baft.operator.core.TunnelRequests
import java.net.InetAddress
import java.net.ServerSocket
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The client runs against a one-shot loopback server that answers the exact bodies the Agent sends,
 * so the status codes, the bearer header and the parsed documents are checked without a device.
 * `com.sun.net.httpserver` is not part of the Android API, so the stub talks HTTP/1.1 itself.
 */
class AgentApiClientTest {

    private class StubServer(
        private val status: Int,
        private val body: String,
        private val dropResponse: Boolean = false,
    ) : AutoCloseable {
        private val socket = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
        val port: Int = socket.localPort
        var lastMethod: String? = null
        var lastPath: String? = null
        var lastAuth: String? = null
        var lastBody: String? = null

        private val thread = Thread {
            try {
                socket.accept().use { client ->
                    val input = client.getInputStream().bufferedReader(Charsets.UTF_8)
                    val requestLine = input.readLine() ?: return@use
                    val parts = requestLine.split(" ")
                    lastMethod = parts.getOrNull(0)
                    lastPath = parts.getOrNull(1)
                    var contentLength = 0
                    while (true) {
                        val line = input.readLine() ?: break
                        if (line.isEmpty()) break
                        val colon = line.indexOf(':')
                        if (colon <= 0) continue
                        val name = line.substring(0, colon).trim()
                        val value = line.substring(colon + 1).trim()
                        when {
                            name.equals("Authorization", ignoreCase = true) -> lastAuth = value
                            name.equals("Content-Length", ignoreCase = true) -> contentLength = value.toIntOrNull() ?: 0
                        }
                    }
                    if (contentLength > 0) {
                        val chars = CharArray(contentLength)
                        var read = 0
                        while (read < contentLength) {
                            val step = input.read(chars, read, contentLength - read)
                            if (step < 0) break
                            read += step
                        }
                        lastBody = String(chars, 0, read)
                    }
                    if (dropResponse) {
                        // The request reached the server, but no response can confirm its outcome.
                        // Closing the listener also prevents a transparent retry from hanging here.
                        socket.close()
                        return@use
                    }
                    val bytes = body.toByteArray(Charsets.UTF_8)
                    val head = "HTTP/1.1 $status X\r\nContent-Type: application/json\r\n" +
                        "Content-Length: ${bytes.size}\r\nConnection: close\r\n\r\n"
                    val output = client.getOutputStream()
                    output.write(head.toByteArray(Charsets.UTF_8))
                    output.write(bytes)
                    output.flush()
                }
            } catch (_: Exception) {
                // The test closes the socket when it is done.
            }
        }.apply {
            isDaemon = true
            start()
        }

        override fun close() = socket.close()
    }

    private fun freePort(): Int = ServerSocket(0).use { it.localPort }

    @Test
    fun `health is read without a token`() = runBlocking {
        StubServer(200, """{"ok":true}""").use { server ->
            assertTrue(AgentApiClient().health(server.port))
            assertEquals("GET", server.lastMethod)
            assertEquals("/v1/health", server.lastPath)
            assertNull(server.lastAuth)
        }
    }

    @Test
    fun `health is false when nothing answers`() = runBlocking {
        assertFalse(AgentApiClient(timeoutMs = 1_000).health(freePort()))
    }

    @Test
    fun `tunnel list is read with the bearer token`() = runBlocking {
        val body = """{"tunnels":[{"instance":"t1","current":true,"configured":true,"agent_listen":"127.0.0.1:18080","active":true,"sub":"running","enabled":true}],"total":1,"truncated":false}"""
        StubServer(200, body).use { server ->
            val list = AgentApiClient().tunnels(server.port, "token-abc")
            assertEquals("Bearer token-abc", server.lastAuth)
            assertEquals("/v1/host/tunnels", server.lastPath)
            assertEquals(1, list.tunnels.size)
            assertEquals("t1", list.tunnels[0].instance)
            assertTrue(list.tunnels[0].current)
        }
    }

    @Test
    fun `a lifecycle request posts the body and reads the receipt`() = runBlocking {
        StubServer(200, """{"result":"applied","replayed":false}""").use { server ->
            val body = TunnelRequests.lifecycle(LifecycleAction.START, "key-0001")
            val receipt = AgentApiClient().lifecycle(server.port, "token-abc", body)
            assertEquals("POST", server.lastMethod)
            assertEquals("/v1/tunnel/lifecycle", server.lastPath)
            assertEquals(body, server.lastBody)
            assertEquals("applied", receipt.result)
            assertFalse(receipt.replayed)
        }
    }

    @Test
    fun `edit and remove use their own routes`() = runBlocking {
        StubServer(200, """{"result":"applied","replayed":false}""").use { server ->
            val edit = AgentApiClient().editTunnel(
                server.port,
                "token-abc",
                TunnelRequests.edit("key-0002", "198.51.100.9", emptyList()),
            )
            assertEquals("/v1/tunnel/edit", server.lastPath)
            assertEquals("applied", edit.result)
        }
        StubServer(200, """{"result":"applied","replayed":false}""").use { server ->
            val remove = AgentApiClient().removeTunnel(
                server.port,
                "token-abc",
                TunnelRequests.remove("key-0003", "t1"),
            )
            assertEquals("/v1/tunnel/remove", server.lastPath)
            assertTrue(server.lastBody!!.contains(""""confirm_name":"t1""""))
            assertEquals("applied", remove.result)
        }
    }

    @Test
    fun `a 401 carries its reason and a 403 carries forbidden`() = runBlocking {
        StubServer(401, """{"error":"unauthorized","reason":"session_expired"}""").use { server ->
            val answer = ManagementApiClient().operators(server.port, "tok")
            assertEquals(401, answer.status)
            assertEquals("session_expired", answer.reason)
        }
        StubServer(403, """{"error":"forbidden"}""").use { server ->
            val answer = ManagementApiClient().operators(server.port, "tok")
            assertEquals(403, answer.status)
            assertEquals("forbidden", answer.reason)
        }
    }

    @Test
    fun `a wrong token is reported as a refused token`() {
        StubServer(401, """{"error":"unauthorized"}""").use { server ->
            val error = assertThrows(AgentApiException::class.java) {
                runBlocking { AgentApiClient().tunnels(server.port, "wrong") }
            }
            assertEquals(401, error.httpCode)
            assertEquals("the Agent refused the token", error.message)
        }
    }

    @Test
    fun `a 409 keeps the agent message`() {
        StubServer(409, """{"error":"the agent was started without --instance; it does not manage a unit"}""")
            .use { server ->
                val error = assertThrows(AgentApiException::class.java) {
                    runBlocking {
                        AgentApiClient().lifecycle(
                            server.port,
                            "token-abc",
                            TunnelRequests.lifecycle(LifecycleAction.STOP, "key-0004"),
                        )
                    }
                }
                assertEquals(409, error.httpCode)
                assertTrue(error.message!!.contains("does not manage a unit"))
            }
    }

    @Test
    fun `a 422 keeps the field detail`() {
        StubServer(422, """{"error":"invalid request","detail":"peer_host is not a unicast address"}""")
            .use { server ->
                val error = assertThrows(AgentApiException::class.java) {
                    runBlocking {
                        AgentApiClient().editTunnel(
                            server.port,
                            "token-abc",
                            TunnelRequests.edit("key-0005", "127.0.0.1", emptyList()),
                        )
                    }
                }
                assertEquals(422, error.httpCode)
                assertTrue(error.message!!.contains("unicast"))
            }
    }

    @Test
    fun `a body that is not the published document is refused`() {
        StubServer(200, "<html>panel</html>").use { server ->
            val error = assertThrows(AgentApiException::class.java) {
                runBlocking { AgentApiClient().tunnels(server.port, "token-abc") }
            }
            assertEquals("the tunnel list is not the published document", error.message)
        }
    }

    @Test
    fun `a closed port is reported as no answer`() {
        val error = assertThrows(AgentApiException::class.java) {
            runBlocking { AgentApiClient(timeoutMs = 1_000).tunnels(freePort(), "token-abc") }
        }
        assertEquals("agent did not answer on the forward", error.message)
        assertNull(error.httpCode)
    }

    private data class FeatureCall(
        val method: String,
        val path: String,
        val send: suspend (AgentApiClient, Int) -> Any?,
    )

    private val featureCalls = listOf(
        FeatureCall("GET", "/v1/engines") { client, port -> client.engines(port, "feature-token") },
        FeatureCall("GET", "/v1/geo") { client, port -> client.geo(port, "feature-token") },
        FeatureCall("GET", "/v1/diagnostics") { client, port -> client.diagnostics(port, "feature-token") },
        FeatureCall("POST", "/v1/diagnostics") { client, port -> client.runDiagnostics(port, "feature-token") },
    )

    @Test
    fun `feature routes preserve authentication unsupported setup and server failures`() {
        val failures = listOf(
            401 to "unauthorized",
            403 to "forbidden",
            404 to "route not supported",
            409 to "setup pending: this instance has no configuration yet",
            503 to "diagnostics service unavailable",
        )
        for (call in featureCalls) {
            for ((status, reason) in failures) {
                StubServer(status, """{"error":"$reason"}""").use { server ->
                    val error = assertThrows(AgentApiException::class.java) {
                        runBlocking { call.send(AgentApiClient(), server.port) }
                    }
                    assertEquals("${call.method} ${call.path}", status, error.httpCode)
                    assertEquals(if (status == 401) "the Agent refused the token" else reason, error.message)
                    assertEquals(call.method, server.lastMethod)
                    assertEquals(call.path, server.lastPath)
                    assertEquals("Bearer feature-token", server.lastAuth)
                }
            }
        }
    }

    @Test
    fun `only the explicit missing stored diagnostics GET becomes null`() {
        val missing = """{"error":"no diagnostics stored"}"""
        StubServer(404, missing).use { server ->
            assertNull(runBlocking { AgentApiClient().diagnostics(server.port, "feature-token") })
            assertEquals("GET", server.lastMethod)
        }
        for (call in featureCalls.filterNot { it.method == "GET" && it.path == "/v1/diagnostics" }) {
            StubServer(404, missing).use { server ->
                val error = assertThrows(AgentApiException::class.java) {
                    runBlocking { call.send(AgentApiClient(), server.port) }
                }
                assertEquals(404, error.httpCode)
            }
        }
    }

    @Test
    fun `invalid feature documents do not become absent data or successful runs`() {
        for (call in featureCalls) {
            StubServer(200, "{}").use { server ->
                val error = assertThrows(AgentApiException::class.java) {
                    runBlocking { call.send(AgentApiClient(), server.port) }
                }
                assertTrue(error.message.orEmpty().contains("not the published document"))
            }
        }
    }

    @Test
    fun `an unsupported or absent version is distinguishable from an invalid v1 body`() {
        for (call in featureCalls.filterNot { it.path == "/v1/geo" }) {
            val catalog = call.path == "/v1/engines"
            val versionKey = if (catalog) "contract_version" else "diagnostics_version"
            val arrayKey = if (catalog) "engines" else "tiers"
            for (document in listOf("""{"$arrayKey":[]}""", """{"$versionKey":9,"$arrayKey":[]}""")) {
                StubServer(200, document).use { server ->
                    val error = assertThrows(AgentApiException::class.java) {
                        runBlocking { call.send(AgentApiClient(), server.port) }
                    }
                    assertTrue(error.message.orEmpty().contains("missing or unsupported $versionKey"))
                }
            }
            StubServer(200, """{"$versionKey":1}""").use { server ->
                val error = assertThrows(AgentApiException::class.java) {
                    runBlocking { call.send(AgentApiClient(), server.port) }
                }
                assertTrue(error.message.orEmpty().contains("not the published document"))
                assertFalse(error.message.orEmpty().contains("unsupported"))
            }
        }
    }

    @Test
    fun `a non-text Agent error still keeps its HTTP status`() {
        StubServer(503, """{"error":{"message":"unavailable"}}""").use { server ->
            val error = assertThrows(AgentApiException::class.java) {
                runBlocking { AgentApiClient().geo(server.port, "feature-token") }
            }
            assertEquals(503, error.httpCode)
            assertEquals("agent answered HTTP 503", error.message)
        }
    }

    @Test
    fun `feature transport failures keep their cause instead of returning null`() {
        for (call in featureCalls) {
            val error = assertThrows(AgentApiException::class.java) {
                runBlocking { call.send(AgentApiClient(timeoutMs = 1_000, actionTimeoutMs = 1_000), freePort()) }
            }
            assertNull(error.httpCode)
            assertTrue(error.cause != null)
            assertEquals("agent did not answer on the forward", error.message)
        }
    }

    @Test
    fun `a diagnostics POST accepted without a response remains a transport failure`() {
        StubServer(200, "{}", dropResponse = true).use { server ->
            val error = assertThrows(AgentApiException::class.java) {
                runBlocking { AgentApiClient(actionTimeoutMs = 1_000).runDiagnostics(server.port, "feature-token") }
            }
            assertEquals("POST", server.lastMethod)
            assertEquals("/v1/diagnostics", server.lastPath)
            assertEquals("{}", server.lastBody)
            assertNull(error.httpCode)
            assertTrue(error.cause != null)
        }
    }
}
