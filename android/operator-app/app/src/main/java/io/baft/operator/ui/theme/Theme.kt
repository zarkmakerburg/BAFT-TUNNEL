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

import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import io.baft.operator.R

object Palette {
    val Indigo @Composable get() = MaterialTheme.colorScheme.primary
    val Violet @Composable get() = MaterialTheme.colorScheme.tertiary
    val Aqua @Composable get() = MaterialTheme.colorScheme.primary
    val Mint @Composable get() = MaterialTheme.colorScheme.secondary
    val Rose @Composable get() = MaterialTheme.colorScheme.error
    val Amber @Composable get() = MaterialTheme.colorScheme.tertiary
}

private val LightScheme = lightColorScheme(
    primary = Color(0xFF74440E), onPrimary = Color.White,
    secondary = Color(0xFF804122), tertiary = Color(0xFF794418),
    background = Color(0xFFF9F4ED), surface = Color(0xFFFFFBF6),
    onSurface = Color(0xFF281D16), onBackground = Color(0xFF281D16),
    surfaceVariant = Color(0xFFF1E7DB), onSurfaceVariant = Color(0xFF605246),
    primaryContainer = Color(0xFFF8DFC2), onPrimaryContainer = Color(0xFF49260B),
    secondaryContainer = Color(0xFFF0DAC2), onSecondaryContainer = Color(0xFF412411),
    outline = Color(0xFF887666), outlineVariant = Color(0xFFDACABA),
    surfaceContainerHigh = Color(0xFFFFF8F1), surfaceContainer = Color(0xFFF7EFE7),
)

private val DarkScheme = darkColorScheme(
    primary = Color(0xFFF3D497), onPrimary = Color(0xFF281D16),
    secondary = Color(0xFFF6CE8F), onSecondary = Color(0xFF281D16),
    tertiary = Color(0xFFE5A27C), onTertiary = Color(0xFF281D16),
    background = Color(0xFF111111), surface = Color(0xFF292522),
    onSurface = Color(0xFFFFF7E9), onBackground = Color(0xFFFFF7E9),
    surfaceVariant = Color(0xFF302B27), onSurfaceVariant = Color(0xFFCBC1B7),
    primaryContainer = Color(0xFF56412F), onPrimaryContainer = Color(0xFFFFE6B8),
    secondaryContainer = Color(0xFF503B2B), onSecondaryContainer = Color(0xFFFFE5BF),
    outline = Color(0xFFAD9783), outlineVariant = Color(0xFF605245),
    surfaceContainerHigh = Color(0xFF332E29), surfaceContainer = Color(0xFF282522),
    surfaceContainerLow = Color(0xFF211E1A), surfaceContainerHighest = Color(0xFF44382D),
    error = Color(0xFFFFA18D),
)

private val Vazir = FontFamily(
    Font(R.font.vazir_medium, FontWeight.Medium),
    Font(R.font.vazir_semibold, FontWeight.SemiBold),
    Font(R.font.vazir_bold, FontWeight.Bold),
    Font(R.font.vazir_extrabold, FontWeight.ExtraBold),
)
private val Base = Typography()
private val BaftTypography = Typography(
    displayLarge = Base.displayLarge.copy(fontFamily = Vazir, fontWeight = FontWeight.ExtraBold, letterSpacing = 0.sp),
    displayMedium = Base.displayMedium.copy(fontFamily = Vazir, fontWeight = FontWeight.ExtraBold, letterSpacing = 0.sp),
    displaySmall = Base.displaySmall.copy(fontFamily = Vazir, fontWeight = FontWeight.ExtraBold, letterSpacing = 0.sp),
    headlineLarge = Base.headlineLarge.copy(fontFamily = Vazir, fontWeight = FontWeight.ExtraBold, letterSpacing = 0.sp),
    headlineMedium = Base.headlineMedium.copy(fontFamily = Vazir, fontWeight = FontWeight.ExtraBold, letterSpacing = 0.sp),
    headlineSmall = Base.headlineSmall.copy(fontFamily = Vazir, fontWeight = FontWeight.ExtraBold, letterSpacing = 0.sp),
    titleLarge = Base.titleLarge.copy(fontFamily = Vazir, fontWeight = FontWeight.Bold, letterSpacing = 0.sp),
    titleMedium = Base.titleMedium.copy(fontFamily = Vazir, fontWeight = FontWeight.Bold, letterSpacing = 0.sp),
    titleSmall = Base.titleSmall.copy(fontFamily = Vazir, fontWeight = FontWeight.Bold, letterSpacing = 0.sp),
    bodyLarge = Base.bodyLarge.copy(fontFamily = Vazir, fontWeight = FontWeight.Medium, letterSpacing = 0.sp),
    bodyMedium = Base.bodyMedium.copy(fontFamily = Vazir, fontWeight = FontWeight.Medium, letterSpacing = 0.sp),
    bodySmall = Base.bodySmall.copy(fontFamily = Vazir, fontWeight = FontWeight.Medium, letterSpacing = 0.sp),
    labelLarge = Base.labelLarge.copy(fontFamily = Vazir, fontWeight = FontWeight.SemiBold, letterSpacing = 0.sp),
    labelMedium = Base.labelMedium.copy(fontFamily = Vazir, fontWeight = FontWeight.SemiBold, letterSpacing = 0.sp),
    labelSmall = Base.labelSmall.copy(fontFamily = Vazir, fontWeight = FontWeight.SemiBold, letterSpacing = 0.sp),
)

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
