package io.baft.operator

import android.app.Application
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.Lang
import io.baft.operator.data.AppPreferences
import io.baft.operator.data.ProfileRepository
import io.baft.operator.ui.OperatorViewModel
import io.baft.operator.ui.i18n.stringsFor
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The app after the activity is destroyed and built again, which is what an orientation change, a
 * language change from the system and a return from the background do to it on a device. The first
 * screen, the stored language and the view model that reads it must all survive.
 *
 * A recreation keeps the running view model (that is what `onRetainNonConfigurationInstance` is
 * for), so this class checks the language store separately from the running screen: the choice is
 * written down, a recreation does not lose it, and the view model a new process builds reads it.
 */
@RunWith(AndroidJUnit4::class)
class UiRecreationInstrumentedTest {

    @get:Rule
    val rule = createAndroidComposeRule<MainActivity>()

    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Before
    fun startWithoutStoredServers() {
        ProfileRepository(context).deleteAll()
        AppPreferences(context).lang = Lang.EN
        rule.activityRule.scenario.recreate()
        rule.waitForIdle()
    }

    @Test
    fun theAppReturnsToTheLoginScreenInEnglishAfterRecreation() {
        rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()
        rule.activityRule.scenario.recreate()
        rule.waitForIdle()
        rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()
    }

    @Test
    fun theStoredLanguageSurvivesRecreationAndAFreshViewModelReadsIt() {
        // A recreation is the rotation case: the running screen keeps what it started with, and the
        // stored choice must not be lost or rewritten behind the user's back.
        AppPreferences(context).lang = Lang.FA
        rule.activityRule.scenario.recreate()
        rule.waitForIdle()
        assertEquals(
            "a recreation keeps the stored language",
            Lang.FA,
            AppPreferences(context).lang,
        )
        rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()

        // A new process builds a new view model in onCreate; it must read the stored choice.
        var fresh: Lang? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            fresh = OperatorViewModel(context.applicationContext as Application).lang
        }
        assertEquals("a fresh start uses the stored language", Lang.FA, fresh)
    }

    @Test
    fun aLanguageChangeIsWrittenDownAndTheNextStartUsesIt() {
        val vm = OperatorViewModel(context.applicationContext as Application)
        var picked: Lang? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            vm.setLanguage(Lang.FA)
            picked = vm.lang
        }
        assertEquals("the view model switches at once", Lang.FA, picked)
        assertEquals("the choice is stored", Lang.FA, AppPreferences(context).lang)
        rule.activityRule.scenario.recreate()
        rule.waitForIdle()
        assertEquals("and it is still stored after a recreation", Lang.FA, AppPreferences(context).lang)
    }
}
