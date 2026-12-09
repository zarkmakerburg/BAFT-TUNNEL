package io.baft.operator.ssh

import com.jcraft.jsch.HostKey
import com.jcraft.jsch.HostKeyRepository
import io.baft.operator.core.HostKeyPin
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/**
 * JSch 2.28.9 asks the repository for known host keys inside `send_kexinit()` when
 * `prefer_known_host_key_types` is on, and passes a null key type for that lookup. A non-null
 * Kotlin parameter there stopped every connection with "Parameter specified as non-null is null"
 * before the trust dialog could appear. These tests keep the nullable signature and the pin rule
 * in place.
 */
class PinnedHostKeyRepositoryTest {

    @Test
    fun `known host lookup with a null key type returns an empty list`() {
        val repository = PinnedHostKeyRepository(pin = null)

        assertArrayEquals(emptyArray<HostKey>(), repository.getHostKey("95.182.94.102", null))
        assertArrayEquals(emptyArray<HostKey>(), repository.getHostKey(null, null))
        assertArrayEquals(emptyArray<HostKey>(), repository.getHostKey("95.182.94.102", "ssh-ed25519"))
    }

    @Test
    fun `removing a host with a null key type is a no-op`() {
        val repository = PinnedHostKeyRepository(pin = null)

        repository.remove("95.182.94.102", null)
        repository.remove("95.182.94.102", null, wireKey("ssh-ed25519"))
    }

    @Test
    fun `check accepts the pinned key and rejects another key`() {
        val pinned = wireKey("ssh-ed25519")
        val repository = PinnedHostKeyRepository(HostKeyPin.Key("ssh-ed25519", pinned))

        assertEquals(HostKeyRepository.OK, repository.check("95.182.94.102", pinned))
        assertEquals(HostKeyRepository.CHANGED, repository.check("95.182.94.102", wireKey("ssh-rsa")))
        assertEquals(
            HostKeyRepository.NOT_INCLUDED,
            PinnedHostKeyRepository(pin = null).check("95.182.94.102", pinned),
        )
    }

    @Test
    fun `add refuses to learn a key at runtime`() {
        val repository = PinnedHostKeyRepository(pin = null)
        val key = HostKey("95.182.94.102", wireKey("ssh-ed25519"))

        assertThrows(UnsupportedOperationException::class.java) { repository.add(key, null) }
    }

    /** An SSH wire-format key: a 4-byte big-endian length, then the key type in ASCII. */
    private fun wireKey(keyType: String): ByteArray {
        val name = keyType.toByteArray(Charsets.US_ASCII)
        return byteArrayOf(
            (name.size shr 24 and 0xff).toByte(),
            (name.size shr 16 and 0xff).toByte(),
            (name.size shr 8 and 0xff).toByte(),
            (name.size and 0xff).toByte(),
        ) + name
    }
}
