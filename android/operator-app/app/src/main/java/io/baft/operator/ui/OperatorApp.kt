package io.baft.operator.ui

import android.app.Activity
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.ui.semantics.Role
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
import androidx.activity.compose.BackHandler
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
            LiquidBackdrop(Modifier.imePadding()) {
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
    val nav = rememberSaveable(saver = ShellNav.Saver) { ShellNav() }
    // Back closes the overlay and stays on the tab it covered; the tab is never a dead end.
    BackHandler(enabled = nav.overlayOpen) { nav.back() }
    Scaffold(
        containerColor = Color.Transparent,
        bottomBar = { GlassNavBar(selected = nav.tab, onSelect = { nav.selectTab(it) }) },
    ) { inner ->
        Box(Modifier.fillMaxSize().padding(inner)) {
            when (nav.overlay) {
                Overlay.ADD_SERVER -> AddServerScreen(
                    vm = vm,
                    onSaved = { nav.close() },
                    onBack = { nav.close() },
                )
                Overlay.INSTALL -> InstallScreen(vm = vm, onBack = { nav.close() })
                Overlay.TUNNELS -> TunnelsScreen(vm = vm, onBack = { nav.close() })
                Overlay.OPERATIONS -> OperationsScreen(vm)
                Overlay.FLEET -> FleetScreen(vm)
                Overlay.SECURITY -> SecurityScreen(vm)
                Overlay.ENGINES -> EnginesScreen(vm = vm, onBack = { nav.close() })
                Overlay.DIAGNOSTICS -> DiagnosticsScreen(vm = vm, onBack = { nav.close() })
                Overlay.NONE -> when (Tab.entries[nav.tab]) {
                    Tab.HOME -> HomeScreen(
                        vm = vm,
                        onOpenServers = { nav.selectTab(Tab.SERVERS.ordinal) },
                        onOpenLogs = { nav.selectTab(Tab.LOGS.ordinal) },
                        onTunnels = { nav.open(Overlay.TUNNELS) },
                        onDiagnostics = { nav.open(Overlay.DIAGNOSTICS) },
                        onOpenInstall = { nav.open(Overlay.INSTALL) },
                    )
                    Tab.SERVERS -> ServersScreen(
                        vm = vm,
                        onAddServer = { nav.open(Overlay.ADD_SERVER) },
                        onOpenHome = { nav.selectTab(Tab.HOME.ordinal) },
                    )
                    Tab.TERMINAL -> TerminalScreen(vm)
                    Tab.LOGS -> LogsScreen(vm)
                    Tab.MANAGEMENT -> ManagementScreen(
                        vm = vm,
                        onOpenOperations = { nav.open(Overlay.OPERATIONS) },
                        onOpenFleet = { nav.open(Overlay.FLEET) },
                        onOpenSecurity = { nav.open(Overlay.SECURITY) },
                    )
                    Tab.SETTINGS -> SettingsScreen(
                        vm = vm,
                        onOpenInstall = { nav.open(Overlay.INSTALL) },
                        onOpenTunnels = { nav.open(Overlay.TUNNELS) },
                        onOpenEngines = { nav.open(Overlay.ENGINES) },
                        onOpenDiagnostics = { nav.open(Overlay.DIAGNOSTICS) },
                    )
                }
            }
        }
    }
}

@Composable
private fun GlassNavBar(selected: Int, onSelect: (Int) -> Unit) {
    val strings = LocalStrings.current
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(24.dp)
    val tools = listOf(Tab.SETTINGS, Tab.TERMINAL, Tab.LOGS)
    var expanded by remember { mutableStateOf(false) }
    Row(Modifier.navigationBarsPadding().padding(horizontal = 16.dp, vertical = 8.dp)
        .fillMaxWidth().clip(shape).background(colors.surface)
        .border(1.dp, colors.outlineVariant, shape).padding(5.dp)) {
        listOf(Tab.HOME, Tab.SERVERS, Tab.MANAGEMENT, null).forEach { tab ->
            val active = tab?.ordinal == selected || (tab == null && Tab.entries[selected] in tools)
            val tint = if (active) colors.onPrimaryContainer else colors.onSurfaceVariant
            Box(Modifier.weight(1f)) {
                Column(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(19.dp))
                        .background(if (active) colors.primaryContainer else Color.Transparent)
                        .selectable(active, role = Role.Tab) {
                            if (tab == null) expanded = true else onSelect(tab.ordinal)
                        }.heightIn(min = 60.dp).padding(vertical = 7.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    GlyphIcon(tab?.glyph ?: Glyph.Settings, tint = tint)
                    Text(tab?.label?.invoke(strings) ?: strings.toolsMenu, color = tint,
                        style = MaterialTheme.typography.labelMedium)
                }
                if (tab == null) {
                    androidx.compose.material3.DropdownMenu(expanded, { expanded = false },
                        containerColor = colors.surface) {
                        tools.forEach { tool ->
                            androidx.compose.material3.DropdownMenuItem(
                                text = { Text(tool.label(strings)) },
                                leadingIcon = { GlyphIcon(tool.glyph) },
                                onClick = { expanded = false; onSelect(tool.ordinal) })
                        }
                    }
                }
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
