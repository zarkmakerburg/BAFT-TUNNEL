package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HostContractTest {
    @Serializable
    private data class Corpus(
        @SerialName("contract_version") val contractVersion: Int,
        val cases: List<Case>,
    )

    @Serializable
    private data class Case(
        val id: String,
        @SerialName("http_status") val httpStatus: Int,
        val body: String,
        val expected: String,
        @SerialName("expected_retry_after_seconds") val expectedRetryAfterSeconds: Int?,
    )

    @Test
    fun sharedHttpErrorCorpusMatches() {
        val text = requireNotNull(javaClass.classLoader?.getResourceAsStream(
            "host-v2/http-error-cases.json",
        )) { "shared host-v2 fixture missing" }.bufferedReader().use { it.readText() }
        val corpus = Json.decodeFromString<Corpus>(text)
        assertEquals(2, corpus.contractVersion)
        assertTrue(corpus.cases.isNotEmpty())
        val ids = mutableSetOf<String>()
        for (case in corpus.cases) {
            assertTrue("duplicate case ${case.id}", ids.add(case.id))
            val (outcome, retry) = when (val decoded = HostErrorDecoder.decode(case.httpStatus, case.body)) {
                is HostErrorDecode.Decoded -> decoded.error.code.wireName to decoded.error.retryAfterSeconds
                HostErrorDecode.Malformed -> "malformed" to null
                HostErrorDecode.UnsupportedContractVersion -> "unsupported_contract_version" to null
            }
            assertEquals(case.id, case.expected, outcome)
            assertEquals(case.id, case.expectedRetryAfterSeconds, retry)
        }
    }
}
