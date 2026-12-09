package io.baft.operator.data

import android.content.Context
import io.baft.operator.core.Role
import java.io.File

/**
 * Holds the operator session secret, sealed with an Android Keystore key, in the app's private
 * directory. The password is never stored: only the session the Agent issued, plus the operator
 * name, the role and the expiry the Agent published, so the app can say who it is after a restart.
 *
 * A session file that cannot be opened is deleted and reported as "no session": a corrupted secret
 * is never half-used, and the app asks the operator to sign in again.
 */
class SessionStore(
    context: Context,
    private val cipher: KeystoreCipher = KeystoreCipher(SESSION_ALIAS),
) {
    private val dir = File(context.applicationContext.filesDir, "session")
    private val file = File(dir, "operator.session")

    data class Saved(
        val session: String,
        val operator: String,
        val role: Role?,
        val expiresUnix: Long?,
    )

    fun save(session: String, operator: String, role: Role?, expiresUnix: Long?) {
        val body = listOf(
            "v1",
            session,
            operator.replace('\n', ' '),
            role?.wire.orEmpty(),
            expiresUnix?.toString().orEmpty(),
        ).joinToString("\n")
        dir.mkdirs()
        val temp = File(dir, "operator.session.tmp")
        temp.writeBytes(cipher.seal(body.toByteArray(Charsets.UTF_8)))
        if (!temp.renameTo(file)) {
            file.delete()
            temp.renameTo(file)
        }
    }

    fun load(): Saved? {
        if (!file.isFile) return null
        val text = try {
            String(cipher.open(file.readBytes()), Charsets.UTF_8)
        } catch (_: Exception) {
            clear()
            return null
        }
        val lines = text.split("\n")
        if (lines.size < 5 || lines[0] != "v1" || lines[1].isBlank()) {
            clear()
            return null
        }
        return Saved(
            session = lines[1],
            operator = lines[2],
            role = Role.parse(lines[3].ifBlank { null }),
            expiresUnix = lines[4].toLongOrNull(),
        )
    }

    fun clear() {
        file.delete()
        File(dir, "operator.session.tmp").delete()
    }

    private companion object {
        const val SESSION_ALIAS = "baft-operator-session-v1"
    }
}
