package io.baft.operator.core

import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.util.Base64
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HostKeyPinTest {

    private fun wireKey(type: String, payload: ByteArray): ByteArray {
        val buffer = ByteArrayOutputStream()
        val out = DataOutputStream(buffer)
        val name = type.toByteArray(Charsets.US_ASCII)
        out.writeInt(name.size)
        out.write(name)
        out.write(payload)
        out.flush()
        return buffer.toByteArray()
    }

    private val ed25519 = wireKey("ssh-ed25519", ByteArray(32) { it.toByte() })
    private val rsa = wireKey("ssh-rsa", ByteArray(64) { (it * 3).toByte() })

    @Test
    fun `wire type is read from the blob`() {
        assertEquals("ssh-ed25519", HostKeyPin.keyTypeOf(ed25519))
        assertEquals("ssh-rsa", HostKeyPin.keyTypeOf(rsa))
        assertNull(HostKeyPin.keyTypeOf(ByteArray(0)))
        assertNull(HostKeyPin.keyTypeOf(byteArrayOf(0, 0, 0, 50, 1, 2, 3)))
    }

    @Test
    fun `a known_hosts line with a bracket host and port is parsed`() {
        val line = "[203.0.113.7]:2222 ssh-ed25519 ${Base64.getEncoder().encodeToString(ed25519)} alice@laptop"
        val pin = HostKeyPin.parse(line)
        assertTrue(pin is HostKeyPin.Key)
        assertEquals("ssh-ed25519", (pin as HostKeyPin.Key).keyType)
        assertTrue(pin.accepts(ed25519))
        assertFalse(pin.accepts(rsa))
    }

    @Test
    fun `a type and base64 pair without a host is parsed`() {
        val pin = HostKeyPin.parse("ssh-rsa ${Base64.getEncoder().encodeToString(rsa)}")
        assertNotNull(pin)
        assertTrue(pin!!.accepts(rsa))
    }

    @Test
    fun `a key of another type with the same payload is refused`() {
        val pin = HostKeyPin.Key("ssh-ed25519", ed25519)
        val relabelled = wireKey("ssh-rsa", ed25519.copyOfRange(15, ed25519.size))
        assertFalse(pin.accepts(relabelled))
    }

    @Test
    fun `a fingerprint pin accepts exactly the pinned key`() {
        val fingerprint = HostKeyPin.fingerprint(ed25519)
        assertTrue(fingerprint.startsWith("SHA256:"))
        assertFalse(fingerprint.contains('='))
        val pin = HostKeyPin.parse(fingerprint)
        assertTrue(pin is HostKeyPin.Fingerprint)
        assertTrue(pin!!.accepts(ed25519))
        assertFalse(pin.accepts(rsa))
    }

    @Test
    fun `a fingerprint with padding still matches`() {
        val pin = HostKeyPin.parse(HostKeyPin.fingerprint(ed25519) + "==")
        assertNotNull(pin)
        assertTrue(pin!!.accepts(ed25519))
    }

    @Test
    fun `a bare host name, a comment and a truncated blob are refused`() {
        assertNull(HostKeyPin.parse("203.0.113.7"))
        assertNull(HostKeyPin.parse("203.0.113.7 ssh-ed25519"))
        assertNull(HostKeyPin.parse("ssh-ed25519 not-base64!!"))
        assertNull(HostKeyPin.parse(""))
    }

    @Test
    fun `a blob whose declared type does not match the text is refused`() {
        val base64 = Base64.getEncoder().encodeToString(ed25519)
        assertNull(HostKeyPin.parse("ssh-rsa $base64"))
    }

    @Test
    fun `the encoded form can be parsed back to the same pin`() {
        val pin = HostKeyPin.Key("ssh-ed25519", ed25519)
        val roundTrip = HostKeyPin.parse(pin.encode())
        assertEquals(pin, roundTrip)
        assertEquals(pin.display, roundTrip!!.display)
    }
}
