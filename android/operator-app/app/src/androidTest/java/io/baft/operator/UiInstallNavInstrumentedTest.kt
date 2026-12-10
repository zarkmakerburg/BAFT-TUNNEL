package io.baft.operator

import android.app.Application
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.Lang
import io.baft.operator.core.ServerProfile
import io.baft.operator.ui.InstallFailure
import io.baft.operator.ui.InstallStage
import io.baft.operator.ui.OperatorApp
import io.baft.operator.ui.OperatorViewModel
import io.baft.operator.ui.i18n.stringsFor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The bottom bar while the Install screen is open, on the emulator.
 *
 * The screen used to stay on top and swallow every tab: choosing a tab changed the index under the
 * overlay and nothing else. These tests drive the real shell, so they fail if that comes back.
 */
@RunWith(AndroidJUnit4::class)
class UiInstallNavInstrumentedTest {

    @get:Rule
    val rule = createAndroidComposeRule<MainActivity>()

    private val strings = stringsFor(Lang.EN)

    private fun viewModelWithAServer(): OperatorViewModel {
        val application = InstrumentationRegistry.getInstrumentation()
            .targetContext.applicationContext as Application
        val vm = OperatorViewModel(application)
        vm.deleteAllData()
        vm.setLanguage(Lang.EN)
        val errors = vm.saveProfile(
            ServerProfile(
                id = "s1",
                name = "lab",
                host = "127.0.0.1",
                sshPort = 22,
                user = "root",
                password = "test-only",
            ),
        )
        assertTrue("a test profile must be valid: $errors", errors.isEmpty())
        return vm
    }

    /**
     * Opens the Install screen. The Settings tab keeps a button with the same label, so the screen
     * itself is recognised by its own heading, not by the text that opened it.
     */
    private fun openInstall(vm: OperatorViewModel) {
        rule.setContent { OperatorApp(vm) }
        rule.waitForIdle()
        rule.onNodeWithText(strings.tabSettings).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installTitle).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installAutoTitle).assertIsDisplayed()
    }

    private fun assertInstallScreenClosed() {
        rule.onNodeWithText(strings.installAutoTitle).assertDoesNotExist()
    }

    @Test
    fun everyTabClosesTheInstallScreen() {
        val vm = viewModelWithAServer()
        openInstall(vm)

        listOf(
            strings.tabHome,
            strings.tabServers,
            strings.tabTerminal,
            strings.tabLogs,
            strings.tabManagement,
            strings.tabSettings,
        ).forEach { label ->
            rule.onNodeWithText(strings.tabSettings).performClick()
            rule.waitForIdle()
            rule.onNodeWithText(strings.installTitle).performClick()
            rule.waitForIdle()
            rule.onNodeWithText(strings.installAutoTitle).assertIsDisplayed()

            rule.onNodeWithText(label).performClick()
            rule.waitForIdle()
            assertInstallScreenClosed()
        }
    }

    @Test
    fun backClosesTheInstallScreenAndKeepsTheTab() {
        val vm = viewModelWithAServer()
        openInstall(vm)

        rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }
        rule.waitForIdle()

        assertInstallScreenClosed()
        rule.onNodeWithText(strings.settingsBody).assertIsDisplayed()
    }

    @Test
    fun theInstallStateSurvivesALeaveAndAComesBack() {
        val vm = viewModelWithAServer()
        openInstall(vm)

        vm.setInstallInstance("edge1")
        rule.waitForIdle()
        rule.onNodeWithText("edge1").assertIsDisplayed()

        rule.onNodeWithText(strings.tabHome).performClick()
        rule.waitForIdle()
        assertInstallScreenClosed()

        rule.onNodeWithText(strings.tabSettings).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installTitle).performClick()
        rule.waitForIdle()

        assertEquals(
            "the install state lives in the view model, not in the screen",
            "edge1",
            vm.install.instance,
        )
        rule.onNodeWithText("edge1").assertIsDisplayed()
    }

    @Test
    fun aCheckWithoutASessionSaysSoAndStartsNothing() {
        val vm = viewModelWithAServer()
        openInstall(vm)

        // No SSH session is open in this test, so the screen must say what is missing.
        assertEquals(InstallStage.DISCONNECTED, vm.install.stage)
        rule.onNodeWithText(strings.installFailureNoSession).assertIsDisplayed()

        vm.checkInstallTarget()
        rule.waitForIdle()

        assertEquals(InstallStage.DISCONNECTED, vm.install.stage)
        assertEquals(InstallFailure.NO_SESSION, vm.install.failure)
        assertFalse(vm.install.busy)
        assertEquals("a check must not install anything", 0, vm.install.steps.size)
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
