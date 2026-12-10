package io.baft.operator.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** The bodies below are copied from the shapes `src/agent.rs` returns and its tests assert. */
class TunnelManagementTest {

    private val listBody = """
        {"tunnels":[
          {"instance":"t1","current":true,"configured":true,"agent_listen":"127.0.0.1:18080",
           "active":true,"sub":"running","enabled":true},
          {"instance":"t2","current":false,"configured":false,"agent_listen":null,
           "active":false,"sub":null,"enabled":false}
        ],"total":12,"truncated":true}
    """.trimIndent()

    @Test
    fun `host tunnel list is parsed as published`() {
        val parsed = TunnelJson.parseList(listBody)!!
        assertEquals(2, parsed.tunnels.size)
        assertEquals(12, parsed.total)
        assertTrue(parsed.truncated)
        assertEquals("t1", parsed.tunnels[0].instance)
        assertTrue(parsed.tunnels[0].current)
        assertEquals("127.0.0.1:18080", parsed.tunnels[0].agentListen)
        assertTrue(parsed.tunnels[0].active)
        assertFalse(parsed.tunnels[1].current)
        assertNull(parsed.tunnels[1].agentListen)
    }

    @Test
    fun `forward compatible fields stay unknown when absent`() {
        val parsed = TunnelJson.parseList(listBody)!!
        assertNull(parsed.tunnels[0].engine)
        assertNull(parsed.tunnels[0].servicePort)
        assertNull(parsed.tunnels[0].direction)
        assertNull(parsed.tunnels[0].peer)
        assertNull(parsed.tunnels[0].traffic)
        assertNull(parsed.tunnels[0].health)
    }

    @Test
    fun `forward compatible fields parse when the agent publishes them`() {
        val body = """{"tunnels":[{"instance":"t1","engine":"tcp-tls","service_port":8080,"tunnel_port":8443,"direction":"direct","peer":"abroad","health":"ok"}],"total":1}"""
        val parsed = TunnelJson.parseList(body)!!
        assertEquals("tcp-tls", parsed.tunnels[0].engine)
        assertEquals(8080, parsed.tunnels[0].servicePort)
        assertEquals(8443, parsed.tunnels[0].tunnelPort)
        assertEquals("direct", parsed.tunnels[0].direction)
        assertEquals("abroad", parsed.tunnels[0].peer)
        assertEquals("ok", parsed.tunnels[0].health)
    }

    @Test
    fun `a tunnel row without an instance name is not a tunnel`() {
        val body = """{"tunnels":[{"instance":"","engine":"tcp-tls"},{"instance":"t1"}],"total":2}"""
        val parsed = TunnelJson.parseList(body)!!
        assertEquals(1, parsed.tunnels.size)
        assertEquals("t1", parsed.tunnels[0].instance)
    }

    @Test
    fun `a body without a tunnels member is not a list`() {
        assertNull(TunnelJson.parseList("""{"rows":[]}"""))
        assertNull(TunnelJson.parseList("""{"error":"unauthorized"}"""))
        assertNull(TunnelJson.parseList("not json"))
    }

    @Test
    fun `a receipt keeps its result and the replay flag`() {
        val applied = TunnelJson.parseReceipt(
            """{"receipt_version":1,"request_id":"k1","operation":"tunnel/start","result":"applied","replayed":false}""",
        )!!
        assertEquals("applied", applied.result)
        assertFalse(applied.replayed)

        val replayed = TunnelJson.parseReceipt("""{"result":"applied","replayed":true}""")!!
        assertTrue(replayed.replayed)

        val rolledBack = TunnelJson.parseReceipt(
            """{"result":"rolled_back","rollback":{"files_restored":true}}""",
        )!!
        assertEquals("rolled_back", rolledBack.result)
    }

    @Test
    fun `a refusal keeps the agent reason`() {
        val refused = TunnelJson.parseReceipt(
            """{"result":"refused","reason":"the service is still running","rollback":{"performed":true}}""",
        )!!
        assertEquals("refused", refused.result)
        assertEquals("the service is still running", refused.reason)
    }

    @Test
    fun `an error body is a receipt with the agent message`() {
        val conflict = TunnelJson.parseReceipt(
            """{"error":"the agent was started without --instance; it does not manage a unit"}""",
        )!!
        assertNull(conflict.result)
        assertTrue(conflict.error!!.contains("without --instance"))

        assertNull(TunnelJson.parseReceipt("""{"ok":true}"""))
    }

    @Test
    fun `lifecycle body carries confirm and the key`() {
        val body = TunnelRequests.lifecycle(LifecycleAction.STOP, "abcdefgh")
        val root = Json.parseToJsonElement(body).jsonObject
        assertEquals("stop", root["action"]!!.jsonPrimitive.content)
        assertTrue(root["confirm"]!!.jsonPrimitive.content.toBoolean())
        assertEquals("abcdefgh", root["idempotency_key"]!!.jsonPrimitive.content)
    }

    @Test
    fun `edit body carries the peer addresses and no other field`() {
        val body = TunnelRequests.edit("key-0001", "198.51.100.9", listOf("198.51.100.10", "198.51.100.11"))
        val root = Json.parseToJsonElement(body).jsonObject
        assertEquals("198.51.100.9", root["peer_host"]!!.jsonPrimitive.content)
        val backups = root["backup_peer_hosts"]!!.jsonArray.map { it.jsonPrimitive.content }
        assertEquals(listOf("198.51.100.10", "198.51.100.11"), backups)
        assertEquals(setOf("confirm", "idempotency_key", "peer_host", "backup_peer_hosts"), root.keys)

        val cleared = Json.parseToJsonElement(TunnelRequests.edit("key-0001", "198.51.100.9", emptyList()))
        assertEquals(0, cleared.jsonObject["backup_peer_hosts"]!!.jsonArray.size)
    }

    @Test
    fun `remove body repeats the instance name`() {
        val root = Json.parseToJsonElement(TunnelRequests.remove("key-0002", "t1")).jsonObject
        assertEquals("t1", root["confirm_name"]!!.jsonPrimitive.content)
        assertTrue(root["confirm"]!!.jsonPrimitive.content.toBoolean())
    }

    @Test
    fun `idempotency keys fit the agent rule`() {
        val allowed = Regex("^[A-Za-z0-9_-]{8,64}$")
        repeat(50) {
            val key = TunnelRequests.newIdempotencyKey()
            assertTrue(key, allowed.matches(key))
        }
        assertEquals(50, (1..50).map { TunnelRequests.newIdempotencyKey() }.toSet().size)
    }

    @Test
    fun `install command names the instance and the loopback agent`() {
        val command = InstallGuide.installCommand("t1")
        assertTrue(command.startsWith("curl -fsSL https://raw.githubusercontent.com/zarkmakerburg/BAFT-TUNNEL/main/scripts/quick-install.sh"))
        assertTrue(command.contains("sudo bash -s --"))
        assertTrue(command.contains("--register t1"))
        assertTrue(command.contains("--agent-listen 127.0.0.1:18080"))
        assertEquals("sudo cat /var/lib/baft-tunnel-agent/token", InstallGuide.tokenCommand())
    }

    @Test
    fun `instance names are checked before the command is built`() {
        assertTrue(InstallGuide.validInstanceName("t1"))
        assertTrue(InstallGuide.validInstanceName("edge-2_a"))
        assertFalse(InstallGuide.validInstanceName(""))
        assertFalse(InstallGuide.validInstanceName("-edge"))
        assertFalse(InstallGuide.validInstanceName("a b"))
        assertFalse(InstallGuide.validInstanceName("a".repeat(64)))
        assertThrows(IllegalArgumentException::class.java) { InstallGuide.installCommand("a b") }
    }
}
