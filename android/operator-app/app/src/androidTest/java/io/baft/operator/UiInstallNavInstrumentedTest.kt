package io.baft.operator

import android.app.Application
import android.accessibilityservice.AccessibilityService
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.Lang
import io.baft.operator.core.ServerProfile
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
    val rule = createComposeRule()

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

    private fun openInstall(vm: OperatorViewModel) {
        rule.setContent { OperatorApp(vm) }
        rule.waitForIdle()
        rule.onNodeWithText(strings.tabSettings).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installTitle).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installTitle).assertIsDisplayed()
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
            rule.onNodeWithText(strings.installTitle).assertIsDisplayed()

            rule.onNodeWithText(label).performClick()
            rule.waitForIdle()
            rule.onNodeWithText(strings.installTitle).assertDoesNotExist()
        }
    }

    @Test
    fun backClosesTheInstallScreenAndKeepsTheTab() {
        val vm = viewModelWithAServer()
        openInstall(vm)

        InstrumentationRegistry.getInstrumentation().uiAutomation
            .performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
        rule.waitForIdle()

        rule.onNodeWithText(strings.installTitle).assertDoesNotExist()
        rule.onNodeWithText(strings.settingsBody).assertIsDisplayed()
    }

    @Test
    fun theInstallStateSurvivesALeaveAndAComesBack() {
        val vm = viewModelWithAServer()
        openInstall(vm)

        // No SSH session here, so this check ends in the screen's own "connect first" state.
        rule.onNodeWithText(strings.installCheckServer).performClick()
        rule.waitForIdle()
        assertEquals(InstallStage.FAILED, vm.install.stage)
        rule.onNodeWithText(strings.installFailureNoSession).assertIsDisplayed()

        rule.onNodeWithText(strings.tabHome).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installFailureNoSession).assertDoesNotExist()

        rule.onNodeWithText(strings.tabSettings).performClick()
        rule.waitForIdle()
        rule.onNodeWithText(strings.installTitle).performClick()
        rule.waitForIdle()

        assertEquals("the install state lives in the view model, not in the screen", InstallStage.FAILED, vm.install.stage)
        rule.onNodeWithText(strings.installFailureNoSession).assertIsDisplayed()
    }

    @Test
    fun anInstallNeverStartsFromTheCheckButton() {
        val vm = viewModelWithAServer()
        openInstall(vm)

        rule.onNodeWithText(strings.installCheckServer).performClick()
        rule.waitForIdle()

        assertEquals("checking the server must not install anything", InstallStage.FAILED, vm.install.stage)
        assertFalse(vm.install.busy)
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
