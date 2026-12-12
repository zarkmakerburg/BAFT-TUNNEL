package io.baft.operator.data

import android.content.Context
import io.baft.operator.core.Role
import io.baft.operator.core.ServerProfile
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.MessageDigest

/**
 * One node's operator session, sealed by the Android Keystore. The node identity is bound both to
 * the filename and to the encrypted document, so copying a file cannot give another node its token.
 * Names and credentials can change without changing the server identity. Replacing the endpoint,
 * SSH user or pinned key requires a fresh operator sign-in.
 *
 * Old unbound sessions cannot be attributed to a server safely. They are discarded, never assigned
 * to whichever profile happens to be selected after an upgrade. A corrupt document is also dropped.
 */
class SessionStore(
    context: Context,
    profile: ServerProfile,
    private val cipher: KeystoreCipher = KeystoreCipher(SESSION_ALIAS),
) {
    private val dir = File(context.applicationContext.filesDir, "session")
    private val scope = scopeOf(profile)
    private val file = File(dir, "$scope.session")
    private val temp = File(dir, "$scope.session.tmp")

    init {
        synchronized(lock) {
            File(dir, "operator.session").delete()
            File(dir, "operator.session.tmp").delete()
        }
    }

    data class Saved(
        val session: String,
        val operator: String,
        val role: Role?,
        val expiresUnix: Long?,
    )

    fun save(session: String, operator: String, role: Role?, expiresUnix: Long?) = synchronized(lock) {
        require(session.isNotBlank() && '\n' !in session && '\r' !in session) { "invalid session" }
        val body = listOf(
            "v2",
            scope,
            session,
            operator.replace('\n', ' ').replace('\r', ' '),
            role?.wire.orEmpty(),
            expiresUnix?.toString().orEmpty(),
        ).joinToString("\n")
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("session directory unavailable")
        try {
            FileOutputStream(temp).use { output ->
                output.write(cipher.seal(body.toByteArray(Charsets.UTF_8)))
                output.fd.sync()
            }
            // Android's private files directory is on one filesystem. Keep the previous valid
            // document if replacement fails, and report the failure rather than claim it was saved.
            if (!temp.renameTo(file)) throw IOException("session replacement failed")
        } finally {
            temp.delete()
        }
    }

    fun load(): Saved? = synchronized(lock) {
        if (!file.isFile) return@synchronized null
        val text = try {
            String(cipher.open(file.readBytes()), Charsets.UTF_8)
        } catch (_: Exception) {
            clear()
            return@synchronized null
        }
        val lines = text.split("\n")
        if (lines.size != 6 || lines[0] != "v2" || lines[1] != scope || lines[2].isBlank()) {
            clear()
            return@synchronized null
        }
        Saved(
            session = lines[2],
            operator = lines[3],
            role = Role.parse(lines[4].ifBlank { null }),
            expiresUnix = lines[5].toLongOrNull(),
        )
    }

    /** Removes only this node's session. Other saved nodes keep their credentials. */
    fun clear() = synchronized(lock) {
        if (file.exists() && !file.delete()) throw IOException("session removal failed")
        if (temp.exists() && !temp.delete()) throw IOException("session temporary file removal failed")
    }

    companion object {
        private const val SESSION_ALIAS = "baft-operator-session-v1"
        private val lock = Any()

        fun clearAll(context: Context) = synchronized(lock) {
            val dir = File(context.applicationContext.filesDir, "session")
            if (dir.exists() && !dir.deleteRecursively()) throw IOException("session removal failed")
        }

        private fun scopeOf(profile: ServerProfile): String {
            val identity = listOf(
                "node-session-v2", profile.id, profile.host, profile.sshPort.toString(),
                profile.user, profile.hostKeyPin?.encode().orEmpty(),
            ).joinToString("") { "${it.toByteArray(Charsets.UTF_8).size}:$it" }
            return MessageDigest.getInstance("SHA-256").digest(identity.toByteArray(Charsets.UTF_8))
                .joinToString("") { byte -> (byte.toInt() and 0xff).toString(16).padStart(2, '0') }
        }
    }
}
