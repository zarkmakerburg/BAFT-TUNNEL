package io.baft.operator.core

import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.builtins.nullable
import kotlinx.serialization.descriptors.buildClassSerialDescriptor
import kotlinx.serialization.encoding.CompositeDecoder
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.encoding.decodeStructure
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

@Serializable
internal data class ReceiptExpectation(
    @SerialName("operation_id") val operationId: String?,
    @SerialName("workflow_id") val workflowId: String,
    val binding: OperationBinding,
)

internal enum class ReceiptStage(val wireName: String) {
    ACCEPTED("accepted"),
    PREFLIGHT("preflight"),
    STAGE_RESOURCES("stage_resources"),
    APPLY("apply"),
    VERIFY("verify"),
    RECORD_OUTCOME("record_outcome"),
    RECONCILE("reconcile"),
}

internal enum class ReceiptEvidence(val wireName: String) {
    PREFLIGHT_CHECKED("preflight_checked"),
    RESOURCE_OBSERVED("resource_observed"),
    ROLLBACK_OBSERVED("rollback_observed"),
}

internal enum class ReceiptRecoveryAction(val wireName: String) {
    REFRESH("refresh"),
    INSPECT("inspect"),
    RESUME("resume"),
    ABORT("abort"),
}

internal enum class ReceiptResourceKind(val wireName: String) {
    STAGED("staged"),
    CONFIGURED("configured"),
}

internal data class OperationResourceReceipt(
    val targetInstance: String,
    val kind: ReceiptResourceKind,
    val observedRevision: String,
    val resourceSha256: String,
)

internal data class HostOperationReceipt(
    val operationId: String,
    val workflowId: String,
    val binding: OperationBinding,
    val state: HostOperationState,
    val stage: ReceiptStage,
    val acceptedUnix: Long,
    val updatedUnix: Long,
    val evidence: List<ReceiptEvidence>,
    val recoveryActions: List<ReceiptRecoveryAction>,
    val resourceReceipt: OperationResourceReceipt?,
)

/**
 * Proposed v2 receipt decoder, not a live client or authorization mechanism.
 * Invalid/unbound receipts return null; never infer a successful operation.
 */
internal object HostOperationReceiptDecoder {
    private const val MAX_BODY_BYTES = 8192
    private val json = Json {
        ignoreUnknownKeys = false
        isLenient = false
        coerceInputValues = false
    }

    private val bindingReader = ReceiptObjectReader(
        "HostV2ReceiptBinding",
        listOf("host_id", "idempotency_key", "target_instance", "command", "body_sha256", "expected_revision"),
    )
    private val resourceReader = ReceiptObjectReader(
        "HostV2ReceiptResource",
        listOf("target_instance", "kind", "observed_revision", "resource_sha256"),
    )
    private val receiptReader = ReceiptObjectReader(
        "HostV2Receipt",
        listOf(
            "contract_version", "operation_id", "workflow_id", "binding", "state",
            "stage", "accepted_unix", "updated_unix", "evidence", "recovery_actions", "resource_receipt",
        ),
        mapOf("binding" to bindingReader, "resource_receipt" to resourceReader),
        setOf("resource_receipt"),
    )

    private val identifierPattern = Regex("[A-Za-z0-9_.:-]{1,128}")
    private val digestPattern = Regex("[0-9a-f]{64}")
    private val integerPattern = Regex("0|[1-9][0-9]*")

    fun decode(
        status: Int,
        mode: String,
        body: String,
        expectation: ReceiptExpectation,
    ): HostOperationReceipt? {
        if (body.length > MAX_BODY_BYTES || body.toByteArray(Charsets.UTF_8).size > MAX_BODY_BYTES ||
            body.firstOrNull { it != ' ' && it != '\t' && it != '\r' && it != '\n' } != '{'
        ) {
            return null
        }
        // Never expose parsing errors or untrusted receipt fragments.
        return try {
            decodeWire(status, mode, json.decodeFromString(receiptReader, body), expectation)
        } catch (_: SerializationException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    private fun decodeWire(
        status: Int,
        mode: String,
        wire: JsonObject,
        expectation: ReceiptExpectation,
    ): HostOperationReceipt? {
        if (wire.integer("contract_version") != 2L) return null
        val operationId = wire.text("operation_id")
        val workflowId = wire.text("workflow_id")
        val source = wire["binding"] as? JsonObject ?: return null
        val binding = OperationBinding(
            hostId = source.text("host_id"),
            idempotencyKey = source.text("idempotency_key"),
            targetInstance = source.text("target_instance"),
            command = source.text("command"),
            bodySha256 = source.text("body_sha256"),
            expectedRevision = source.text("expected_revision"),
        )
        if (!identifierPattern.matches(operationId) ||
            !identifierPattern.matches(workflowId) || workflowId != expectation.workflowId ||
            (expectation.operationId != null && expectation.operationId != operationId) ||
            binding != expectation.binding ||
            !identifierPattern.matches(binding.hostId) ||
            !identifierPattern.matches(binding.targetInstance) ||
            !identifierPattern.matches(binding.expectedRevision) ||
            !HostOperationContract.validIdempotencyKey(binding.idempotencyKey) ||
            !digestPattern.matches(binding.bodySha256)
        ) {
            return null
        }
        val expectedKind = when (binding.command) {
            "tunnel.prepare" -> ReceiptResourceKind.STAGED
            "tunnel.commit" -> ReceiptResourceKind.CONFIGURED
            else -> return null
        }
        val state = HostOperationContract.parseState(wire.text("state")) ?: return null
        val stage = ReceiptStage.entries.firstOrNull { it.wireName == wire.text("stage") } ?: return null
        val acceptedUnix = wire.integer("accepted_unix")
        val updatedUnix = wire.integer("updated_unix")
        if (updatedUnix < acceptedUnix) return null
        val validStatus = when (mode) {
            "read" -> status == 200 && expectation.operationId != null
            "mutation" -> when (status) {
                202 -> state.disposition == OperationDisposition.IN_PROGRESS
                200 -> state.disposition == OperationDisposition.TERMINAL
                else -> false
            }
            else -> false
        }
        if (!validStatus) return null

        val evidence = wire.tags("evidence").map { tag ->
            ReceiptEvidence.entries.firstOrNull { it.wireName == tag } ?: return null
        }
        val recoveryActions = wire.tags("recovery_actions").map { tag ->
            ReceiptRecoveryAction.entries.firstOrNull { it.wireName == tag } ?: return null
        }
        val resource = when (val value = wire["resource_receipt"]) {
            JsonNull -> null
            is JsonObject -> {
                val kind = ReceiptResourceKind.entries.firstOrNull {
                    it.wireName == value.text("kind")
                } ?: return null
                val result = OperationResourceReceipt(
                    value.text("target_instance"),
                    kind,
                    value.text("observed_revision"),
                    value.text("resource_sha256"),
                )
                if (result.targetInstance != binding.targetInstance ||
                    !identifierPattern.matches(result.observedRevision) ||
                    !digestPattern.matches(result.resourceSha256)
                ) {
                    return null
                }
                result
            }
            else -> return null
        }
        if (state == HostOperationState.SUCCEEDED && resource?.kind != expectedKind) return null
        return HostOperationReceipt(
            operationId, workflowId, binding, state, stage, acceptedUnix, updatedUnix,
            evidence, recoveryActions, resource,
        )
    }

    private fun JsonElement?.strictString(): String {
        val primitive = this as? JsonPrimitive ?: throw SerializationException("expected string")
        if (!primitive.isString) throw SerializationException("expected string")
        return primitive.content
    }

    private fun JsonObject.text(name: String): String = this[name].strictString()

    private fun JsonObject.integer(name: String): Long {
        val primitive = this[name] as? JsonPrimitive ?: throw SerializationException("expected integer")
        if (primitive.isString || !integerPattern.matches(primitive.content)) {
            throw SerializationException("expected nonnegative integer")
        }
        return primitive.content.toLongOrNull() ?: throw SerializationException("integer out of range")
    }

    private fun JsonObject.tags(name: String): List<String> {
        val array = this[name] as? JsonArray ?: throw SerializationException("expected array")
        val tags = array.map { it.strictString() }
        if (tags.toSet().size != tags.size) throw SerializationException("duplicate tag")
        return tags
    }
}

/**
 * Read member streams rather than normalized JSON maps. Apply the same strict
 * object reader to every nested object; scalar/list members are type-checked later.
 * Every declared field is required, including an explicitly nullable child.
 */
private class ReceiptObjectReader(
    name: String,
    private val fields: List<String>,
    private val nested: Map<String, KSerializer<JsonObject>> = emptyMap(),
    private val nullableNested: Set<String> = emptySet(),
) : KSerializer<JsonObject> {
    override val descriptor = buildClassSerialDescriptor(name) {
        for (field in fields) {
            val child = nested[field]
            val childDescriptor = when {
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
            if (index !in fields.indices) throw SerializationException("unknown receipt field")
            val field = fields[index]
            if (values.containsKey(field)) throw SerializationException("duplicate receipt field")
            val child = nested[field]
            val value = when {
                child == null -> decodeSerializableElement(descriptor, index, JsonElement.serializer())
                field in nullableNested -> decodeSerializableElement(descriptor, index, child.nullable) ?: JsonNull
                else -> decodeSerializableElement(descriptor, index, child)
            }
            values[field] = value
        }
        if (values.size != fields.size) throw SerializationException("missing receipt field")
        JsonObject(values)
    }

    override fun serialize(encoder: Encoder, value: JsonObject) {
        throw SerializationException("receipt object reader is decode only")
    }
}
