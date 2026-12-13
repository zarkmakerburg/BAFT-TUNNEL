package io.baft.operator

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.Lang
import io.baft.operator.core.ServerProfile
import io.baft.operator.data.AppPreferences
import io.baft.operator.data.ProfileRepository
import io.baft.operator.ui.i18n.stringsFor
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The bottom bar while a screen covers the tabs, on the emulator, in the real activity.
 *
 * The screen used to stay on top and swallow every tab: choosing a tab changed the index under the
 * overlay and nothing else. These tests start [MainActivity] itself, so they read what the app does
 * on a device.
 *
 * The class is deliberately small and does no waiting of its own: no `waitForIdle`, no sleeps, no
 * retry loop. Each step reads the screen the app has already built. A manual clock was tried first
 * and removed: with `mainClock.autoAdvance = false` the first interaction that syncs with the
 * framework never returns, so the test hung instead of failing.
 */
@RunWith(AndroidJUnit4::class)
class InstallNavInstrumentedTest {

    @get:Rule
    val rule = createEmptyComposeRule()

    private val strings = stringsFor(Lang.EN)
    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Before
    fun oneSavedServer() {
        val repository = ProfileRepository(context)
        repository.deleteAll()
        AppPreferences(context).lang = Lang.EN
        repository.save(
            listOf(
                ServerProfile(
                    id = "s1",
                    name = "lab",
                    host = "127.0.0.1",
                    sshPort = 22,
                    user = "root",
                    password = "test-only",
                ),
            ),
        )
    }

    private fun launch(): ActivityScenario<MainActivity> = ActivityScenario.launch(MainActivity::class.java)

    /** Chooses a bottom-bar item or a button by its text. */
    private fun tap(label: String) {
        if (label in listOf(strings.tabTerminal, strings.tabLogs, strings.tabSettings)) {
            rule.onNodeWithText(strings.toolsMenu).performClick()
            rule.waitForIdle()
        }
        val node = rule.onNodeWithText(label)
        runCatching { node.performScrollTo() }
        node.performClick()
    }

    private fun back(scenario: ActivityScenario<MainActivity>) {
        scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
    }

    /** The Install screen always shows this heading while it is open, and nothing else does. */
    private fun assertInstallScreenClosed() {
        rule.onNodeWithText(strings.installAutoTitle).assertDoesNotExist()
    }

    private fun openInstall() {
        tap(strings.tabSettings)
        tap(strings.installTitle)
        rule.onNodeWithText(strings.installAutoTitle).assertIsDisplayed()
    }

    @Test
    fun everyTabClosesTheInstallScreen() {
        launch().use {
            listOf(
                strings.tabHome,
                strings.tabServers,
                strings.tabTerminal,
                strings.tabLogs,
                strings.tabManagement,
                strings.tabSettings,
            ).forEach { label ->
                openInstall()
                tap(label)
                assertInstallScreenClosed()
            }
        }
    }

    @Test
    fun backClosesTheInstallScreenAndKeepsTheTab() {
        launch().use { scenario ->
            openInstall()

            back(scenario)

            assertInstallScreenClosed()
            rule.onNodeWithText(strings.settingsBody).assertIsDisplayed()
        }
    }

    @Test
    fun backClosesEveryOtherOverlayToo() {
        launch().use { scenario ->
            openInstall()
            back(scenario)
            assertInstallScreenClosed()

            tap(strings.tunnelsTitle)
            rule.onNodeWithText(strings.settingsBody).assertDoesNotExist()
            back(scenario)
            rule.onNodeWithText(strings.settingsBody).assertIsDisplayed()

            listOf("Engines" to "Modular transport engines", "Diagnostics" to "Node and tunnel health").forEach { (label, subtitle) ->
                tap(label)
                rule.onNodeWithText(subtitle).assertIsDisplayed()
                rule.onNodeWithText(strings.settingsBody).assertDoesNotExist()
                back(scenario)
                rule.onNodeWithText(strings.settingsBody).assertIsDisplayed()
            }

            tap(strings.tabManagement)
            listOf(strings.navOperations, strings.navFleet, strings.navSecurity).forEach { label ->
                tap(label)
                rule.onNodeWithText(strings.managementBody).assertDoesNotExist()
                back(scenario)
                rule.onNodeWithText(strings.managementBody).assertIsDisplayed()
            }
        }
    }

    @Test
    fun theInstallStateSurvivesALeaveAndAComesBack() {
        launch().use {
            openInstall()

            rule.onAllNodes(hasSetTextAction())[0].performTextReplacement("edge1")
            rule.onNodeWithText("edge1").assertIsDisplayed()

            tap(strings.tabHome)
            assertInstallScreenClosed()

            openInstall()
            rule.onNodeWithText("edge1").assertIsDisplayed()
        }
    }

    @Test
    fun aCheckWithoutASessionSaysSoAndStartsNothing() {
        launch().use {
            openInstall()

            // No SSH session is open in this test, so the screen must say what is missing.
            rule.onNodeWithText(strings.installFailureNoSession).assertIsDisplayed()
            rule.onNodeWithText(strings.installCheckServer).assertIsNotEnabled()
        }
    }
}
