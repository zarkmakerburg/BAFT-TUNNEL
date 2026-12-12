package io.baft.operator.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.setValue

/**
 * The overlays the shell can show above a tab. They are screens that cover the tab content, not tabs
 * of their own, so the bottom bar stays the one way back to the main sections.
 */
enum class Overlay { NONE, ADD_SERVER, INSTALL, TUNNELS, OPERATIONS, FLEET, SECURITY, ENGINES, DIAGNOSTICS }

/**
 * The one place that knows which tab is shown and which overlay covers it.
 *
 * The rule that used to be missing lives here: choosing a bottom-bar item always closes the overlay
 * first, so an open Install (or Add server, Tunnels, Operations, Fleet, Security) screen can never
 * swallow the navigation. Back closes the overlay and leaves the tab as it was.
 */
class ShellNav(tab: Int = 0, overlay: Overlay = Overlay.NONE) {

    var tab by mutableStateOf(tab)
        private set

    var overlay by mutableStateOf(overlay)
        private set

    val overlayOpen: Boolean get() = overlay != Overlay.NONE

    /** A bottom-bar choice: the tab changes and any overlay above it closes. */
    fun selectTab(index: Int) {
        if (index !in 0 until TAB_COUNT) return
        tab = index
        overlay = Overlay.NONE
    }

    /** Opens an overlay over the current tab. NONE is not an overlay and is ignored. */
    fun open(target: Overlay) {
        if (target == Overlay.NONE) return
        overlay = target
    }

    fun close() {
        overlay = Overlay.NONE
    }

    /** True when the back press was used to close an overlay; false lets the system handle it. */
    fun back(): Boolean {
        if (overlay == Overlay.NONE) return false
        overlay = Overlay.NONE
        return true
    }

    companion object {
        const val TAB_COUNT = 6

        /** Keeps the open tab and overlay across a rotation or a return from the background. */
        val Saver = listSaver<ShellNav, Any>(
            save = { listOf(it.tab, it.overlay.name) },
            restore = { ShellNav(it[0] as Int, Overlay.valueOf(it[1] as String)) },
        )
    }
}
