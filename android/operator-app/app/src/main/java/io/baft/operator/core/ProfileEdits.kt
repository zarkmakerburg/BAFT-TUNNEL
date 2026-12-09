package io.baft.operator.core

/**
 * Keeps the in-memory profile list equal to what is on disk.
 *
 * A caller builds the list it wants, then [commit] writes it. When the write fails the caller gets
 * `null` and must keep the old list, so a failed write never leaves the screen showing a profile
 * that the file does not hold.
 */
object ProfileEdits {

    fun upsert(profiles: List<ServerProfile>, profile: ServerProfile): List<ServerProfile> =
        if (profiles.any { it.id == profile.id }) {
            profiles.map { if (it.id == profile.id) profile else it }
        } else {
            profiles + profile
        }

    fun remove(profiles: List<ServerProfile>, id: String): List<ServerProfile> =
        profiles.filterNot { it.id == id }

    /**
     * Writes [next] with [persist]. Returns [next] on success and `null` on failure.
     */
    fun commit(
        next: List<ServerProfile>,
        persist: (List<ServerProfile>) -> Unit,
    ): List<ServerProfile>? =
        try {
            persist(next)
            next
        } catch (error: Exception) {
            null
        }
}
