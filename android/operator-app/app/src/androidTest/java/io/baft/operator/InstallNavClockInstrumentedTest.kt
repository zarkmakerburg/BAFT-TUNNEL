package io.baft.operator

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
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
 * The clock is manual on purpose. The app draws a background animation that never ends, so a test
 * that waits for the screen to fall idle waits forever. Every step here advances the clock by hand
 * instead: the test moves time, the screen draws one frame, the test reads the result.
 */
@RunWith(AndroidJUnit4::class)
class InstallNavClockInstrumentedTest {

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

    /** Starts the activity, then stops time so the endless background animation cannot block us. */
    private fun launch(): ActivityScenario<MainActivity> {
        val scenario = ActivityScenario.launch(MainActivity::class.java)
        // One read of the real screen tells the rule that a hierarchy exists, so the clock can be held.
        rule.onAllNodes(hasText(strings.tabHome), useUnmergedTree = true).fetchSemanticsNodes()
        rule.mainClock.autoAdvance = false
        frames()
        return scenario
    }

    /** One frame is all the screen needs to show the state that the last action asked for. */
    private fun frames(count: Int = 3) {
        repeat(count) { rule.mainClock.advanceTimeByFrame() }
    }

    /** Chooses a bottom-bar item or a button by its text, then lets the screen draw one frame. */
    private fun tap(label: String) {
        val node = rule.onNodeWithText(label)
        runCatching { node.performScrollTo() }
        node.performClick()
        frames()
    }

    private fun back(scenario: ActivityScenario<MainActivity>) {
        scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        frames()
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
            frames()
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
