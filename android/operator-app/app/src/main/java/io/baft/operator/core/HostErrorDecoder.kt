package io.baft.operator.core

import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.SerializationException
import kotlinx.serialization.descriptors.buildClassSerialDescriptor
import kotlinx.serialization.descriptors.element
import kotlinx.serialization.encoding.CompositeDecoder
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.decodeStructure
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive

internal enum class HostErrorCode(val wireName: String, val httpStatus: Int) {
    MALFORMED_BODY("malformed_body", 400),
    UNSUPPORTED_VERSION("unsupported_version", 400),
    UNAUTHENTICATED("unauthenticated", 401),
    FORBIDDEN("forbidden", 403),
    UNSUPPORTED_ROUTE("unsupported_route", 404),
    CONFLICT("conflict", 409),
    INVALID_FIELDS("invalid_fields", 422),
    RATE_LIMITED("rate_limited", 429),
}

internal data class HostApiError(val code: HostErrorCode, val retryAfterSeconds: Int?)

internal sealed interface HostErrorDecode {
    data class Decoded(val error: HostApiError) : HostErrorDecode
    data object Malformed : HostErrorDecode
    data object UnsupportedContractVersion : HostErrorDecode
}

/** Proposed v2 decoder only; a missing v2 route is not successful compatibility negotiation. */
internal object HostErrorDecoder {
    private const val MAX_BODY_BYTES = 4096
    private val json = Json {
        ignoreUnknownKeys = false
        isLenient = false
        coerceInputValues = false
    }

    fun decode(status: Int, body: String): HostErrorDecode {
        if (body.length > MAX_BODY_BYTES ||
            body.toByteArray(Charsets.UTF_8).size > MAX_BODY_BYTES ||
            body.firstOrNull { it != ' ' && it != '\t' && it != '\r' && it != '\n' } != '{'
        ) {
            return HostErrorDecode.Malformed
        }
        val wire = try {
            json.decodeFromString(WireErrorDeserializer, body)
        } catch (_: SerializationException) {
            // Do not surface parser exceptions, which may contain untrusted body fragments.
            return HostErrorDecode.Malformed
        }
        if (wire.retryAfterSeconds == 0) return HostErrorDecode.Malformed
        if (wire.version != 2) return HostErrorDecode.UnsupportedContractVersion
        val code = HostErrorCode.entries.firstOrNull {
            it.httpStatus == status && it.wireName == wire.code
        } ?: return HostErrorDecode.Malformed
        if ((code == HostErrorCode.RATE_LIMITED) != (wire.retryAfterSeconds != null)) {
            return HostErrorDecode.Malformed
        }
        return HostErrorDecode.Decoded(HostApiError(code, wire.retryAfterSeconds))
    }
}

private data class WireError(val version: Int, val code: String, val retryAfterSeconds: Int?)

/**
 * Decode the object member stream instead of first converting the object to a Map:
 * duplicate keys must not be silently normalized to the last value.
 */
private object WireErrorDeserializer : DeserializationStrategy<WireError> {
    override val descriptor = buildClassSerialDescriptor("HostV2HttpError") {
        element<JsonElement>("contract_version")
        element<JsonElement>("code")
        element<JsonElement>("retry_after_seconds", isOptional = true)
    }

    private val unsignedInteger = Regex("0|[1-9][0-9]*")

    private fun integer(value: JsonPrimitive): Int {
        if (value.isString || !unsignedInteger.matches(value.content)) {
            throw SerializationException("expected an unsigned integer")
        }
        return value.content.toIntOrNull() ?: throw SerializationException("integer out of range")
    }

    override fun deserialize(decoder: Decoder): WireError = decoder.decodeStructure(descriptor) {
        var version: Int? = null
        var code: String? = null
        var retry: Int? = null
        val seen = mutableSetOf<Int>()
        while (true) {
            val index = decodeElementIndex(descriptor)
            if (index == CompositeDecoder.DECODE_DONE) break
            if (index !in 0..2 || !seen.add(index)) {
                throw SerializationException("unknown or duplicate error field")
            }
            val value = decodeSerializableElement(descriptor, index, JsonElement.serializer())
                as? JsonPrimitive ?: throw SerializationException("expected a primitive")
            when (index) {
                0 -> version = integer(value)
                1 -> {
                    if (!value.isString) throw SerializationException("expected a string")
                    code = value.content
                }
                2 -> retry = integer(value)
            }
        }
        WireError(
            version ?: throw SerializationException("missing contract version"),
            code ?: throw SerializationException("missing code"),
            retry,
        )
    }
}
