package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

internal enum class OperationDisposition(val wireName: String) {
    IN_PROGRESS("in_progress"),
    TERMINAL("terminal"),
    RECONCILIATION_REQUIRED("reconciliation_required"),
}

internal enum class HostOperationState(
    val wireName: String,
    val disposition: OperationDisposition,
) {
    ACCEPTED("accepted", OperationDisposition.IN_PROGRESS),
    RUNNING("running", OperationDisposition.IN_PROGRESS),
    SUCCEEDED("succeeded", OperationDisposition.TERMINAL),
    FAILED("failed", OperationDisposition.TERMINAL),
    ABORTED("aborted", OperationDisposition.TERMINAL),
    INTERRUPTED("interrupted", OperationDisposition.RECONCILIATION_REQUIRED),
    PARTIAL("partial", OperationDisposition.RECONCILIATION_REQUIRED),
}

/** Proposed wire binding; all fields require independent validation before comparison. */
@Serializable
internal data class OperationBinding(
    @SerialName("host_id") val hostId: String,
    @SerialName("idempotency_key") val idempotencyKey: String,
    @SerialName("target_instance") val targetInstance: String,
    val command: String,
    @SerialName("body_sha256") val bodySha256: String,
    @SerialName("expected_revision") val expectedRevision: String,
)

internal enum class BindingComparison(val wireName: String) {
    SAME_REQUEST("same_request"),
    CONFLICT("conflict"),
    DIFFERENT_KEY("different_key"),
    DIFFERENT_HOST("different_host"),
}

internal object HostOperationContract {
    fun parseState(wire: String): HostOperationState? =
        HostOperationState.entries.firstOrNull { it.wireName == wire }

    fun validIdempotencyKey(key: String): Boolean =
        key.length in 8..64 && key.all {
            it in 'A'..'Z' || it in 'a'..'z' || it in '0'..'9' || it == '_' || it == '-'
        }

    /** Pure comparison of validated bindings, never permission to execute or replay. */
    fun compareBinding(existing: OperationBinding, incoming: OperationBinding): BindingComparison =
        when {
            existing.hostId != incoming.hostId -> BindingComparison.DIFFERENT_HOST
            existing.idempotencyKey != incoming.idempotencyKey -> BindingComparison.DIFFERENT_KEY
            existing == incoming -> BindingComparison.SAME_REQUEST
            else -> BindingComparison.CONFLICT
        }
}
