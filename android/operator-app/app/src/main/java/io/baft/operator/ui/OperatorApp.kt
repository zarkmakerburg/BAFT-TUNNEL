package io.baft.operator.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel

private val TABS = listOf(
    "Dashboard",
    "Servers",
    "Add server",
    "Install",
    "Tunnels",
    "Logs",
    "Terminal",
    "Settings",
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun OperatorApp(vm: OperatorViewModel = viewModel()) {
    var tab by remember { mutableIntStateOf(0) }
    Scaffold(topBar = { TopAppBar(title = { Text("BAFT Operator") }) }) { inner ->
        Column(modifier = Modifier.fillMaxSize().padding(inner)) {
            ScrollableTabRow(selectedTabIndex = tab, edgePadding = 0.dp) {
                TABS.forEachIndexed { index, label ->
                    Tab(
                        selected = index == tab,
                        onClick = { tab = index },
                        text = { Text(label) },
                    )
                }
            }
            when (tab) {
                0 -> DashboardScreen(vm, onOpenServers = { tab = 1 }, onOpenLogs = { tab = 5 })
                1 -> ServersScreen(vm, onAddServer = { tab = 2 })
                2 -> AddServerScreen(vm, onSaved = { tab = 1 })
                3 -> InstallScreen()
                4 -> TunnelsScreen(vm)
                5 -> LogsScreen(vm)
                6 -> TerminalScreen(vm)
                else -> SettingsScreen(vm)
            }
        }
    }
}
