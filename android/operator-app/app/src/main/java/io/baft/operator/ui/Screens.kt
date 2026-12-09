package io.baft.operator.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import io.baft.operator.core.FieldError
import io.baft.operator.core.HostKeyPin
import io.baft.operator.core.LocalForwardPlan
import io.baft.operator.core.ServerProfile
import java.util.UUID

@Composable
private fun Screen(content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
        content = content,
    )
}

@Composable
private fun Heading(text: String) {
    Text(text = text, style = MaterialTheme.typography.titleLarge)
}

@Composable
private fun Note(text: String) {
    Text(text = text, style = MaterialTheme.typography.bodySmall)
}

@Composable
private fun Unknown(label: String, value: String?) {
    Text(text = "$label: ${value ?: "unknown"}", style = MaterialTheme.typography.bodyMedium)
}

@Composable
fun DashboardScreen(
    vm: OperatorViewModel,
    onOpenServers: () -> Unit,
    onOpenLogs: () -> Unit,
) {
    val profile = vm.selected
    val connection = vm.connection
    val report = vm.agent.report
    Screen {
        Heading("Dashboard")
        Card {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (profile == null) {
                    Text("No server profile yet.")
                    Button(onClick = onOpenServers) { Text("Open servers") }
                } else {
                    Text("${profile.name} (${profile.user}@${profile.host}:${profile.sshPort})")
                    Unknown("Connection", connection.phase.name.lowercase())
                    Unknown("Agent forward", connection.localPort?.let { "127.0.0.1:$it" })
                    Unknown("Host key", connection.hostKey)
                    connection.message?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = { vm.connect() }) { Text("Connect") }
                        OutlinedButton(onClick = { vm.refreshAgent() }) { Text("Read agent") }
                        OutlinedButton(onClick = { vm.disconnect() }) { Text("Disconnect") }
                    }
                }
            }
        }
        Card {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("Agent status", style = MaterialTheme.typography.titleMedium)
                Unknown("Agent version", report?.version)
                Unknown("Engine", report?.engine)
                Unknown("Listener accepting", report?.listenerAccepting?.toString())
                Unknown("Tunnel state", report?.tunnelState)
                if (report != null) {
                    Note(if (report.setupPending) "The Agent answered before setup." else "Read from /v1/status through the SSH forward.")
                    report.warnings.forEach { Text("- $it") }
                }
                vm.agent.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                Unknown("Read at", vm.agent.fetchedAt)
            }
        }
        OutlinedButton(onClick = onOpenLogs) { Text("Open logs") }
        Note("The app is a client only. It does not run a tunnel engine and it opens no public port.")
    }
}

@Composable
fun ServersScreen(vm: OperatorViewModel, onAddServer: () -> Unit) {
    Screen {
        Heading("Servers")
        Button(onClick = onAddServer) { Text("Add server") }
        if (vm.profiles.isEmpty()) Note("No saved server.")
        vm.profiles.forEach { profile ->
            Card {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(profile.name, style = MaterialTheme.typography.titleMedium)
                    Text("${profile.user}@${profile.host}:${profile.sshPort}")
                    Note("host key ${profile.hostKeyPin.display}")
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = { vm.select(profile.id) }) {
                            Text(if (vm.selectedId == profile.id) "Selected" else "Select")
                        }
                        TextButton(onClick = { vm.deleteProfile(profile.id) }) { Text("Delete") }
                    }
                }
            }
        }
        if (vm.selected != null) {
            HorizontalDivider()
            Button(onClick = { vm.connect() }) { Text("Connect to ${vm.selected?.name}") }
            Note("The SSH key, passphrase and Agent token stay in Keystore-sealed storage.")
        }
    }
}

@Composable
fun AddServerScreen(vm: OperatorViewModel, onSaved: () -> Unit) {
    val profileId = remember { UUID.randomUUID().toString() }
    var name by remember { mutableStateOf("") }
    var host by remember { mutableStateOf("") }
    var sshPort by remember { mutableStateOf("22") }
    var user by remember { mutableStateOf("root") }
    var pinText by remember { mutableStateOf("") }
    var privateKey by remember { mutableStateOf("") }
    var passphrase by remember { mutableStateOf("") }
    var agentToken by remember { mutableStateOf("") }
    var localPort by remember { mutableStateOf("0") }
    var errors by remember { mutableStateOf<List<FieldError>>(emptyList()) }

    Screen {
        Heading("Add server")
        Note("There is no trust-on-first-use. Read the host key on the server console and paste it here before the first connection.")
        OutlinedTextField(
            value = name,
            onValueChange = { name = it },
            label = { Text("Name") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = host,
            onValueChange = { host = it },
            label = { Text("Host or address") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = sshPort,
            onValueChange = { sshPort = it },
            label = { Text("SSH port") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = user,
            onValueChange = { user = it },
            label = { Text("User") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = pinText,
            onValueChange = { pinText = it },
            label = { Text("Host key pin (known_hosts line or SHA256:...)") },
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = privateKey,
            onValueChange = { privateKey = it },
            label = { Text("Private key (OpenSSH or PEM)") },
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = passphrase,
            onValueChange = { passphrase = it },
            label = { Text("Key passphrase (optional)") },
            visualTransformation = PasswordVisualTransformation(),
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = agentToken,
            onValueChange = { agentToken = it },
            label = { Text("Agent API token") },
            visualTransformation = PasswordVisualTransformation(),
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = localPort,
            onValueChange = { localPort = it },
            label = { Text("Local forward port (0 = ask the system)") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            modifier = Modifier.fillMaxWidth(),
        )
        errors.forEach { error ->
            Text("${error.field}: ${error.message}", color = MaterialTheme.colorScheme.error)
        }
        Button(onClick = {
            val pin = HostKeyPin.parse(pinText)
            if (pin == null) {
                errors = listOf(
                    FieldError("hostKeyPin", "paste the known_hosts line or an SHA256 fingerprint"),
                )
                return@Button
            }
            val profile = ServerProfile(
                id = profileId,
                name = name.trim(),
                host = host.trim(),
                sshPort = sshPort.trim().toIntOrNull() ?: 0,
                user = user.trim(),
                hostKeyPin = pin,
                privateKeyPem = privateKey,
                passphrase = passphrase.ifEmpty { null },
                agentToken = agentToken,
                localForwardPort = localPort.trim().toIntOrNull() ?: -1,
            )
            errors = vm.saveProfile(profile)
            if (errors.isEmpty()) onSaved()
        }) { Text("Save server") }
        Note("The forwarded target is always ${LocalForwardPlan.TARGET_HOST}:${LocalForwardPlan.AGENT_PORT}.")
    }
}

@Composable
fun InstallScreen() {
    Screen {
        Heading("Install BAFT")
        Text("Not implemented in this build.", style = MaterialTheme.typography.titleMedium)
        Note("No install command is sent from this build, and no install is claimed. The install path must refuse an unsigned or unmatched artifact, and it must not store a permanent sudo password.")
        Note("The actions here will be: prepare the release asset, verify the signature and the SHA-256 on the server, install through the official installer, then read the result back.")
    }
}

@Composable
fun TunnelsScreen(vm: OperatorViewModel) {
    val report = vm.agent.report
    Screen {
        Heading("Tunnels")
        Unknown("Tunnel state", report?.tunnelState)
        Unknown("Engine", report?.engine)
        Unknown("Read at", vm.agent.fetchedAt)
        vm.agent.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        if (report == null) {
            Note("No Agent report yet. Connect to a server and tap Read agent on the Dashboard.")
        } else {
            Note("This build shows the tunnel state from /v1/status. A list of tunnels with per-tunnel actions is not implemented.")
            report.warnings.forEach { Text("- $it") }
        }
    }
}

@Composable
fun LogsScreen(vm: OperatorViewModel) {
    Screen {
        Heading("Logs and troubleshooting")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = { vm.refreshAgent() }) { Text("Read agent") }
            TextButton(onClick = { vm.clearLog() }) { Text("Clear") }
        }
        Note("Secrets are removed before a line reaches this list.")
        if (vm.log.isEmpty()) {
            Note("No log line yet.")
        } else {
            Text(
                text = vm.log.joinToString("\n"),
                fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

@Composable
fun TerminalScreen(vm: OperatorViewModel) {
    var command by remember { mutableStateOf("") }
    Screen {
        Heading("SSH terminal")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { vm.openTerminal() }) { Text("Open shell") }
            OutlinedButton(onClick = { vm.closeShell() }) { Text("Close") }
        }
        Text(
            text = vm.terminal.ifEmpty { "No terminal output." },
            fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodySmall,
            modifier = Modifier.fillMaxWidth().height(260.dp),
        )
        OutlinedTextField(
            value = command,
            onValueChange = { command = it },
            label = { Text("Input") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = {
                vm.sendTerminal(command + "\n")
                command = ""
            }) { Text("Send") }
        }
        Note("The shell runs on the server through the SSH session. Terminal resize is wired but not yet proven on a device.")
    }
}

@Composable
fun SettingsScreen(vm: OperatorViewModel) {
    Screen {
        Heading("Settings")
        Unknown("Agent endpoint", "${LocalForwardPlan.TARGET_HOST}:${LocalForwardPlan.AGENT_PORT}")
        Unknown("Local bind", LocalForwardPlan.BIND_HOST)
        Note("The Agent address is fixed on purpose. The app never asks for a public address and never opens a new port.")
        Note("The Agent API needs its bearer token. This build asks for the token in the Add server form; reading it from the server is not implemented yet.")
        HorizontalDivider()
        OutlinedButton(onClick = { vm.deleteAllData() }) { Text("Delete all local data") }
        Note("This removes the sealed profile file and closes the connection.")
    }
}
