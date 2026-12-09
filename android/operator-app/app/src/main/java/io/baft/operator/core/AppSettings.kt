package io.baft.operator.core

/** Interface language. Values are stored by tag, so an unknown tag falls back to English. */
enum class Lang(val tag: String) {
    EN("en"),
    FA("fa"),
    ;

    val isRtl: Boolean get() = this == FA

    companion object {
        fun fromTag(tag: String?): Lang = entries.firstOrNull { it.tag == tag } ?: EN
    }
}

/** Light, dark, or follow the system setting. */
enum class ThemeMode {
    SYSTEM,
    LIGHT,
    DARK,
    ;

    companion object {
        fun fromName(name: String?): ThemeMode =
            entries.firstOrNull { it.name == name } ?: SYSTEM
    }
}
