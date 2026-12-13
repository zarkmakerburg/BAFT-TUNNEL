package io.baft.operator.data

import android.content.Context
import io.baft.operator.core.Lang
import io.baft.operator.core.ThemeMode

/** Interface choices that are not secrets. They live in plain preferences, never with the profiles. */
class AppPreferences(context: Context) {

    private val prefs = context.applicationContext
        .getSharedPreferences(FILE_NAME, Context.MODE_PRIVATE)

    var themeMode: ThemeMode
        get() = ThemeMode.fromName(prefs.getString(KEY_THEME, ThemeMode.DARK.name))
        set(value) {
            prefs.edit().putString(KEY_THEME, value.name).apply()
        }

    var lang: Lang
        get() = Lang.fromTag(prefs.getString(KEY_LANG, Lang.FA.tag))
        set(value) {
            prefs.edit().putString(KEY_LANG, value.tag).apply()
        }

    private companion object {
        const val FILE_NAME = "baft.operator.preferences"
        const val KEY_THEME = "theme"
        const val KEY_LANG = "lang"
    }
}
