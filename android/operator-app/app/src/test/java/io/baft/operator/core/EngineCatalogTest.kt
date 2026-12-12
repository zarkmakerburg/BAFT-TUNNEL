package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class EngineCatalogTest {

    @Test
    fun `catalog with engines parses`() {
        val text = """{"contract_version":1,"agent_version":"0.1","platform":{"os":"linux"},"engines":[
            {"id":"tcp-tls","status":"stable","directions":["direct","reverse"],"security":"tls1.3",
             "transport":{"carrier":"tcp"},"guided_setup":{"available":true,"requires":["engine-store"]},
             "reverse":{"state":"preview","reason":"tcp-tls only"}},
            {"id":"baft","status":"preview","directions":["direct"],"guided_setup":{"available":false,"reason":"store missing"}}
        ]}"""
        val cat = EnginesJson.parse(text)
        assertEquals(1, cat?.contractVersion)
        assertEquals(2, cat?.engines?.size)
        val tcp = cat?.engines?.first { it.id == "tcp-tls" }
        assertTrue(tcp?.supportsDirect == true)
        assertTrue(tcp?.supportsReverse == true)
        assertTrue(tcp?.guidedAvailable == true)
        assertEquals("preview", tcp?.reverseState)
        val baft = cat?.engines?.first { it.id == "baft" }
        assertFalse(baft?.guidedAvailable == true)
        assertEquals("store missing", baft?.guidedReason)
    }

    @Test
    fun `missing engines array is unknown`() {
        assertEquals(null, EnginesJson.parse("""{"contract_version":1}"""))
    }

    @Test
    fun `only the published numeric engine catalog version is accepted`() {
        assertEquals(null, EnginesJson.parse("""{"engines":[]}"""))
        for (version in listOf("0", "2", "null", "\"1\"", "true")) {
            assertEquals(null, EnginesJson.parse("""{"contract_version":$version,"engines":[]}"""))
        }
        assertEquals(0, EnginesJson.parse("""{"contract_version":1,"engines":[]}""")?.engines?.size)
    }

    @Test
    fun `bad json is unknown`() {
        assertEquals(null, EnginesJson.parse("not json"))
    }

    @Test
    fun `country flag for known code`() {
        assertTrue(CountryCodes.flag("IR").isNotEmpty())
        assertEquals("", CountryCodes.flag("ZZ"))
        assertEquals("IR", CountryCodes.normalize("ir"))
        assertEquals(null, CountryCodes.normalize("IRAN"))
    }
}
