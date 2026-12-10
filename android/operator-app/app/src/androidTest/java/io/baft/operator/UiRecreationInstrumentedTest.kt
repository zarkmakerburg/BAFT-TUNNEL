package io.baft.operator

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.Lang
import io.baft.operator.data.AppPreferences
import io.baft.operator.data.ProfileRepository
import io.baft.operator.ui.i18n.stringsFor
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The first screen after a start and after a recreation, which is what an orientation change, a
 * return from the background and a language change from the system do to it on a device.
 *
 * Each test launches its own activity after it has chosen the stored language, so a test starts
 * from a cold state and never inherits the view model or the language of the test before it. That
 * is also why this class uses an empty Compose rule: it reads the semantics of the activity the
 * test started, and a per-test activity is the only honest way to prove what a start shows.
 */
@RunWith(AndroidJUnit4::class)
class UiRecreationInstrumentedTest {

    @get:Rule
    val rule = createEmptyComposeRule()

    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Before
    fun startWithoutStoredServers() {
        ProfileRepository(context).deleteAll()
        AppPreferences(context).lang = Lang.EN
    }

    @Test
    fun aFreshStartShowsTheLoginScreenInEnglish() {
        ActivityScenario.launch(MainActivity::class.java).use {
            rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()
        }
    }

    @Test
    fun aFreshStartUsesTheStoredLanguage() {
        AppPreferences(context).lang = Lang.FA
        ActivityScenario.launch(MainActivity::class.java).use {
            rule.onNodeWithText(stringsFor(Lang.FA).loginTitle).assertIsDisplayed()
        }

        AppPreferences(context).lang = Lang.EN
        ActivityScenario.launch(MainActivity::class.java).use {
            rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()
        }
    }

    @Test
    fun aRecreationKeepsTheScreenAndTheStoredChoice() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()

            // A recreation keeps the running view model, so the screen legitimately keeps the
            // language it started with; what must not happen is that the stored choice is lost.
            AppPreferences(context).lang = Lang.FA
            scenario.recreate()
            rule.waitForIdle()

            rule.onNodeWithText(stringsFor(Lang.EN).loginTitle).assertIsDisplayed()
            assertEquals(
                "a recreation neither loses nor rewrites the stored language",
                Lang.FA,
                AppPreferences(context).lang,
            )
        }
    }
}
