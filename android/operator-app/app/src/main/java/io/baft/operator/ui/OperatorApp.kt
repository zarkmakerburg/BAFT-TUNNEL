package io.baft.operator.ui

import android.app.Activity
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.lifecycle.viewmodel.compose.viewModel
import io.baft.operator.core.Lang
import io.baft.operator.core.ThemeMode
import io.baft.operator.ui.i18n.LocalLang
import io.baft.operator.ui.i18n.LocalStrings
import io.baft.operator.ui.i18n.Strings
import io.baft.operator.ui.i18n.stringsFor
import io.baft.operator.ui.theme.BaftTheme
import io.baft.operator.ui.theme.Glyph
import io.baft.operator.ui.theme.GlyphIcon
import io.baft.operator.ui.theme.LiquidBackdrop
import io.baft.operator.ui.theme.LocalDarkTheme
import io.baft.operator.ui.theme.Palette

private enum class Tab(val glyph: Glyph, val label: (Strings) -> String) {
    HOME(Glyph.Home, { it.tabHome }),
    SERVERS(Glyph.Server, { it.tabServers }),
    TERMINAL(Glyph.Terminal, { it.tabTerminal }),
    LOGS(Glyph.Logs, { it.tabLogs }),
    MANAGEMENT(Glyph.Shield, { it.tabManagement }),
    SETTINGS(Glyph.Settings, { it.tabSettings }),
}

private enum class Overlay { NONE, ADD_SERVER, INSTALL, TUNNELS, OPERATIONS, FLEET, SECURITY }

@Composable
fun OperatorApp(vm: OperatorViewModel = viewModel()) {
    val dark = when (vm.themeMode) {
        ThemeMode.SYSTEM -> isSystemInDarkTheme()
        ThemeMode.LIGHT -> false
        ThemeMode.DARK -> true
    }
    val lang: Lang = vm.lang

    BaftTheme(dark = dark) {
        OperatorLocale(lang) {
            SystemBars(dark)
            LiquidBackdrop {
                if (vm.profiles.isEmpty()) {
                    LoginScreen(vm = vm, onSignedIn = {})
                } else {
                    Shell(vm)
                }
            }
            ConnectionTrustDialog(vm)
        }
    }
}

/**
 * The one place that turns a language into its strings and its layout direction. Every screen is
 * rendered inside it, so a right-to-left language reaches the whole app and an emulator test can
 * read the same decision the app makes.
 */
@Composable
fun OperatorLocale(lang: Lang, content: @Composable () -> Unit) {
    val strings = remember(lang) { stringsFor(lang) }
    CompositionLocalProvider(
        LocalStrings provides strings,
        LocalLang provides lang,
        LocalLayoutDirection provides if (lang.isRtl) LayoutDirection.Rtl else LayoutDirection.Ltr,
        content = content,
    )
}

@Composable
private fun Shell(vm: OperatorViewModel) {
    var tab by rememberSaveable { mutableIntStateOf(0) }
    var overlay by rememberSaveable { mutableStateOf(Overlay.NONE) }
    Scaffold(
        containerColor = Color.Transparent,
        bottomBar = { GlassNavBar(selected = tab, onSelect = { tab = it }) },
    ) { inner ->
        Box(Modifier.fillMaxSize().padding(inner)) {
            when (overlay) {
                Overlay.ADD_SERVER -> AddServerScreen(
                    vm = vm,
                    onSaved = { overlay = Overlay.NONE },
                    onBack = { overlay = Overlay.NONE },
                )
                Overlay.INSTALL -> InstallScreen(vm = vm, onBack = { overlay = Overlay.NONE })
                Overlay.TUNNELS -> TunnelsScreen(vm = vm, onBack = { overlay = Overlay.NONE })
                Overlay.OPERATIONS -> OperationsScreen(vm)
                Overlay.FLEET -> FleetScreen(vm)
                Overlay.SECURITY -> SecurityScreen(vm)
                Overlay.NONE -> when (Tab.entries[tab]) {
                    Tab.HOME -> HomeScreen(
                        vm = vm,
                        onOpenServers = { tab = Tab.SERVERS.ordinal },
                        onOpenLogs = { tab = Tab.LOGS.ordinal },
                        onOpenInstall = { overlay = Overlay.INSTALL },
                    )
                    Tab.SERVERS -> ServersScreen(
                        vm = vm,
                        onAddServer = { overlay = Overlay.ADD_SERVER },
                        onOpenHome = { tab = Tab.HOME.ordinal },
                    )
                    Tab.TERMINAL -> TerminalScreen(vm)
                    Tab.LOGS -> LogsScreen(vm)
                    Tab.MANAGEMENT -> ManagementScreen(
                        vm = vm,
                        onOpenOperations = { overlay = Overlay.OPERATIONS },
                        onOpenFleet = { overlay = Overlay.FLEET },
                        onOpenSecurity = { overlay = Overlay.SECURITY },
                    )
                    Tab.SETTINGS -> SettingsScreen(
                        vm = vm,
                        onOpenInstall = { overlay = Overlay.INSTALL },
                        onOpenTunnels = { overlay = Overlay.TUNNELS },
                    )
                }
            }
        }
    }
}

@Composable
private fun GlassNavBar(selected: Int, onSelect: (Int) -> Unit) {
    val strings = LocalStrings.current
    val dark = LocalDarkTheme.current
    val shape = RoundedCornerShape(26.dp)
    Row(
        modifier = Modifier
            .navigationBarsPadding()
            .padding(horizontal = 16.dp, vertical = 10.dp)
            .fillMaxWidth()
            .clip(shape)
            .background(
                if (dark) Color(0xFF0B1020).copy(alpha = 0.72f) else Color.White.copy(alpha = 0.80f),
            )
            .border(1.dp, Color.White.copy(alpha = if (dark) 0.16f else 0.85f), shape)
            .padding(6.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Tab.entries.forEachIndexed { index, item ->
            val active = index == selected
            Column(
                modifier = Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(20.dp))
                    .background(
                        if (active) {
                            Brush.horizontalGradient(listOf(Palette.Indigo, Palette.Violet))
                        } else {
                            Brush.horizontalGradient(listOf(Color.Transparent, Color.Transparent))
                        },
                    )
                    .clickable { onSelect(index) }
                    .padding(vertical = 7.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                GlyphIcon(
                    glyph = item.glyph,
                    tint = if (active) Color.White else MaterialTheme.colorScheme.onSurfaceVariant,
                    stroke = 1.6.dp,
                )
                Text(
                    text = item.label(strings),
                    style = MaterialTheme.typography.labelSmall,
                    color = if (active) Color.White else MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun SystemBars(dark: Boolean) {
    val view = LocalView.current
    val context = LocalContext.current
    if (view.isInEditMode) return
    SideEffect {
        val window = (context as? Activity)?.window ?: return@SideEffect
        val controller = WindowCompat.getInsetsController(window, view)
        controller.isAppearanceLightStatusBars = !dark
        controller.isAppearanceLightNavigationBars = !dark
    }
}
