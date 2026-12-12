package io.baft.operator.core

import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerializationException
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.nullable
import kotlinx.serialization.descriptors.buildClassSerialDescriptor
import kotlinx.serialization.encoding.CompositeDecoder
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.encoding.decodeStructure
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

internal object HostWire {
    val identifierPattern = Regex("[A-Za-z0-9_.:-]{1,128}")
    val digestPattern = Regex("[0-9a-f]{64}")
    private val integerPattern = Regex("0|[1-9][0-9]*")

    fun JsonElement?.strictString(): String {
        val primitive = this as? JsonPrimitive ?: throw SerializationException("expected string")
        if (!primitive.isString) throw SerializationException("expected string")
        return primitive.content
    }

    fun JsonObject.text(name: String): String = this[name].strictString()

    fun JsonObject.integer(name: String): Long {
        val primitive = this[name] as? JsonPrimitive ?: throw SerializationException("expected integer")
        if (primitive.isString || !integerPattern.matches(primitive.content)) {
            throw SerializationException("expected nonnegative integer")
        }
        return primitive.content.toLongOrNull() ?: throw SerializationException("integer out of range")
    }
}

/**
 * Read member streams rather than normalized JSON maps. Apply the same strict
 * object reader to nested objects, including those in lists. Scalar members and
 * lists of scalars are type-checked by the individual decoders.
 * Every declared field is required, including an explicitly nullable child.
 */
internal class HostV2ObjectReader(
    name: String,
    private val fields: List<String>,
    private val nested: Map<String, KSerializer<JsonObject>> = emptyMap(),
    private val nullableNested: Set<String> = emptySet(),
    objectLists: Map<String, KSerializer<JsonObject>> = emptyMap(),
) : KSerializer<JsonObject> {
    private val lists = objectLists.mapValues { ListSerializer(it.value) }

    override val descriptor = buildClassSerialDescriptor(name) {
        for (field in fields) {
            val child = nested[field]
            val childDescriptor = when {
                field in lists -> lists.getValue(field).descriptor
                child == null -> JsonElement.serializer().descriptor
                field in nullableNested -> child.nullable.descriptor
                else -> child.descriptor
            }
            element(field, childDescriptor)
        }
    }

    override fun deserialize(decoder: Decoder): JsonObject = decoder.decodeStructure(descriptor) {
        val values = linkedMapOf<String, JsonElement>()
        while (true) {
            val index = decodeElementIndex(descriptor)
            if (index == CompositeDecoder.DECODE_DONE) break
            if (index !in fields.indices) throw SerializationException("unknown host-v2 field")
            val field = fields[index]
            if (values.containsKey(field)) throw SerializationException("duplicate host-v2 field")
            val child = nested[field]
            val list = lists[field]
            val value = when {
                list != null -> JsonArray(decodeSerializableElement(descriptor, index, list))
                child == null -> decodeSerializableElement(descriptor, index, JsonElement.serializer())
                field in nullableNested -> decodeSerializableElement(descriptor, index, child.nullable) ?: JsonNull
                else -> decodeSerializableElement(descriptor, index, child)
            }
            values[field] = value
        }
        if (values.size != fields.size) throw SerializationException("missing host-v2 field")
        JsonObject(values)
    }

    override fun serialize(encoder: Encoder, value: JsonObject) {
        throw SerializationException("host-v2 object reader is decode only")
    }
}
