package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class HostEngineInventoryTest {
    @Serializable
    private data class Corpus(
        @SerialName("contract_version") val version: Int,
        val availability: String,
        val cases: List<Case>,
    )

    @Serializable
    private data class Case(
        val id: String,
        @SerialName("http_status") val status: Int,
        @SerialName("expected_host_id") val expectedHostId: String,
        val body: String,
        val expected: Projection?,
    )

    @Serializable
    private data class Projection(
        @SerialName("host_id") val hostId: String,
        @SerialName("observed_unix") val observedUnix: Long,
        val platform: String,
        @SerialName("tcp_tls") val tcpTls: String,
        @SerialName("noise_tcp") val noiseTcp: String,
        val baft: String,
        val version: String?,
        @SerialName("artifact_sha256") val artifactSha256: String?,
    )

    private fun fixtures(): List<Case> {
        val stream = requireNotNull(javaClass.classLoader?.getResourceAsStream(
            "host-v2/engine-inventory-cases.json",
        ))
        val corpus = Json.decodeFromString<Corpus>(stream.bufferedReader().use { it.readText() })
        assertEquals(2, corpus.version)
        assertEquals("proposed", corpus.availability)
        assertEquals(80, corpus.cases.size)
        assertEquals(corpus.cases.size, corpus.cases.distinctBy { it.id }.size)
        return corpus.cases
    }

    @Test
    fun sharedInventoryPreservesHostInstallationAndPin() {
        for (case in fixtures()) {
            val actual = HostEngineInventoryDecoder.decode(
                case.status, case.body, case.expectedHostId,
            )?.let { report ->
                Projection(
                    report.hostId, report.observedUnix, report.platform.wireName,
                    report.tcpTls.wireName, report.noiseTcp.wireName, report.baft.state.wireName,
                    report.baft.version, report.baft.artifactSha256,
                )
            }
            assertEquals(case.id, case.expected, actual)
        }
    }

    @Test
    fun validInventoryAtByteLimitOnly() {
        val case = fixtures().single { it.id == "bundled-with-absent-baft" }
        val body = case.body.padEnd(4096)
        assertNotNull(HostEngineInventoryDecoder.decode(200, body, case.expectedHostId))
        assertNull(HostEngineInventoryDecoder.decode(200, body + " ", case.expectedHostId))
    }
}
