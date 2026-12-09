package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ProfileValidatorTest {

    private val pin = HostKeyPin.Fingerprint("SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")

    private fun profile(
        name: String = "server-1",
        host: String = "198.51.100.10",
        sshPort: Int = 22,
        user: String = "root",
        key: String = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----",
        password: String? = null,
        token: String = "token",
        localPort: Int = 0,
        hostKeyPin: HostKeyPin? = pin,
    ) = ServerProfile(
        id = "id-1",
        name = name,
        host = host,
        sshPort = sshPort,
        user = user,
        hostKeyPin = hostKeyPin,
        password = password,
        privateKeyPem = key,
        agentToken = token,
        localForwardPort = localPort,
    )

    @Test
    fun `a complete profile has no error`() {
        assertEquals(emptyList<FieldError>(), ProfileValidator.validate(profile()))
    }

    @Test
    fun `a password without a key has no error`() {
        assertEquals(
            emptyList<FieldError>(),
            ProfileValidator.validate(profile(key = "", password = "correct horse")),
        )
    }

    @Test
    fun `a key and a password together have no error`() {
        assertEquals(
            emptyList<FieldError>(),
            ProfileValidator.validate(profile(password = "correct horse")),
        )
    }

    @Test
    fun `a blank name is refused`() {
        val errors = ProfileValidator.validate(profile(name = " "))
        assertTrue(errors.any { it.field == "name" })
    }

    @Test
    fun `a host with a space or a slash is refused`() {
        assertTrue(ProfileValidator.validate(profile(host = "198.51.100.10 /etc")).any { it.field == "host" })
        assertTrue(ProfileValidator.validate(profile(host = "user@host")).any { it.field == "host" })
        assertTrue(ProfileValidator.validate(profile(host = "")).any { it.field == "host" })
    }

    @Test
    fun `a port outside the range is refused`() {
        assertTrue(ProfileValidator.validate(profile(sshPort = 0)).any { it.field == "sshPort" })
        assertTrue(ProfileValidator.validate(profile(sshPort = 70000)).any { it.field == "sshPort" })
    }

    @Test
    fun `a user with shell characters is refused`() {
        assertTrue(ProfileValidator.validate(profile(user = "root; rm -rf /")).any { it.field == "user" })
        assertTrue(ProfileValidator.validate(profile(user = "")).any { it.field == "user" })
    }

    @Test
    fun `no password and no key is refused`() {
        val errors = ProfileValidator.validate(profile(key = "", password = null))
        assertTrue(errors.any { it.field == "password" })
    }

    @Test
    fun `key text that is not a key is refused`() {
        assertTrue(
            ProfileValidator.validate(profile(key = "not a key", password = null))
                .any { it.field == "privateKeyPem" },
        )
    }

    @Test
    fun `an RSA PEM header is accepted`() {
        val key = "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----"
        assertEquals(emptyList<FieldError>(), ProfileValidator.validate(profile(key = key)))
    }

    @Test
    fun `a profile without a pinned key is accepted for the first connection`() {
        assertEquals(emptyList<FieldError>(), ProfileValidator.validate(profile(hostKeyPin = null)))
    }

    @Test
    fun `an empty agent token is accepted`() {
        assertEquals(emptyList<FieldError>(), ProfileValidator.validate(profile(token = "  ")))
    }

    @Test
    fun `a negative local forward port is refused`() {
        assertTrue(ProfileValidator.validate(profile(localPort = -1)).any { it.field == "localForwardPort" })
    }
}
