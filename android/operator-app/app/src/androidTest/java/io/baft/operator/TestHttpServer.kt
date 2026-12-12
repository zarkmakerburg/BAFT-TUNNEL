package io.baft.operator

import java.io.BufferedInputStream
import java.io.Closeable
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.Collections

/** One HTTP request as the test server received it, byte for byte after the headers. */
data class ReceivedRequest(
    val method: String,
    val path: String,
    val headers: Map<String, String>,
    val body: String,
) {
    /** Header names are case-insensitive on the wire, so the map stores them lowercase. */
    fun header(name: String): String? = headers[name.lowercase()]

    /** The session or token the client sent, without its scheme. */
    val bearer: String?
        get() = header("authorization")?.trim()?.removePrefix("Bearer")?.trim()

    /** The value of one query parameter, or null when the client did not send it. */
    fun query(name: String): String? {
        val query = path.substringAfter('?', "")
        if (query.isEmpty()) return null
        return query.split('&').firstOrNull { it.substringBefore('=') == name }?.substringAfter('=')
    }

    val route: String get() = path.substringBefore('?')
}

/** What the test server answers. */
data class Reply(val status: Int, val body: String = "{}", val dropResponse: Boolean = false)

/**
 * A real HTTP server on 127.0.0.1, so a test sends real bytes through the same client class the app
 * uses: a socket, a status line, headers, a body and a timeout are all real. Only the Agent behind
 * the port is scripted here; the routes, the status codes and the documents are the Agent's own.
 */
class TestHttpServer(private val answer: (ReceivedRequest) -> Reply) : Closeable {
    private val socket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
    private val worker = Thread({ acceptLoop() }, "baft-test-http")
    private val clients = mutableSetOf<Socket>()
    val requests: MutableList<ReceivedRequest> = Collections.synchronizedList(mutableListOf())

    val port: Int get() = socket.localPort

    init {
        worker.isDaemon = true
        worker.start()
    }

    private fun acceptLoop() {
        while (!socket.isClosed) {
            val client = try {
                socket.accept()
            } catch (_: Exception) {
                continue
            }
            val admitted = synchronized(clients) {
                // close() can win after accept() but before this socket is registered. Never let
                // that accepted connection escape fixture cleanup and hold a client until timeout.
                if (socket.isClosed) false else clients.add(client)
            }
            if (!admitted) {
                runCatching { client.close() }
                continue
            }
            Thread({ serve(client) }, "baft-test-http-conn").apply { isDaemon = true }.start()
        }
    }

    private fun serve(client: Socket) {
        try {
            client.soTimeout = 10_000
            val input = BufferedInputStream(client.getInputStream())
            val output = client.getOutputStream()
            val request = readRequest(input) ?: return
            requests.add(request)
            val reply = try {
                answer(request)
            } catch (_: Exception) {
                Reply(500, """{"error":"test server failure"}""")
            }
            if (reply.dropResponse) return
            write(output, reply)
        } catch (_: Exception) {
            // A broken connection is the test's business, not the server's.
        } finally {
            runCatching { client.close() }
            synchronized(clients) { clients.remove(client) }
        }
    }

    private fun readRequest(input: InputStream): ReceivedRequest? {
        val requestLine = readLine(input) ?: return null
        val parts = requestLine.split(' ').filter { it.isNotEmpty() }
        if (parts.size < 2) return null
        val headers = mutableMapOf<String, String>()
        while (true) {
            val line = readLine(input) ?: break
            if (line.isEmpty()) break
            val colon = line.indexOf(':')
            if (colon <= 0) continue
            headers[line.substring(0, colon).trim().lowercase()] = line.substring(colon + 1).trim()
        }
        val length = headers["content-length"]?.toIntOrNull() ?: 0
        val body = if (length > 0) {
            val bytes = ByteArray(length)
            var read = 0
            while (read < length) {
                val got = input.read(bytes, read, length - read)
                if (got < 0) break
                read += got
            }
            String(bytes, 0, read, Charsets.UTF_8)
        } else {
            ""
        }
        return ReceivedRequest(parts[0].uppercase(), parts[1], headers, body)
    }

    private fun readLine(input: InputStream): String? {
        val text = StringBuilder()
        while (true) {
            val byte = input.read()
            if (byte == -1) return if (text.isEmpty()) null else text.toString()
            if (byte == '\n'.code) {
                if (text.isNotEmpty() && text[text.length - 1] == '\r') text.setLength(text.length - 1)
                return text.toString()
            }
            text.append(byte.toChar())
        }
    }

    private fun write(output: OutputStream, reply: Reply) {
        val body = reply.body.toByteArray(Charsets.UTF_8)
        val header = "HTTP/1.1 ${reply.status} ${reason(reply.status)}\r\n" +
            "Content-Type: application/json\r\n" +
            "Content-Length: ${body.size}\r\n" +
            "Connection: close\r\n\r\n"
        output.write(header.toByteArray(Charsets.UTF_8))
        output.write(body)
        output.flush()
    }

    private fun reason(status: Int): String = when (status) {
        200 -> "OK"
        201 -> "Created"
        400 -> "Bad Request"
        401 -> "Unauthorized"
        403 -> "Forbidden"
        404 -> "Not Found"
        409 -> "Conflict"
        429 -> "Too Many Requests"
        503 -> "Service Unavailable"
        else -> "Error"
    }

    override fun close() {
        runCatching { socket.close() }
        worker.interrupt()
        val accepted = synchronized(clients) { clients.toList().also { clients.clear() } }
        accepted.forEach { client -> runCatching { client.close() } }
    }
}
