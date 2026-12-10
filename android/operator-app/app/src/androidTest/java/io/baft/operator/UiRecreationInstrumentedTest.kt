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
import io.baft.operator.ui.i18n.stringsFor
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The app after the activity is destroyed and built again, which is what an orientation change, a
 * language change from the system and a return from the background do to it on a device. The
 * language, the stored preference and the first screen must all survive.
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
    fun theChosenLanguageSurvivesRecreation() {
        AppPreferences(context).lang = Lang.FA
        rule.activityRule.scenario.recreate()
        rule.waitForIdle()
        rule.onNodeWithText(stringsFor(Lang.FA).loginTitle).assertIsDisplayed()

        AppPreferences(context).lang = Lang.EN
        rule.activityRule.scenario.recreate()
        rule.waitForIdle()
        rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()
    }
}
