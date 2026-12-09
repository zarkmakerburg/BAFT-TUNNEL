package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentStatusTest {

    @Test
    fun `a running agent report is read`() {
        val body = """
            {"agent":"baft-tunnel","version":"0.6.1","engine":"tcp-tls",
             "listener_accepting":true,
             "tunnel":{"state":"carrying_traffic","direction":"direct","peers":2},
             "udp":{"configured":false},"warnings":["one warning"]}
        """.trimIndent()
        val report = AgentStatusParser.parse(body)
        assertEquals("baft-tunnel", report.agent)
        assertEquals("0.6.1", report.version)
        assertEquals("tcp-tls", report.engine)
        assertEquals(true, report.listenerAccepting)
        assertEquals("carrying_traffic", report.tunnelState)
        assertFalse(report.setupPending)
        assertEquals(listOf("one warning"), report.warnings)
    }

    @Test
    fun `a setup pending report has a null tunnel and unknown state`() {
        val body = """{"agent":"baft-tunnel","version":"0.6.1","setup_pending":true,"tunnel":null,"warnings":[]}"""
        val report = AgentStatusParser.parse(body)
        assertTrue(report.setupPending)
        assertNull(report.tunnelState)
        assertNull(report.engine)
    }

    @Test
    fun `missing members stay unknown instead of defaulting to a value`() {
        val report = AgentStatusParser.parse("""{"agent":"baft-tunnel"}""")
        assertNull(report.version)
        assertNull(report.listenerAccepting)
        assertNull(report.tunnelState)
        assertTrue(report.setupPending)
    }

    @Test
    fun `a body that is not the published document gives null`() {
        assertNull(AgentStatusParser.parseOrNull("not json"))
        assertNull(AgentStatusParser.parseOrNull("""{"tunnel":"a string"}"""))
        assertNotNull(AgentStatusParser.parseOrNull("""{"tunnel":{"state":"running_no_session"}}"""))
    }
}
