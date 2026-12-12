package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Test

class HostOperationReceiptTest {
    @Serializable
    private data class Corpus(
        @SerialName("contract_version") val version: Int,
        val availability: String,
        val cases: List<Case>,
    )

    @Serializable
    private data class Case(
        val id: String,
        @SerialName("http_status") val httpStatus: Int,
        val mode: String,
        val expectation: ReceiptExpectation,
        val body: String,
        val expected: Projection?,
    )

    @Serializable
    private data class Projection(
        @SerialName("operation_id") val operationId: String,
        val state: String,
        val stage: String,
        @SerialName("accepted_unix") val acceptedUnix: Long,
        @SerialName("updated_unix") val updatedUnix: Long,
        @SerialName("resource_kind") val resourceKind: String?,
    )

    @Test
    fun sharedReceiptCorpusPreservesIdentityAndOutcome() {
        val stream = requireNotNull(javaClass.classLoader?.getResourceAsStream(
            "host-v2/receipt-cases.json",
        )) { "shared host receipt fixture missing" }
        val corpus = Json.decodeFromString<Corpus>(stream.bufferedReader().use { it.readText() })
        assertEquals(2, corpus.version)
        assertEquals("proposed", corpus.availability)
        assertEquals(95, corpus.cases.size)
        for (case in corpus.cases) {
            val actual = HostOperationReceiptDecoder.decode(
                case.httpStatus,
                case.mode,
                case.body,
                case.expectation,
            )?.let { receipt ->
                Projection(
                    receipt.operationId,
                    receipt.state.wireName,
                    receipt.stage.wireName,
                    receipt.acceptedUnix,
                    receipt.updatedUnix,
                    receipt.resourceReceipt?.kind?.wireName,
                )
            }
            assertEquals(case.id, case.expected, actual)
        }
    }
}
