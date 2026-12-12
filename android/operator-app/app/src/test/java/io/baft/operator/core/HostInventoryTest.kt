package io.baft.operator.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class HostInventoryTest {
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
        val accepted: Boolean,
    )

    private val cases by lazy {
        val stream = requireNotNull(javaClass.classLoader?.getResourceAsStream("host-v2/host-inventory-cases.json"))
        val corpus = Json.decodeFromString<Corpus>(stream.bufferedReader().use { it.readText() })
        assertEquals(2, corpus.version)
        assertEquals("proposed", corpus.availability)
        assertEquals(100, corpus.cases.size)
        assertEquals(100, corpus.cases.distinctBy { it.id }.size)
        corpus.cases
    }

    private val context = HostInventoryContext("profile-1", "node:a1", 7)
    private fun read(body: String) = HostInventoryDecoder.decode(200, body, context, context)

    @Test
    fun sharedInventoryCorpusPreservesAcceptedHostAndInstanceFacts() {
        for (case in cases) {
            val request = context.copy(hostId = case.expectedHostId)
            val report = HostInventoryDecoder.decode(case.status, case.body, request, request)
            assertEquals(case.id, case.accepted, report != null)
            if (report == null) continue
            val wire = Json.parseToJsonElement(case.body).jsonObject
            val engineKeys = setOf("contract_version", "host_id", "observed_unix", "platform", "engines")
            val engines = JsonObject(wire.filterKeys { it in engineKeys })
            assertEquals(case.id, HostEngineInventoryDecoder.decode(200, engines.toString(), request.hostId), report.engineInventory)
            assertEquals(wire.getValue("agent_version"), JsonPrimitive(report.agentVersion))
            val metadata = wire.getValue("metadata").jsonObject
            assertEquals(metadata.getValue("display_name"), JsonPrimitive(report.metadata.displayName))
            assertEquals(metadata.getValue("revision"), JsonPrimitive(report.metadata.revision))
            assertEquals(metadata.getValue("country_override").jsonPrimitive.contentOrNull, report.metadata.countryOverride)
            assertEquals(wire.getValue("total"), JsonPrimitive(report.total))
            assertEquals(wire.getValue("capabilities").jsonArray.map { it.jsonPrimitive.content }, report.capabilities)
            val rows = wire.getValue("instances").jsonArray
            assertEquals(rows.size, report.instances.size)
            for ((index, instance) in report.instances.withIndex()) {
                val row = rows[index].jsonObject
                assertEquals(row.getValue("instance"), JsonPrimitive(instance.instance))
                assertEquals(row.getValue("agent_listen").jsonPrimitive.contentOrNull, instance.agentListen)
                assertEquals(row.getValue("state"), JsonPrimitive(instance.state.wireName))
                assertEquals(row.getValue("last_verified_unix"), JsonPrimitive(instance.lastVerifiedUnix))
                val config = instance.config?.let { cfg ->
                    buildJsonObject {
                        put("revision", cfg.revision)
                        put("config_sha256", cfg.configSha256)
                        put("observed_sha256", cfg.observedSha256)
                        put("tunnel_id", cfg.tunnelId)
                        put("peer_host_id", cfg.peerHostId)
                        put("peer_instance", cfg.peerInstance)
                        put("engine", cfg.engine.wireName)
                        put("direction", cfg.direction.wireName)
                        put("role", cfg.role.wireName)
                        put("user_port", cfg.userPort)
                        put("transport_port", cfg.transportPort)
                        put("service_port", cfg.servicePort)
                    }
                }
                assertEquals(case.id, row.getValue("config") as? JsonObject, config)
            }
        }
    }

    @Test
    fun recordedRevisionIsNotEvidenceOfAMatchingLiveDigest() {
        val report = requireNotNull(read(cases.single { it.id == "mixed" }.body))
        assertEquals(
            listOf("match", "changed", "unknown", null, null),
            report.instances.map { it.config?.drift?.wireName },
        )
    }

    @Test
    fun matchingContextsStillRequireValidIdentityAndGeneration() {
        val text = cases.single { it.id == "empty" }.body
        for (invalid in listOf(
            context.copy(profileId = ""),
            context.copy(hostId = "bad/id"),
            context.copy(generation = -1),
        )) {
            val wire = text.replace(context.hostId, invalid.hostId)
            assertNull(HostInventoryDecoder.decode(200, wire, invalid, invalid))
        }
    }

    @Test
    fun inventoryTruncationCannotHideMissingVisibleRows() {
        val empty = Json.parseToJsonElement(cases.single { it.id == "empty" }.body).jsonObject
        val rows = List(33) { i ->
            Json.parseToJsonElement(
                """{"instance":"s$i","agent_listen":null,"state":"unknown","config":null,"last_verified_unix":null}""",
            )
        }
        fun page(total: Int, count: Int) = read(
            JsonObject(empty + mapOf("total" to JsonPrimitive(total), "instances" to JsonArray(rows.take(count)))).toString(),
        )
        assertEquals(false, page(32, 32)?.truncated)
        assertEquals(true, page(33, 32)?.truncated)
        assertNull(page(33, 33))
        assertNull(page(33, 31))
    }

    @Test
    fun aFullPageWithLongIdentifiersFits() {
        val report = Json.parseToJsonElement(cases.single { it.id == "long-identifiers" }.body).jsonObject
        val row = report.getValue("instances").jsonArray.single().jsonObject
        val config = row.getValue("config").jsonObject
        val rows = (10..41).map { i ->
            JsonObject(row + mapOf(
                "instance" to JsonPrimitive("a".repeat(61) + i),
                "agent_listen" to JsonPrimitive("127.255.255.255:100$i"),
                "config" to JsonObject(config + ("tunnel_id" to JsonPrimitive("t".repeat(126) + i))),
            ))
        }
        val page = JsonObject(report + mapOf("total" to JsonPrimitive(32), "instances" to JsonArray(rows)))
        assertEquals(32, read(page.toString())?.instances?.size)
    }

    @Test
    fun limitCountsUtf8BytesNotCharacters() {
        val text = cases.single { it.id == "empty" }.body.replace("Server 1", "سرور")
        val atLimit = text + " ".repeat(65536 - text.toByteArray().size)
        assertNotNull(read(atLimit))
        assertNull(read(atLimit + " "))
    }

    @Test
    fun delayedReplyCannotCrossProfileReconnectOrHostReplacement() {
        val body = cases.single { it.id == "mixed" }.body
        assertNotNull(read(body))
        for (now in listOf(
            context.copy(profileId = "profile-2"),
            context.copy(generation = 8),
            context.copy(hostId = "node:b2"),
        )) {
            assertNull(HostInventoryDecoder.decode(200, body, context, now))
        }
    }
}
