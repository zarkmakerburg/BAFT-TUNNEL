package io.baft.operator.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The rule the Install screen used to break: an open overlay must never keep the bottom bar from
 * working. Choosing a tab always closes the overlay; Back closes it and keeps the tab.
 */
class ShellNavTest {

    @Test
    fun anOverlayOpensOverTheCurrentTab() {
        val nav = ShellNav(tab = 3)
        nav.open(Overlay.INSTALL)
        assertEquals(3, nav.tab)
        assertEquals(Overlay.INSTALL, nav.overlay)
        assertTrue(nav.overlayOpen)
    }

    @Test
    fun everyTabChoiceClosesTheInstallOverlay() {
        ShellNav.TAB_COUNT.let { count ->
            for (index in 0 until count) {
                val nav = ShellNav(tab = 4)
                nav.open(Overlay.INSTALL)
                nav.selectTab(index)
                assertEquals(Overlay.NONE, nav.overlay)
                assertEquals(index, nav.tab)
            }
        }
    }

    @Test
    fun everyOverlayClosesOnATabChoice() {
        Overlay.entries.filter { it != Overlay.NONE }.forEach { overlay ->
            val nav = ShellNav(tab = 1)
            nav.open(overlay)
            nav.selectTab(4)
            assertEquals("$overlay must not block the bottom bar", Overlay.NONE, nav.overlay)
            assertEquals(4, nav.tab)
        }
    }

    @Test
    fun backClosesTheOverlayAndKeepsTheTab() {
        val nav = ShellNav(tab = 2)
        nav.open(Overlay.INSTALL)
        assertTrue(nav.back())
        assertEquals(Overlay.NONE, nav.overlay)
        assertEquals("back returns to the tab the overlay covered", 2, nav.tab)
    }

    @Test
    fun backWithNoOverlayIsLeftToTheSystem() {
        val nav = ShellNav(tab = 5)
        assertFalse(nav.back())
        assertEquals(5, nav.tab)
    }

    @Test
    fun closeOnlyRemovesTheOverlay() {
        val nav = ShellNav(tab = 0)
        nav.open(Overlay.TUNNELS)
        nav.close()
        assertEquals(Overlay.NONE, nav.overlay)
        assertEquals(0, nav.tab)
    }

    @Test
    fun anOutOfRangeTabIsIgnored() {
        val nav = ShellNav(tab = 1)
        nav.selectTab(9)
        assertEquals(1, nav.tab)
    }

    @Test
    fun noneIsNotAnOverlay() {
        val nav = ShellNav()
        nav.open(Overlay.NONE)
        assertEquals(Overlay.NONE, nav.overlay)
        assertFalse(nav.overlayOpen)
    }
}
