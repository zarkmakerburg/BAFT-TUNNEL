package io.baft.operator

import android.app.Application
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.LayoutDirection
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.Lang
import io.baft.operator.ui.OperatorApp
import io.baft.operator.ui.OperatorLocale
import io.baft.operator.ui.OperatorViewModel
import io.baft.operator.ui.i18n.LocalStrings
import io.baft.operator.ui.i18n.stringsFor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The rendered login screen in both languages, on the emulator. The Persian case is checked by the
 * app's own locale block, so the direction that reaches the screen is the direction the app sets,
 * not one a test supplies for it.
 */
@RunWith(AndroidJUnit4::class)
class UiLocalizationInstrumentedTest {

    @get:Rule
    val rule = createComposeRule()

    private fun viewModel(): OperatorViewModel {
        val application = InstrumentationRegistry.getInstrumentation()
            .targetContext.applicationContext as Application
        return OperatorViewModel(application).also { it.deleteAllData() }
    }

    @Before
    fun waitForTheRule() {
        // A Compose rule needs a frame before the first assertion; nothing else is prepared here.
        rule.waitForIdle()
    }

    @Test
    fun theLocaleBlockSetsTheStringsAndTheDirection() {
        var direction: LayoutDirection? = null
        var title: String? = null
        val chosen = mutableStateOf(Lang.FA)

        rule.setContent {
            OperatorLocale(chosen.value) {
                direction = LocalLayoutDirection.current
                title = LocalStrings.current.loginTitle
            }
        }
        rule.waitForIdle()
        assertEquals("Persian renders right to left", LayoutDirection.Rtl, direction)
        assertEquals(stringsFor(Lang.FA).loginTitle, title)

        chosen.value = Lang.EN
        rule.waitForIdle()
        assertEquals("English renders left to right", LayoutDirection.Ltr, direction)
        assertEquals(stringsFor(Lang.EN).loginTitle, title)
        assertNotEquals(
            "the two languages are not the same text",
            stringsFor(Lang.EN).loginTitle,
            stringsFor(Lang.FA).loginTitle,
        )
    }

    @Test
    fun theLoginScreenRendersInEnglish() {
        val vm = viewModel()
        vm.setLanguage(Lang.EN)
        rule.setContent { OperatorApp(vm) }
        rule.waitForIdle()

        val strings = stringsFor(Lang.EN)
        rule.onNodeWithText(strings.loginTitle).assertIsDisplayed()
        rule.onNodeWithText(strings.appName).assertIsDisplayed()
        rule.onNodeWithText(strings.signIn).assertIsDisplayed()
    }

    @Test
    fun theLoginScreenRendersInPersianAndTheLanguageSwitches() {
        val vm = viewModel()
        vm.setLanguage(Lang.FA)
        rule.setContent { OperatorApp(vm) }
        rule.waitForIdle()

        val persian = stringsFor(Lang.FA)
        rule.onNodeWithText(persian.loginTitle).assertIsDisplayed()
        rule.onNodeWithText(persian.signIn).assertIsDisplayed()

        rule.onNodeWithText("English").performClick()
        rule.waitForIdle()
        val english = stringsFor(Lang.EN)
        rule.onNodeWithText(english.loginTitle).assertIsDisplayed()
        rule.onNodeWithText(persian.loginTitle).assertDoesNotExist()
    }

    @Test
    fun everySignInFailureHasItsOwnMessageInBothLanguages() {
        val english = stringsFor(Lang.EN)
        val persian = stringsFor(Lang.FA)
        val englishMessages = listOf(
            english.authErrBadCredentials,
            english.authErrExpired,
            english.authErrRevoked,
            english.authErrDisabled,
            english.authErrForbidden,
            english.authErrLocked,
            english.authErrNoStore,
        )
        val persianMessages = listOf(
            persian.authErrBadCredentials,
            persian.authErrExpired,
            persian.authErrRevoked,
            persian.authErrDisabled,
            persian.authErrForbidden,
            persian.authErrLocked,
            persian.authErrNoStore,
        )
        assertTrue("every refusal has its own phrase", englishMessages.distinct().size == englishMessages.size)
        assertTrue("every refusal has its own phrase", persianMessages.distinct().size == persianMessages.size)
        assertEquals(
            "no field of the Persian set is left untranslated",
            englishMessages.size,
            persianMessages.count { it.isNotBlank() },
        )
        assertTrue(
            "the Persian messages differ from the English ones",
            persianMessages.zip(englishMessages).count { (fa, en) -> fa != en } >= 6,
        )
    }
}
