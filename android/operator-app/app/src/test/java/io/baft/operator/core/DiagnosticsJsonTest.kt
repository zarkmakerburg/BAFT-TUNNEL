package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DiagnosticsJsonTest {

    @Test
    fun `report with tiers parses`() {
        val text = """{"diagnostics_version":1,"tiers":[
            {"id":"tcp_reachability","result":"pass","evidence":"ok"},
            {"id":"data_path","result":"fail","next":"retry"}
        ],"highest_passed_tier":"secure_channel","verified":false}"""
        val r = DiagnosticsJson.parse(text)
        assertEquals(2, r?.tiers?.size)
        assertEquals("pass", r?.tier("tcp_reachability")?.resultOrUnknown)
        assertEquals("fail", r?.tier("data_path")?.resultOrUnknown)
        assertFalse(r?.isVerified == true)
        assertEquals("secure_channel", r?.highestPassedTier)
    }

    @Test
    fun `missing tiers is unknown`() {
        assertEquals(null, DiagnosticsJson.parse("""{"verified":true}"""))
    }

    @Test
    fun `unknown result reads as unknown`() {
        val r = DiagnosticsJson.parse("""{"tiers":[{"id":"x","result":"weird"}]}""")
        assertEquals("unknown", r?.tier("x")?.resultOrUnknown)
    }
}