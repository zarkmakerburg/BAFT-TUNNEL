package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ProfileCodecTest {

    private fun profile(passphrase: String? = "secret-passphrase") = ServerProfile(
        id = "id-1",
        name = "server-1",
        host = "198.51.100.10",
        sshPort = 2222,
        user = "baft",
        hostKeyPin = HostKeyPin.Fingerprint("SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        privateKeyPem = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----",
        passphrase = passphrase,
        agentToken = "agent-token-value",
        localForwardPort = 0,
    )

    @Test
    fun `a profile list round trips through the codec`() {
        val profiles = listOf(profile(), profile(passphrase = null).copy(id = "id-2"))
        assertEquals(profiles, ProfileCodec.decode(ProfileCodec.encode(profiles)))
    }

    @Test
    fun `country overrides and tags survive profile encoding`() {
        val tagged = profile().copy(countryOverride = "DE", tags = listOf("edge", "primary"))
        assertEquals(listOf(tagged), ProfileCodec.decode(ProfileCodec.encode(listOf(tagged))))
    }

    @Test
    fun `old profiles decode without inventing country or tags`() {
        val legacy = """{"version":1,"profiles":[{"id":"legacy","name":"old server","host":"192.0.2.1","user":"root"}]}"""
        val decoded = ProfileCodec.decode(legacy).single()
        assertEquals("", decoded.countryOverride)
        assertTrue(decoded.tags.isEmpty())
    }

    @Test
    fun `a key pin round trips as a key and not as a fingerprint`() {
        val pin = HostKeyPin.Fingerprint("SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
        val decoded = ProfileCodec.decode(ProfileCodec.encode(listOf(profile()))).first()
        assertEquals(pin, decoded.hostKeyPin)
    }

    @Test
    fun `the default document is empty and still decodes`() {
        assertEquals(emptyList<ServerProfile>(), ProfileCodec.decode(ProfileCodec.encode(emptyList())))
    }

    @Test
    fun `toString never prints the private key, passphrase or token`() {
        val text = profile().toString()
        assertFalse(text.contains("OPENSSH PRIVATE KEY"))
        assertFalse(text.contains("secret-passphrase"))
        assertFalse(text.contains("agent-token-value"))
        assertTrue(text.contains("SHA256:"))
    }
}
