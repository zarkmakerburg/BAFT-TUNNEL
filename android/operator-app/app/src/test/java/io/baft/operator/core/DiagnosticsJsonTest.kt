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
        val r = DiagnosticsJson.parse("""{"diagnostics_version":1,"tiers":[{"id":"x","result":"weird"}]}""")
        assertEquals("unknown", r?.tier("x")?.resultOrUnknown)
        assertEquals(null, r?.isVerified)
    }

    @Test
    fun `only the published numeric diagnostics version can supply a report`() {
        val tiers = """"tiers":[{"id":"data_path","result":"unknown"}]"""
        assertEquals(null, DiagnosticsJson.parse("""{$tiers}"""))
        for (version in listOf("0", "99", "null", "\"1\"", "true")) {
            assertEquals(null, DiagnosticsJson.parse("""{"diagnostics_version":$version,$tiers}"""))
        }
    }

    @Test
    fun `a verified report needs dated evidence from that report`() {
        val report = """{"diagnostics_version":1,"at_unix":20,"verified_unix":20,"verified":true,
            "highest_passed_tier":"data_path","tiers":[{"id":"data_path","result":"pass"}]}"""
        assertEquals(true, DiagnosticsJson.parse(report)?.isVerified)
        for (invalid in listOf(
            report.replace("\"at_unix\":20,", ""),
            report.replace("\"at_unix\":20", "\"at_unix\":9223372036854775807"),
            report.replace("\"verified_unix\":20", "\"verified_unix\":10"),
            report.replace("""{"id":"data_path","result":"pass"}""", ""),
            report.replace("\"pass\"", "\"fail\""),
            report.replace("\"data_path\"", "\"tcp_reachability\""),
        )) {
            assertEquals(null, DiagnosticsJson.parse(invalid))
        }
    }

    @Test
    fun `an older verification timestamp does not upgrade the current report`() {
        val report = DiagnosticsJson.parse("""{"diagnostics_version":1,"at_unix":20,"verified_unix":10,
            "verified":false,"tiers":[{"id":"data_path","result":"unknown"}]}""")
        assertEquals(20L, report?.atUnix)
        assertEquals(false, report?.isVerified)
    }
}
