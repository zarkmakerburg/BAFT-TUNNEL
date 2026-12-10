package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.assertNull
import org.junit.Test

class GeoJsonTest {
    @Test
    fun `geo report parses sides`() {
        val text = """{"local":{"country":"IR","source":"offline"},"peer":{"country":"FR","source":"offline"},"attribution":"DB-IP"}"""
        val r = GeoJson.parse(text)
        assertEquals("IR", r?.local?.code)
        assertEquals("FR", r?.peer?.code)
    }

    @Test
    fun `bad geo is null`() {
        assertNull(GeoJson.parse("nope"))
    }

    @Test
    fun `tunnel draft validates ports`() {
        assertTrue(TunnelDraft.validPort("8080"))
        assertFalse(TunnelDraft.validPort("80"))
        assertFalse(TunnelDraft.validPort("abc"))
        val d = TunnelDraft(sourceId = "a", destinationId = "b", servicePort = "8080", tunnelPort = "8443")
        assertTrue(d.readyToReview)
    }
}