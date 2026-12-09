package io.baft.operator.data

import android.content.Context
import io.baft.operator.core.ProfileCodec
import io.baft.operator.core.ServerProfile
import java.io.File
import java.io.IOException

/**
 * Stores all profiles in one file, sealed by [KeystoreCipher]. The file lives in the app's private
 * directory and backups are disabled in the manifest, so it never leaves the device unsealed.
 */
class ProfileRepository(
    context: Context,
    private val cipher: KeystoreCipher = KeystoreCipher(),
) {
    private val file = File(context.filesDir, FILE_NAME)

    @Synchronized
    fun load(): List<ServerProfile> {
        if (!file.exists()) return emptyList()
        val plain = cipher.open(file.readBytes())
        return ProfileCodec.decode(String(plain, Charsets.UTF_8))
    }

    @Synchronized
    fun save(profiles: List<ServerProfile>) {
        val tmp = File(file.parentFile, "$FILE_NAME.tmp")
        tmp.writeBytes(cipher.seal(ProfileCodec.encode(profiles).toByteArray(Charsets.UTF_8)))
        if (!tmp.renameTo(file)) {
            tmp.delete()
            throw IOException("could not replace the profile file")
        }
    }

    @Synchronized
    fun deleteAll() {
        if (file.exists() && !file.delete()) throw IOException("could not delete the profile file")
    }

    private companion object {
        const val FILE_NAME = "profiles.sealed"
    }
}
