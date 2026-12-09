package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RedactionTest {

    @Test
    fun `a private key line is replaced as a whole`() {
        val line = "-----BEGIN OPENSSH PRIVATE KEY-----"
        assertFalse(Redaction.line(line).contains("OPENSSH"))
        assertEquals("[redacted: private key material]", Redaction.line(line))
    }

    @Test
    fun `a password assignment is masked`() {
        val redacted = Redaction.line("login password=hunter2 done")
        assertFalse(redacted.contains("hunter2"))
        assertTrue(redacted.contains("password=***"))
    }

    @Test
    fun `a bearer token is masked`() {
        val redacted = Redaction.line("Authorization: Bearer abcdef123456")
        assertFalse(redacted.contains("abcdef123456"))
        assertTrue(redacted.contains("***"))
    }

    @Test
    fun `a normal line is unchanged`() {
        val line = "SSH session established; host key ssh-ed25519 SHA256:abc"
        assertEquals(line, Redaction.line(line))
    }
}
