package io.baft.operator.ssh

import com.jcraft.jsch.ChannelExec
import com.jcraft.jsch.ChannelShell
import com.jcraft.jsch.HostKey
import com.jcraft.jsch.HostKeyRepository
import com.jcraft.jsch.JSch
import com.jcraft.jsch.JSchException
import com.jcraft.jsch.Session
import com.jcraft.jsch.UserInfo
import io.baft.operator.core.HostKeyPin
import io.baft.operator.core.LocalForwardPlan
import io.baft.operator.core.Redaction
import io.baft.operator.core.ServerProfile
import java.io.InputStream
import java.io.OutputStream
import java.util.Base64

class SshFailure(message: String, cause: Throwable? = null) : Exception(message, cause)

/**
 * Thrown when the server key is not pinned yet. Nothing was authenticated: the handshake stopped
 * after the key exchange. The caller shows [fingerprint] to the operator and pins it only after an
 * explicit confirmation.
 */
class HostKeyNotPinned(val fingerprint: String) :
    Exception("the server host key is not pinned yet: $fingerprint")

/** The answer of one command that ran over the approved session. */
data class ExecResult(
    val exitCode: Int,
    val stdout: String,
    val stderr: String,
    val timedOut: Boolean,
) {
    val ok: Boolean get() = !timedOut && exitCode == 0
}

/** The transport boundary used by the operator; every session owns exactly one Agent forward. */
interface SshClient {
    fun connect(profile: ServerProfile, log: (String) -> Unit = {}): SshSession
}

interface SshSession {
    val localForwardPort: Int
    val hostKeyFingerprint: String
    val connected: Boolean
    fun exec(
        command: String,
        timeoutMs: Int = 120_000,
        maxBytes: Int = 512_000,
        onLine: (String) -> Unit = {},
    ): ExecResult
    fun openShell(cols: Int = 100, rows: Int = 30): ShellChannel
    fun close()
}

/** Holds the live SSH session and its loopback forward to the Agent. */
class SshConnection internal constructor(
    private val session: Session,
    override val localForwardPort: Int,
    override val hostKeyFingerprint: String,
) : SshSession {
    override val connected: Boolean get() = session.isConnected

    /**
     * Runs one command on the server over this session and returns what it printed.
     *
     * The command is built by [io.baft.operator.core.AgentInstaller] from a checked instance name;
     * no field text is joined to it. Output is capped so a chatty command cannot fill the memory.
     */
    override fun exec(
        command: String,
        timeoutMs: Int,
        maxBytes: Int,
        onLine: (String) -> Unit,
    ): ExecResult {
        val channel = session.openChannel("exec") as ChannelExec
        channel.setCommand(command)
        channel.setInputStream(null)
        val stdout = StringBuilder()
        val stderr = StringBuilder()
        var open = false
        try {
            channel.connect(15_000)
            open = true
            val readers = listOf(
                startPump(channel.inputStream, stdout, maxBytes, onLine),
                startPump(channel.errStream, stderr, maxBytes, onLine),
            )
            val deadline = System.currentTimeMillis() + timeoutMs
            while (!channel.isClosed && System.currentTimeMillis() < deadline) {
                Thread.sleep(120)
            }
            val timedOut = !channel.isClosed
            if (timedOut) channel.disconnect()
            readers.forEach { runCatching { it.join(2_000) } }
            return ExecResult(
                exitCode = if (timedOut) -1 else channel.exitStatus,
                stdout = synchronized(stdout) { stdout.toString() },
                stderr = synchronized(stderr) { stderr.toString() },
                timedOut = timedOut,
            )
        } finally {
            if (open) runCatching { channel.disconnect() }
        }
    }

    private fun startPump(
        stream: InputStream,
        sink: StringBuilder,
        maxBytes: Int,
        onLine: (String) -> Unit,
    ): Thread = Thread {
        val buffer = ByteArray(4096)
        val carry = StringBuilder()
        try {
            while (true) {
                val read = stream.read(buffer)
                if (read < 0) break
                val text = String(buffer, 0, read, Charsets.UTF_8)
                synchronized(sink) { if (sink.length < maxBytes) sink.append(text) }
                carry.append(text)
                var index = carry.indexOf("\n")
                while (index >= 0) {
                    runCatching { onLine(carry.substring(0, index).trimEnd('\r')) }
                    carry.delete(0, index + 1)
                    index = carry.indexOf("\n")
                }
            }
        } catch (_: Exception) {
            // A closed channel ends the read; the result tells the caller what happened.
        }
    }.also { it.isDaemon = true; it.start() }

    override fun openShell(cols: Int, rows: Int): ShellChannel {
        val channel = session.openChannel("shell") as ChannelShell
        channel.setPty(true)
        channel.setPtyType("xterm-256color", cols, rows, 0, 0)
        channel.connect(15_000)
        return ShellChannel(channel)
    }

    override fun close() {
        if (session.isConnected) session.disconnect()
    }
}

class ShellChannel(private val channel: ChannelShell) {
    val input: OutputStream get() = channel.outputStream
    val output: InputStream get() = channel.inputStream
    val connected: Boolean get() = channel.isConnected

    /** Sends an SSH window-change request. Not yet proven on a device; see android/README.md. */
    fun resize(cols: Int, rows: Int) {
        channel.setPtySize(cols, rows, 0, 0)
    }

    fun close() {
        channel.disconnect()
    }
}

/**
 * Accepts the handshake only for the exact pinned key. With no pin the handshake is refused and
 * the observed fingerprint is recorded, so the operator can verify it. There is no branch that
 * learns a key and connects in the same step.
 */
internal class PinnedHostKeyRepository(private val pin: HostKeyPin?) : HostKeyRepository {
    var observedFingerprint: String? = null
        private set

    override fun check(host: String?, key: ByteArray): Int {
        observedFingerprint = HostKeyPin.fingerprint(key)
        return when {
            pin == null -> HostKeyRepository.NOT_INCLUDED
            pin.accepts(key) -> HostKeyRepository.OK
            else -> HostKeyRepository.CHANGED
        }
    }

    override fun add(hostkey: HostKey, ui: UserInfo?) {
        throw UnsupportedOperationException("host keys are pinned by the operator, not learned")
    }

    override fun remove(host: String?, type: String?) = Unit

    override fun remove(host: String?, type: String?, key: ByteArray) = Unit

    override fun getKnownHostsRepositoryID(): String = "baft-operator-pin"

    override fun getHostKey(): Array<HostKey> = emptyArray()

    // JSch asks this repository for known keys before the key exchange
    // (prefer_known_host_key_types) and passes a null key type for that lookup. The pin holds one
    // key and no known-hosts list, so the answer is empty, and a null argument must not crash.
    override fun getHostKey(host: String?, type: String?): Array<HostKey> = emptyArray()
}

/** mwiede/JSch client: pinned host key, password and/or public-key auth, one loopback forward. */
class JschSshClient(private val connectTimeoutMs: Int = 20_000) : SshClient {

    override fun connect(profile: ServerProfile, log: (String) -> Unit): SshConnection {
        val plan = when (val result = LocalForwardPlan.plan(profile.localForwardPort)) {
            is LocalForwardPlan.Result.Ok -> result.plan
            is LocalForwardPlan.Result.Refused -> throw SshFailure(result.reason)
        }

        val jsch = JSch()
        val repository = PinnedHostKeyRepository(profile.hostKeyPin)
        jsch.hostKeyRepository = repository

        val session = jsch.getSession(profile.user, profile.host, profile.sshPort)
        session.setConfig("StrictHostKeyChecking", "yes")
        session.setConfig(
            "PreferredAuthentications",
            if (profile.usesKey) "publickey,password" else "password",
        )
        if (profile.usesKey) {
            session.setConfig(
                "PubkeyAcceptedAlgorithms",
                "ssh-ed25519,rsa-sha2-256,rsa-sha2-512,ecdsa-sha2-nistp256",
            )
        }
        session.setConfig(
            "server_host_key",
            "ssh-ed25519,rsa-sha2-256,rsa-sha2-512,ecdsa-sha2-nistp256",
        )

        try {
            if (profile.usesPassword) {
                session.setPassword(profile.password!!.toByteArray(Charsets.UTF_8))
            }
            if (profile.usesKey) {
                val privateKeyBytes: ByteArray = profile.privateKeyPem.toByteArray(Charsets.UTF_8)
                val passphraseBytes: ByteArray? = profile.passphrase?.toByteArray(Charsets.UTF_8)
                // The public half is derived from the private key by JSch.
                jsch.addIdentity("baft-operator", privateKeyBytes, null as ByteArray?, passphraseBytes)
            }
            session.connect(connectTimeoutMs)
        } catch (error: JSchException) {
            session.disconnect()
            val observed = repository.observedFingerprint
            if (profile.hostKeyPin == null && observed != null) {
                throw HostKeyNotPinned(observed)
            }
            throw SshFailure("SSH connection refused: ${Redaction.line(error.message.orEmpty())}", error)
        }

        // Second guard: JSch reports the negotiated host key as base64 text, not as the wire blob
        // the pin compares, so decode it before the check. The repository check above already
        // refused a mismatch; this one makes the connection refuse a key it could not verify.
        val observedKey = session.hostKey
        val observedBlob = observedKey?.let { hostKey ->
            runCatching { Base64.getDecoder().decode(hostKey.key) }.getOrNull()
        }
        val pin = profile.hostKeyPin
        if (pin == null || observedBlob == null || !pin.accepts(observedBlob)) {
            session.disconnect()
            throw SshFailure("the server host key does not match the stored pin")
        }

        val localPort = try {
            session.setPortForwardingL(
                plan.bindHost,
                plan.bindPort,
                plan.targetHost,
                plan.targetPort,
            )
        } catch (error: JSchException) {
            session.disconnect()
            throw SshFailure("local forward refused: ${Redaction.line(error.message.orEmpty())}", error)
        }

        log("SSH session established; host key ${pin.display}")
        log("forward ${plan.bindHost}:$localPort -> ${plan.targetHost}:${plan.targetPort}")
        return SshConnection(session, localPort, pin.display)
    }
}
