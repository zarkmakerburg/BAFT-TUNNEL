package io.baft.operator

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.Lang
import io.baft.operator.core.ServerProfile
import io.baft.operator.data.AppPreferences
import io.baft.operator.data.ProfileRepository
import io.baft.operator.ui.i18n.stringsFor
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The bottom bar while the Install screen is open, on the emulator, in the real activity.
 *
 * The screen used to stay on top and swallow every tab: choosing a tab changed the index under the
 * overlay and nothing else. These tests start [MainActivity] itself, so they read exactly what the
 * app does on a device.
 */
@RunWith(AndroidJUnit4::class)
class UiInstallNavInstrumentedTest {

    @get:Rule
    val rule = createEmptyComposeRule()

    private val strings = stringsFor(Lang.EN)
    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Before
    fun oneSavedServerAndEnglish() {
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

    /** Opens the Install screen from Settings and proves it is the screen for installing. */
    private fun openInstall() {
        rule.onNodeWithText(strings.tabSettings).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installTitle).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installAutoTitle).assertIsDisplayed()
    }

    /** The Settings tab keeps a button labelled "Install BAFT", so the screen is its own heading. */
    private fun assertInstallScreenClosed() {
        rule.onNodeWithText(strings.installAutoTitle).assertDoesNotExist()
    }

    @Test
    fun everyTabClosesTheInstallScreen() {
        launch().use {
            rule.waitForIdle()
            listOf(
                strings.tabHome,
                strings.tabServers,
                strings.tabTerminal,
                strings.tabLogs,
                strings.tabManagement,
                strings.tabSettings,
            ).forEach { label ->
                openInstall()
                rule.onNodeWithText(label).performClick()
                rule.waitForIdle()
                assertInstallScreenClosed()
            }
        }
    }

    @Test
    fun backClosesTheInstallScreenAndKeepsTheTab() {
        launch().use { scenario ->
            rule.waitForIdle()
            openInstall()

            scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
            rule.waitForIdle()

            assertInstallScreenClosed()
            rule.onNodeWithText(strings.settingsBody).assertIsDisplayed()
        }
    }

    @Test
    fun theInstallStateSurvivesALeaveAndAComesBack() {
        launch().use {
            rule.waitForIdle()
            openInstall()

            val fields = rule.onAllNodes(hasSetTextAction())
            fields[0].performTextReplacement("edge1")
            rule.waitForIdle()
            rule.onNodeWithText("edge1").assertIsDisplayed()

            rule.onNodeWithText(strings.tabHome).performClick()
            rule.waitForIdle()
            assertInstallScreenClosed()

            openInstall()
            rule.onNodeWithText("edge1").assertIsDisplayed()
        }
    }

    @Test
    fun aCheckWithoutASessionSaysSoAndStartsNothing() {
        launch().use {
            rule.waitForIdle()
            openInstall()

            // No SSH session is open in this test, so the screen must say what is missing.
            rule.onNodeWithText(strings.installFailureNoSession).assertIsDisplayed()
            rule.onNodeWithText(strings.installCheckServer).assertIsNotEnabled()
            rule.onNodeWithText(strings.installAutoTitle).assertDoesNotExist()
        }
    }

    @Test
    fun theNewInstallTextsExistInBothLanguages() {
        val english = stringsFor(Lang.EN)
        val persian = stringsFor(Lang.FA)
        val pairs = listOf(
            english.installAutoTitle to persian.installAutoTitle,
            english.installCheckServer to persian.installCheckServer,
            english.installNotInstalled to persian.installNotInstalled,
            english.installConfirmTitle to persian.installConfirmTitle,
            english.installConfirmBody to persian.installConfirmBody,
            english.installStepDownload to persian.installStepDownload,
            english.installStepInstall to persian.installStepInstall,
            english.installStepToken to persian.installStepToken,
            english.installStepVerify to persian.installStepVerify,
            english.installFailureNoSession to persian.installFailureNoSession,
            english.installFailureSshLost to persian.installFailureSshLost,
            english.installAdvanced to persian.installAdvanced,
        )
        pairs.forEach { (en, fa) ->
            assertTrue("a Persian text is missing", fa.isNotBlank())
            assertTrue("the Persian text is still English: $fa", en != fa)
        }
    }
}
