package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Test

class HostOperationContractTest {
    @Serializable
    private data class Corpus(
        @SerialName("contract_version") val version: Int,
        val availability: String,
        @SerialName("state_cases") val stateCases: List<StateCase>,
        @SerialName("key_cases") val keyCases: List<KeyCase>,
        @SerialName("binding_cases") val bindingCases: List<BindingCase>,
    )

    @Serializable
    private data class StateCase(val wire: String, val expected: String)

    @Serializable
    private data class KeyCase(val id: String, val key: String, val valid: Boolean)

    @Serializable
    private data class BindingCase(
        val id: String,
        val existing: OperationBinding,
        val incoming: OperationBinding,
        val expected: String,
    )

    private fun corpus(): Corpus {
        val stream = requireNotNull(javaClass.classLoader?.getResourceAsStream(
            "host-v2/operation-cases.json",
        )) { "shared host operation fixture missing" }
        val corpus = Json.decodeFromString<Corpus>(stream.bufferedReader().use { it.readText() })
        assertEquals(2, corpus.version)
        assertEquals("proposed", corpus.availability)
        return corpus
    }

    @Test
    fun operationStatesDistinguishReconciliationFromTerminalOutcomes() {
        val cases = corpus().stateCases
        assertEquals(12, cases.size)
        for (case in cases) {
            val actual = HostOperationContract.parseState(case.wire)?.disposition?.wireName ?: "invalid"
            assertEquals(case.wire, case.expected, actual)
        }
    }

    @Test
    fun idempotencyKeyGrammarIsBounded() {
        val cases = corpus().keyCases
        assertEquals(10, cases.size)
        for (case in cases) {
            assertEquals(case.id, case.valid, HostOperationContract.validIdempotencyKey(case.key))
        }
    }

    @Test
    fun immutableBindingConflictsDoNotReplayAsSuccess() {
        val cases = corpus().bindingCases
        assertEquals(7, cases.size)
        for (case in cases) {
            assertEquals(
                case.id,
                case.expected,
                HostOperationContract.compareBinding(case.existing, case.incoming).wireName,
            )
        }
    }
}
