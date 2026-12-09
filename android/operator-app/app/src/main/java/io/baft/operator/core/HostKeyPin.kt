package io.baft.operator.core

import java.security.MessageDigest
import java.util.Base64
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerializationException
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.PrimitiveSerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder

/**
 * A host key pin.
 *
 * The app has no trust-on-first-use path and no "accept anyway" switch: a connection is only
 * attempted when the operator supplied a pin before the first connection, and an observed key that
 * does not match the pin fails the handshake.
 */
sealed class HostKeyPin {
    abstract val display: String

    /** Returns true only for the exact pinned key. There is no "unknown" branch. */
    abstract fun accepts(observedBlob: ByteArray): Boolean

    /** Encoded form stored in the encrypted profile file. Contains public material only. */
    abstract fun encode(): String

    /** Pin created from a full public key (known_hosts line or `type base64` text). */
    class Key(val keyType: String, private val blob: ByteArray) : HostKeyPin() {
        override val display: String = "$keyType ${fingerprint(blob)}"

        override fun accepts(observedBlob: ByteArray): Boolean =
            keyTypeOf(observedBlob) == keyType && MessageDigest.isEqual(blob, observedBlob)

        override fun encode(): String = "$keyType ${Base64.getEncoder().encodeToString(blob)}"

        override fun equals(other: Any?): Boolean =
            other is Key && other.keyType == keyType && other.blob.contentEquals(blob)

        override fun hashCode(): Int = 31 * keyType.hashCode() + blob.contentHashCode()

        override fun toString(): String = "HostKeyPin.Key($display)"
    }

    /** Pin created from an `SHA256:...` fingerprint alone. */
    class Fingerprint(val sha256: String) : HostKeyPin() {
        private val normalized: String = normalizeFingerprint(sha256)

        override val display: String get() = normalized

        override fun accepts(observedBlob: ByteArray): Boolean = MessageDigest.isEqual(
            normalized.toByteArray(Charsets.US_ASCII),
            fingerprint(observedBlob).toByteArray(Charsets.US_ASCII),
        )

        override fun encode(): String = normalized

        override fun equals(other: Any?): Boolean =
            other is Fingerprint && other.normalized == normalized

        override fun hashCode(): Int = normalized.hashCode()

        override fun toString(): String = "HostKeyPin.Fingerprint($normalized)"
    }

    companion object {
        val KEY_TYPES: Set<String> = setOf(
            "ssh-ed25519",
            "ssh-rsa",
            "ecdsa-sha2-nistp256",
            "ecdsa-sha2-nistp384",
            "ecdsa-sha2-nistp521",
        )

        /** OpenSSH style: `SHA256:` plus unpadded base64 of the SHA-256 of the wire-format key. */
        fun fingerprint(blob: ByteArray): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(blob)
            return "SHA256:" + Base64.getEncoder().withoutPadding().encodeToString(digest)
        }

        /**
         * Reads the SSH wire-format key type: a 4-byte big-endian length followed by ASCII.
         * Returns null when the blob is not a well-formed wire key.
         */
        fun keyTypeOf(blob: ByteArray): String? {
            if (blob.size < 5) return null
            val length = ((blob[0].toInt() and 0xff) shl 24) or
                ((blob[1].toInt() and 0xff) shl 16) or
                ((blob[2].toInt() and 0xff) shl 8) or
                (blob[3].toInt() and 0xff)
            if (length <= 0 || length > 64 || 4 + length > blob.size) return null
            val text = String(blob, 4, length, Charsets.US_ASCII)
            if (text.any { it.code < 0x21 || it.code > 0x7e }) return null
            return text
        }

        private fun normalizeFingerprint(text: String): String {
            val trimmed = text.trim().removePrefix("SHA256:").removePrefix("sha256:")
            return "SHA256:" + trimmed.trimEnd('=')
        }

        /**
         * Parses a pin from a known_hosts line, a `type base64` pair, or a `SHA256:` fingerprint.
         * Returns null for anything else, including a bare host name.
         */
        fun parse(text: String): HostKeyPin? {
            val trimmed = text.trim()
            if (trimmed.isEmpty()) return null
            if (trimmed.startsWith("SHA256:", ignoreCase = true)) {
                val body = trimmed.substringAfter(':').trimEnd('=')
                if (body.isEmpty() || !body.all { it.isBase64Char() }) return null
                return Fingerprint("SHA256:$body")
            }
            val tokens = trimmed.split(Regex("\\s+"))
            val typeIndex = tokens.indexOfFirst { it in KEY_TYPES }
            if (typeIndex < 0 || typeIndex + 1 >= tokens.size) return null
            val blob = try {
                Base64.getDecoder().decode(tokens[typeIndex + 1])
            } catch (_: IllegalArgumentException) {
                return null
            }
            if (keyTypeOf(blob) != tokens[typeIndex]) return null
            return Key(tokens[typeIndex], blob)
        }

        private fun Char.isBase64Char(): Boolean =
            this in 'A'..'Z' || this in 'a'..'z' || this in '0'..'9' || this == '+' || this == '/' || this == '-'
    }
}

object HostKeyPinSerializer : KSerializer<HostKeyPin> {
    override val descriptor = PrimitiveSerialDescriptor("HostKeyPin", PrimitiveKind.STRING)

    override fun serialize(encoder: Encoder, value: HostKeyPin) {
        encoder.encodeString(value.encode())
    }

    override fun deserialize(decoder: Decoder): HostKeyPin =
        HostKeyPin.parse(decoder.decodeString())
            ?: throw SerializationException("stored host key pin is not a key or a fingerprint")
}
