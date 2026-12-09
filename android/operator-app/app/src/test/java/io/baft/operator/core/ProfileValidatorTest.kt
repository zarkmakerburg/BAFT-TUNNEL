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
        token: String = "token",
        localPort: Int = 0,
    ) = ServerProfile(
        id = "id-1",
        name = name,
        host = host,
        sshPort = sshPort,
        user = user,
        hostKeyPin = pin,
        privateKeyPem = key,
        agentToken = token,
        localForwardPort = localPort,
    )

    @Test
    fun `a complete profile has no error`() {
        assertEquals(emptyList<FieldError>(), ProfileValidator.validate(profile()))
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
    fun `a missing private key is refused`() {
        assertTrue(ProfileValidator.validate(profile(key = "not a key")).any { it.field == "privateKeyPem" })
        assertTrue(ProfileValidator.validate(profile(key = "")).any { it.field == "privateKeyPem" })
    }

    @Test
    fun `an RSA PEM header is accepted`() {
        val key = "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----"
        assertEquals(emptyList<FieldError>(), ProfileValidator.validate(profile(key = key)))
    }

    @Test
    fun `an empty agent token is refused`() {
        assertTrue(ProfileValidator.validate(profile(token = "  ")).any { it.field == "agentToken" })
    }

    @Test
    fun `a negative local forward port is refused`() {
        assertTrue(ProfileValidator.validate(profile(localPort = -1)).any { it.field == "localForwardPort" })
    }
}
