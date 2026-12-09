package io.baft.operator.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

/** Accents of the liquid glass look. Shared by both themes. */
object Palette {
    val Violet = Color(0xFF7C5CFF)
    val Indigo = Color(0xFF4C6FFF)
    val Aqua = Color(0xFF31D8D0)
    val Mint = Color(0xFF5BF0B4)
    val Rose = Color(0xFFFF7AA8)
    val Amber = Color(0xFFFFC26B)

    val NightInk = Color(0xFF05070F)
    val NightDeep = Color(0xFF0A0F22)
    val DayMist = Color(0xFFF4F6FF)
    val DayDeep = Color(0xFFE6EBFF)
}

private val LightScheme = lightColorScheme(
    primary = Palette.Indigo,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFE2E7FF),
    onPrimaryContainer = Color(0xFF0B1445),
    secondary = Color(0xFF0E8F8C),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFD6F5F3),
    onSecondaryContainer = Color(0xFF00302F),
    tertiary = Color(0xFF8A44C9),
    onTertiary = Color.White,
    background = Palette.DayMist,
    onBackground = Color(0xFF0C1024),
    surface = Color(0xFFFFFFFF),
    onSurface = Color(0xFF0C1024),
    surfaceVariant = Color(0xFFE9EDFB),
    onSurfaceVariant = Color(0xFF444A66),
    outline = Color(0xFF9AA2C2),
    outlineVariant = Color(0xFFD4DAF0),
    error = Color(0xFFC62828),
    onError = Color.White,
    errorContainer = Color(0xFFFFDAD6),
    onErrorContainer = Color(0xFF410002),
)

private val DarkScheme = darkColorScheme(
    primary = Color(0xFF9C8CFF),
    onPrimary = Color(0xFF0B0724),
    primaryContainer = Color(0xFF2A2160),
    onPrimaryContainer = Color(0xFFE7E2FF),
    secondary = Color(0xFF5BF0DF),
    onSecondary = Color(0xFF00201E),
    secondaryContainer = Color(0xFF07403D),
    onSecondaryContainer = Color(0xFFB9FFF7),
    tertiary = Color(0xFFD9A6FF),
    onTertiary = Color(0xFF2A0A40),
    background = Palette.NightInk,
    onBackground = Color(0xFFECEEFF),
    surface = Color(0xFF0C1120),
    onSurface = Color(0xFFECEEFF),
    surfaceVariant = Color(0xFF171D31),
    onSurfaceVariant = Color(0xFFB7BEDC),
    outline = Color(0xFF3B4467),
    outlineVariant = Color(0xFF232B46),
    error = Color(0xFFFF8A8A),
    onError = Color(0xFF2A0505),
    errorContainer = Color(0xFF4A1010),
    onErrorContainer = Color(0xFFFFDAD6),
)

private val Base = Typography()

private val BaftTypography = Typography(
    displaySmall = Base.displaySmall.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.6).sp),
    headlineLarge = Base.headlineLarge.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.4).sp),
    headlineMedium = Base.headlineMedium.copy(fontWeight = FontWeight.SemiBold, letterSpacing = (-0.3).sp),
    titleLarge = Base.titleLarge.copy(fontWeight = FontWeight.SemiBold),
    titleMedium = Base.titleMedium.copy(fontWeight = FontWeight.Medium),
    labelLarge = Base.labelLarge.copy(fontWeight = FontWeight.Medium, letterSpacing = 0.2.sp),
    bodyMedium = Base.bodyMedium.copy(lineHeight = 22.sp),
)

/** True when the dark colours are active. Glass surfaces use it to pick their light or dark tint. */
val LocalDarkTheme = staticCompositionLocalOf { true }

@Composable
fun BaftTheme(dark: Boolean, content: @Composable () -> Unit) {
    CompositionLocalProvider(LocalDarkTheme provides dark) {
        MaterialTheme(
            colorScheme = if (dark) DarkScheme else LightScheme,
            typography = BaftTypography,
            content = content,
        )
    }
}
