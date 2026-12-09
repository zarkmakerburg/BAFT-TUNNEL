package io.baft.operator

import androidx.test.ext.junit.runners.AndroidJUnit4
import io.baft.operator.data.KeystoreCipher
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Gate A2 input: the profile cipher against the real Android Keystore. This test cannot run on the
 * JVM, so it is evidence only when it runs on an emulator and on a real device.
 */
@RunWith(AndroidJUnit4::class)
class KeystoreCipherInstrumentedTest {

    @Test
    fun sealAndOpenRoundTripThroughTheAndroidKeystore() {
        val cipher = KeystoreCipher(alias = "baft-operator-test-${System.nanoTime()}")
        val plain = "agent-token-and-key-material".toByteArray(Charsets.UTF_8)

        val sealed = cipher.seal(plain)

        assertFalse("the sealed bytes must not equal the plaintext", sealed.contentEquals(plain))
        assertArrayEquals(plain, cipher.open(sealed))
    }
}
