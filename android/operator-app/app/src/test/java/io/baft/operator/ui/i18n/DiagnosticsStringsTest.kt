package io.baft.operator.ui.i18n

import org.junit.Assert.assertTrue
import org.junit.Test

class DiagnosticsStringsTest {
    @Test
    fun `engine navigation and diagnostic states are available in both languages`() {
        fun labels(s: Strings) = listOf(
            s.enginesTitle, s.enginesSubtitle, s.diagTitle, s.diagSubtitle, s.diagStart,
            s.diagEmpty, s.connectFirst, s.diagStored, s.diagRun, s.diagVerified,
            s.diagUnverified, s.diagUnknown, s.diagHighest, s.diagNext,
        )
        labels(English).zip(labels(Persian)).forEach { (en, fa) ->
            assertTrue(en.isNotBlank())
            assertTrue("Missing translation for $en", fa.any { it in '\u0600'..'\u06ff' })
        }
    }
}
