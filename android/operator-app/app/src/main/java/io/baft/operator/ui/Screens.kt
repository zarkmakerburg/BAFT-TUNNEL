package io.baft.operator.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.safeDrawingPadding
import io.baft.operator.core.Lang
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import io.baft.operator.core.FieldError
import io.baft.operator.core.HostKeyPin
import io.baft.operator.core.HostTunnel
import io.baft.operator.core.InstallGuide
import io.baft.operator.core.LifecycleAction
import io.baft.operator.core.LocalForwardPlan
import io.baft.operator.core.ServerProfile
import io.baft.operator.ui.i18n.LocalStrings
import io.baft.operator.ui.i18n.Strings
import io.baft.operator.ui.theme.GlassButton
import io.baft.operator.ui.theme.GlassCard
import io.baft.operator.ui.theme.GlassField
import io.baft.operator.ui.theme.GlassPill
import io.baft.operator.ui.theme.GlassPrimaryButton
import io.baft.operator.ui.theme.GlassSegmented
import io.baft.operator.ui.theme.Glyph
import io.baft.operator.ui.theme.GlyphIcon
import io.baft.operator.ui.theme.LocalDarkTheme
import io.baft.operator.ui.theme.Palette
import io.baft.operator.ui.theme.StatTile
import java.util.UUID
import kotlinx.coroutines.delay

@Composable
internal fun scrollScreen(content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
        content = content,
    )
}

@Composable
internal fun Header(
    title: String,
    subtitle: String? = null,
    onBack: (() -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (onBack != null) {
            Box(
                modifier = Modifier
                    .size(48.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(MaterialTheme.colorScheme.surface.copy(alpha = 0.35f))
                    .border(1.dp, MaterialTheme.colorScheme.outline.copy(alpha = 0.35f), RoundedCornerShape(14.dp))
                    .clickable(onClickLabel = LocalStrings.current.actionBack, onClick = onBack),
                contentAlignment = Alignment.Center,
            ) {
                GlyphIcon(Glyph.Back, tint = MaterialTheme.colorScheme.onSurface)
            }
        }
        Column(Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.headlineMedium,
                color = MaterialTheme.colorScheme.onBackground,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (subtitle != null) {
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        trailing?.invoke()
    }
}

private fun messageFor(field: String, strings: Strings): String = when (field) {
    "name" -> strings.errorName
    "host" -> strings.errorHost
    "sshPort" -> strings.errorPort
    "user" -> strings.errorUser
    "password", "privateKeyPem" -> strings.errorCredential
    "localForwardPort" -> strings.errorLocalPort
    "hostKeyPin" -> strings.errorPin
    else -> strings.errorSave
}

@Composable
private fun ErrorNote(errors: List<FieldError>) {
    val strings = LocalStrings.current
    val messages = errors.map { messageFor(it.field, strings) }.distinct()
    if (messages.isEmpty()) return
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.error.copy(alpha = 0.14f))
            .border(1.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.35f), RoundedCornerShape(14.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        messages.forEach { message ->
            Text(
                text = message,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
            )
        }
    }
}

@Composable
fun LoginScreen(vm: OperatorViewModel, onSignedIn: () -> Unit) {
    val strings = LocalStrings.current
    Column(
        modifier = Modifier
            .fillMaxSize()
            .safeDrawingPadding().verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            GlyphIcon(Glyph.Lock, tint = Palette.Aqua)
            Text(strings.appName, modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onBackground)
            GlassButton(if (vm.lang == Lang.FA) "English" else "فارسی",
                onClick = { vm.setLanguage(if (vm.lang == Lang.FA) Lang.EN else Lang.FA) })
        }
        Text(strings.loginTitle, style = MaterialTheme.typography.headlineMedium, color = Palette.Aqua)
        Text(strings.loginSubtitle, style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant)
        ProfileForm(
            vm = vm,
            submitLabel = strings.signIn,
            onSaved = onSignedIn,
        )
        Text(
            text = strings.noteSealed,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun ProfileForm(
    vm: OperatorViewModel,
    submitLabel: String,
    onSaved: () -> Unit,
    onBack: (() -> Unit)? = null,
) {
    val strings = LocalStrings.current
    val profileId = remember { UUID.randomUUID().toString() }
    var name by remember { mutableStateOf("") }
    var host by remember { mutableStateOf("") }
    var sshPort by remember { mutableStateOf("22") }
    var user by remember { mutableStateOf("root") }
    var password by remember { mutableStateOf("") }
    var pinText by remember { mutableStateOf("") }
    var privateKey by remember { mutableStateOf("") }
    var passphrase by remember { mutableStateOf("") }
    var agentToken by remember { mutableStateOf("") }
    var localPort by remember { mutableStateOf("0") }
    var advanced by remember { mutableStateOf(false) }
    var showPassword by remember { mutableStateOf(false) }
    var errors by remember { mutableStateOf<List<FieldError>>(emptyList()) }

    fun submit() {
        val pin = pinText.trim().let { text -> if (text.isEmpty()) null else HostKeyPin.parse(text) }
        if (pinText.isNotBlank() && pin == null) {
            errors = listOf(FieldError("hostKeyPin", "pin"))
            return
        }
        val profile = ServerProfile(
            id = profileId,
            name = name.trim().ifEmpty { host.trim() },
            host = host.trim(),
            sshPort = sshPort.trim().toIntOrNull() ?: 0,
            user = user.trim(),
            hostKeyPin = pin,
            password = password.ifEmpty { null },
            privateKeyPem = privateKey.trim(),
            passphrase = passphrase.ifEmpty { null },
            agentToken = agentToken.trim(),
            localForwardPort = localPort.trim().ifEmpty { "0" }.toIntOrNull() ?: -1,
        )
        errors = vm.signIn(profile)
        if (errors.isEmpty()) onSaved()
    }

    GlassCard {
        if (onBack != null) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                GlyphIcon(Glyph.Back, tint = MaterialTheme.colorScheme.onSurface)
                Text(
                    text = strings.addServerTitle,
                    style = MaterialTheme.typography.titleLarge,
                )
            }
            Text(
                text = strings.addServerSubtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        GlassField(
            value = host,
            onValueChange = { host = it },
            label = strings.fieldServer,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            GlassField(
                value = user,
                onValueChange = { user = it },
                label = strings.fieldUser,
                modifier = Modifier.weight(1.35f),
            )
            GlassField(
                value = sshPort,
                onValueChange = { sshPort = it },
                label = strings.fieldPort,
                modifier = Modifier.weight(1f),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            )
        }
        GlassField(
            value = password,
            onValueChange = { password = it },
            label = strings.fieldPassword,
            visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            trailing = {
                Text(
                    text = if (showPassword) strings.hidePassword else strings.showPassword,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier
                        .padding(end = 12.dp)
                        .clickable { showPassword = !showPassword },
                )
            },
        )
        ErrorNote(errors)
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = if (advanced) strings.hideAdvanced else strings.showAdvanced,
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier
                    .clip(RoundedCornerShape(12.dp))
                    .clickable { advanced = !advanced }
                    .padding(horizontal = 6.dp, vertical = 8.dp),
            )
            Spacer(Modifier.weight(1f))
            Text(
                text = strings.optional,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        AnimatedVisibility(visible = advanced) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                GlassField(
                    value = name,
                    onValueChange = { name = it },
                    label = strings.fieldName,
                )
                GlassField(
                    value = pinText,
                    onValueChange = { pinText = it },
                    label = strings.fieldPin,
                    helper = strings.fieldPinHint,
                    singleLine = false,
                )
                GlassField(
                    value = agentToken,
                    onValueChange = { agentToken = it },
                    label = strings.fieldToken,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    helper = strings.fieldTokenHint,
                    visualTransformation = PasswordVisualTransformation(),
                )
                GlassField(
                    value = privateKey,
                    onValueChange = { privateKey = it },
                    label = strings.fieldKey,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    visualTransformation = PasswordVisualTransformation(),
                    helper = strings.fieldKeyHint,
                    singleLine = false,
                )
                GlassField(
                    value = passphrase,
                    onValueChange = { passphrase = it },
                    label = strings.fieldPassphrase,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    visualTransformation = PasswordVisualTransformation(),
                )
                GlassField(
                    value = localPort,
                    onValueChange = { localPort = it },
                    label = strings.fieldLocalPort,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
            }
        }
        GlassPrimaryButton(
            text = submitLabel,
            onClick = { submit() },
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
fun AddServerScreen(vm: OperatorViewModel, onSaved: () -> Unit, onBack: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Header(
            title = LocalStrings.current.addServerTitle,
            onBack = onBack,
        )
        ProfileForm(
            vm = vm,
            submitLabel = LocalStrings.current.saveServer,
            onSaved = onSaved,
            onBack = onBack,
        )
    }
}

@Composable
private fun statusText(vm: OperatorViewModel): Pair<String, Color> {
    val strings = LocalStrings.current
    return when (vm.connection.phase) {
        ConnectionState.Phase.CONNECTED -> strings.statusConnected to Palette.Mint
        ConnectionState.Phase.CONNECTING -> strings.statusConnecting to Palette.Amber
        ConnectionState.Phase.FAILED -> strings.statusFailed to Palette.Rose
        ConnectionState.Phase.DISCONNECTED -> strings.statusDisconnected to MaterialTheme.colorScheme.onSurfaceVariant
    }
}

@Composable
fun HomeScreen(
    vm: OperatorViewModel,
    onOpenServers: () -> Unit,
    onOpenLogs: () -> Unit,
    onTunnels: () -> Unit,
    onDiagnostics: () -> Unit,
    onOpenInstall: () -> Unit,
) {
    val strings = LocalStrings.current
    val profile = vm.selected
    val connection = vm.connection
    val report = vm.agent.report
    scrollScreen {
        Header(title = strings.tabHome, subtitle = strings.homeSubtitle)
        if (profile == null) {
            GlassCard {
                Text(strings.noServerTitle, style = MaterialTheme.typography.titleLarge)
                Text(
                    strings.noServerBody,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                GlassPrimaryButton(
                    text = strings.addServer,
                    onClick = onOpenServers,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        } else {
            val online = connection.phase == ConnectionState.Phase.CONNECTED
            val pending = connection.phase == ConnectionState.Phase.CONNECTING
            GlassCard {
                Row(Modifier.fillMaxWidth().clickable(onClickLabel = strings.tabServers, onClick = onOpenServers),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Column(Modifier.weight(1f)) {
                        Text(profile.name, style = MaterialTheme.typography.titleLarge)
                        Text("${profile.user}@${profile.host}:${profile.sshPort}",
                            style = MaterialTheme.typography.bodySmall.copy(textDirection = androidx.compose.ui.text.style.TextDirection.Ltr),
                            color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    val (label, accent) = statusText(vm)
                    GlassPill(label, accent)
                }
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    androidx.compose.runtime.key(profile.id) { ConnectionBadge(connection.phase) }
                }
                connection.message?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
            GlassPrimaryButton(
                text = if (pending) strings.statusConnecting else if (online) strings.actionDisconnect else strings.actionConnect,
                onClick = { if (online) vm.disconnect() else vm.connect() },
                enabled = !pending && !vm.busy, modifier = Modifier.fillMaxWidth(), disconnect = online,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                GlassButton(strings.tunnelsTitle, onTunnels, Modifier.weight(1f))
                GlassButton(strings.diagLabel, onDiagnostics, Modifier.weight(1f))
            }
            GlassCard {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    StatTile(
                        label = strings.labelLocalForward,
                        value = connection.localPort?.let { "127.0.0.1:$it" } ?: strings.unknown,
                        accent = Palette.Aqua,
                        modifier = Modifier.weight(1f),
                    )
                    StatTile(
                        label = strings.labelTunnel,
                        value = report?.tunnelState ?: strings.unknown,
                        accent = Palette.Violet,
                        modifier = Modifier.weight(1f),
                    )
                }
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        strings.labelHostKey,
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                        SelectionContainer {
                            Text(connection.hostKey ?: profile.hostKeyPin?.display ?: strings.unknown,
                                style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace)
                        }
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    GlassButton(
                        text = strings.actionReadAgent,
                        enabled = online && connection.localPort != null && !vm.busy,
                        onClick = { vm.refreshAgent() },
                        modifier = Modifier.weight(1f),
                        accent = Palette.Aqua,
                    )
                    GlassButton(
                        text = strings.actionOpenLogs,
                        onClick = onOpenLogs,
                        modifier = Modifier.weight(1f),
                        accent = Palette.Violet,
                    )
                }
            }
            GlassCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    GlyphIcon(Glyph.Shield, tint = Palette.Violet)
                    Text(strings.agentTitle, style = MaterialTheme.typography.titleMedium)
                }
                if (report == null) {
                    Text(
                        strings.agentEmpty,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        StatTile(
                            label = strings.labelAgentVersion,
                            value = report.version ?: strings.unknown,
                            accent = Palette.Aqua,
                            modifier = Modifier.weight(1f),
                        )
                        StatTile(
                            label = strings.labelEngine,
                            value = report.engine ?: strings.unknown,
                            accent = Palette.Violet,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        StatTile(
                            label = strings.labelListener,
                            value = report.listenerAccepting?.toString() ?: strings.unknown,
                            accent = Palette.Mint,
                            modifier = Modifier.weight(1f),
                        )
                        StatTile(
                            label = strings.labelReadAt,
                            value = vm.agent.fetchedAt ?: strings.unknown,
                            accent = Palette.Amber,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
                vm.agent.error?.let { error ->
                    Text(
                        text = error,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                    GlassButton(
                        text = strings.installTitle,
                        onClick = onOpenInstall,
                        modifier = Modifier.fillMaxWidth(),
                        accent = Palette.Amber,
                    )
                }
                if (report != null && report.warnings.isNotEmpty()) {
                    HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.3f))
                    Text(strings.warnings, style = MaterialTheme.typography.labelLarge)
                    report.warnings.forEach { warning ->
                        Text(
                            text = "- $warning",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            Text(
                text = strings.clientNote,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
fun ServersScreen(vm: OperatorViewModel, onAddServer: () -> Unit, onOpenHome: () -> Unit) {
    val strings = LocalStrings.current
    scrollScreen {
        Header(
            title = strings.tabServers,
            subtitle = strings.serversBody,
            trailing = {
                Box(
                    modifier = Modifier
                        .size(48.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(MaterialTheme.colorScheme.primary)
                        .clickable(onClickLabel = strings.addServer, onClick = onAddServer),
                    contentAlignment = Alignment.Center,
                ) {
                    GlyphIcon(Glyph.Plus, tint = MaterialTheme.colorScheme.onPrimary, stroke = 2.dp)
                }
            },
        )
        if (vm.profiles.isEmpty()) {
            GlassCard {
                Text(
                    text = strings.serversEmpty,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                GlassPrimaryButton(
                    text = strings.addServer,
                    onClick = onAddServer,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
        var query by remember { mutableStateOf("") }
        var pendingRemoval by remember { mutableStateOf<String?>(null) }
        val matches = vm.profiles.filter { it.matchesQuery(query) }
        if (vm.profiles.size > 1 || query.isNotEmpty()) {
            GlassField(query, { query = it }, strings.searchNodes)
            if (matches.isEmpty()) Text(strings.noResults)
        }
        vm.profiles.firstOrNull { it.id == pendingRemoval }?.let { target ->
            ConfirmRemoval(strings.removeNode + "\n" + target.name + "\n" +
                target.user + "@" + target.host + ":" + target.sshPort, strings.actionDelete,
                { pendingRemoval = null }, { pendingRemoval = null; vm.deleteProfile(target.id) })
        }
        matches.forEach { profile ->
            val active = vm.selectedId == profile.id
            GlassCard(
                contentPadding = PaddingValues(16.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    GlyphIcon(
                        Glyph.Server,
                        tint = if (active) Palette.Aqua else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    val flag = io.baft.operator.core.CountryCodes.flag(profile.countryOverride.ifBlank { null })
                    if (flag.isNotBlank()) {
                        Text(text = flag, style = MaterialTheme.typography.titleMedium)
                    }
                    Column(Modifier.weight(1f)) {
                        Text(
                            text = profile.name,
                            style = MaterialTheme.typography.titleMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = "${profile.user}@${profile.host}:${profile.sshPort}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (active) {
                        GlyphIcon(Glyph.Check, tint = Palette.Mint)
                    }
                }
                Text(
                    text = profile.hostKeyPin?.display ?: strings.unknown,
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    GlassButton(
                        text = if (active) strings.actionSelected else strings.actionSelect,
                        onClick = {
                            vm.select(profile.id)
                            onOpenHome()
                        },
                        modifier = Modifier.weight(1f),
                        accent = Palette.Indigo,
                    )
                    GlassButton(
                        text = strings.actionDelete,
                        onClick = { pendingRemoval = profile.id },
                        modifier = Modifier.weight(1f),
                        accent = Palette.Rose,
                    )
                }
            }
        }
        if (vm.selected != null && matches.any { it.id == vm.selectedId } &&
            vm.connection.phase != ConnectionState.Phase.CONNECTED) {
            GlassButton(
                enabled = !vm.busy && vm.connection.phase != ConnectionState.Phase.CONNECTING,
                text = "${strings.actionConnect} ${vm.selected?.name.orEmpty()}",
                onClick = { vm.connect() },
                modifier = Modifier.fillMaxWidth(),
                accent = Palette.Mint,
            )
        }
    }
}

@Composable
fun TerminalScreen(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    var command by remember { mutableStateOf("") }
    scrollScreen {
        Header(title = strings.tabTerminal, subtitle = strings.terminalBody)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            GlassButton(
                text = strings.actionOpenShell,
                onClick = { vm.openTerminal() },
                modifier = Modifier.weight(1f),
                accent = Palette.Mint,
            )
            GlassButton(
                text = strings.actionCloseShell,
                onClick = { vm.closeShell() },
                modifier = Modifier.weight(1f),
                accent = Palette.Rose,
            )
        }
        GlassCard(
            shape = RoundedCornerShape(22.dp),
            contentPadding = PaddingValues(14.dp),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(280.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(if (LocalDarkTheme.current) Color.Black.copy(alpha = 0.35f) else Color.White.copy(alpha = 0.6f))
                    .verticalScroll(rememberScrollState())
                    .padding(12.dp),
            ) {
                Text(
                    text = vm.terminal.ifEmpty { strings.terminalEmpty },
                    fontFamily = FontFamily.Monospace,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
        }
        GlassField(
            value = command,
            onValueChange = { command = it },
            label = strings.fieldInput,
        )
        GlassPrimaryButton(
            text = strings.actionSend,
            onClick = {
                vm.sendTerminal(command + "\n")
                command = ""
            },
            modifier = Modifier.fillMaxWidth(),
            enabled = command.isNotBlank(),
        )
        Text(
            text = strings.terminalNote,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
fun LogsScreen(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    val clipboard = LocalClipboardManager.current
    var query by remember { mutableStateOf("") }
    var clearing by remember { mutableStateOf(false) }
    val logText = vm.log.asReversed().filter { it.contains(query.trim(), true) }.joinToString("\n")
    if (clearing) ConfirmRemoval(strings.clearEvents, strings.actionClear,
        { clearing = false }, { vm.clearLog(); clearing = false; query = "" })
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1600)
            copied = false
        }
    }
    scrollScreen {
        Header(
            title = strings.tabLogs,
            subtitle = strings.logsBody,
            trailing = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = if (copied) strings.copied else strings.actionCopy,
                        style = MaterialTheme.typography.labelLarge,
                        color = if (copied) Palette.Mint else MaterialTheme.colorScheme.primary,
                        modifier = Modifier
                            .clip(RoundedCornerShape(12.dp))
                            .clickable(enabled = logText.isNotEmpty()) {
                                clipboard.setText(AnnotatedString(logText))
                                copied = true
                            }
                            .padding(8.dp),
                    )
                    Text(
                        text = strings.actionClear,
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier
                            .clip(RoundedCornerShape(12.dp))
                            .clickable(enabled = vm.log.isNotEmpty()) { clearing = true }
                            .padding(8.dp),
                    )
                }
            },
        )
        GlassField(query, { query = it }, strings.searchEvents)
        GlassCard {
            if (logText.isEmpty()) {
                Text(
                    text = if (vm.log.isEmpty()) strings.logsEmpty else strings.noResults,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                    SelectionContainer {
                        Text(
                            text = logText,
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }
            }
        }
        Text(
            text = strings.logsNote,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
fun SettingsScreen(
    vm: OperatorViewModel,
    onOpenInstall: () -> Unit,
    onOpenTunnels: () -> Unit,
    onOpenEngines: () -> Unit = {},
    onOpenDiagnostics: () -> Unit = {},
) {
    val strings = LocalStrings.current
    var confirmDelete by remember { mutableStateOf(false) }
    scrollScreen {
        Header(title = strings.tabSettings, subtitle = strings.settingsBody)

        GlassCard {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                GlyphIcon(Glyph.Sun, tint = Palette.Amber)
                Text(strings.appearance, style = MaterialTheme.typography.titleMedium)
            }
            GlassSegmented(
                options = listOf(strings.themeSystem, strings.themeLight, strings.themeDark),
                selected = when (vm.themeMode) {
                    io.baft.operator.core.ThemeMode.SYSTEM -> 0
                    io.baft.operator.core.ThemeMode.LIGHT -> 1
                    io.baft.operator.core.ThemeMode.DARK -> 2
                },
                onSelect = { index ->
                    vm.setTheme(
                        when (index) {
                            1 -> io.baft.operator.core.ThemeMode.LIGHT
                            2 -> io.baft.operator.core.ThemeMode.DARK
                            else -> io.baft.operator.core.ThemeMode.SYSTEM
                        },
                    )
                },
            )
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                GlyphIcon(Glyph.Globe, tint = Palette.Violet)
                Text(strings.language, style = MaterialTheme.typography.titleMedium)
            }
            GlassSegmented(
                options = listOf(strings.langEnglish, strings.langPersian),
                selected = when (vm.lang) {
                    io.baft.operator.core.Lang.EN -> 0
                    io.baft.operator.core.Lang.FA -> 1
                },
                onSelect = { index ->
                    vm.setLanguage(if (index == 1) io.baft.operator.core.Lang.FA else io.baft.operator.core.Lang.EN)
                },
            )
        }

        GlassCard {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                GlyphIcon(Glyph.Shield, tint = Palette.Mint)
                Text(strings.securityTitle, style = MaterialTheme.typography.titleMedium)
            }
            Text(
                text = strings.securityBody,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                StatTile(
                    label = strings.labelAgentEndpoint,
                    value = "${LocalForwardPlan.TARGET_HOST}:${LocalForwardPlan.AGENT_PORT}",
                    accent = Palette.Aqua,
                    modifier = Modifier.weight(1f),
                )
                StatTile(
                    label = strings.labelLocalBind,
                    value = LocalForwardPlan.BIND_HOST,
                    accent = Palette.Violet,
                    modifier = Modifier.weight(1f),
                )
            }
        }

        GlassCard {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                GlyphIcon(Glyph.Server, tint = Palette.Aqua)
                Text(strings.dataTitle, style = MaterialTheme.typography.titleMedium)
            }
            Text(
                text = strings.deleteAllBody,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            GlassButton(
                text = strings.actionDeleteAll,
                onClick = { confirmDelete = true },
                modifier = Modifier.fillMaxWidth(),
                accent = Palette.Rose,
            )
        }

        GlassCard {
            Text(strings.aboutTitle, style = MaterialTheme.typography.titleMedium)
            Text(
                text = "${strings.appName} · ${strings.versionLabel} ${io.baft.operator.BuildConfig.VERSION_NAME}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                GlassButton(
                    text = strings.tunnelsTitle,
                    onClick = onOpenTunnels,
                    modifier = Modifier.weight(1f),
                    accent = Palette.Violet,
                )
                GlassButton(
                    text = strings.installTitle,
                    onClick = onOpenInstall,
                    modifier = Modifier.weight(1f),
                    accent = Palette.Amber,
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                GlassButton(
                    text = strings.engineLabelNav,
                    onClick = onOpenEngines,
                    modifier = Modifier.weight(1f),
                    accent = Palette.Aqua,
                )
                GlassButton(
                    text = strings.diagLabel,
                    onClick = onOpenDiagnostics,
                    modifier = Modifier.weight(1f),
                    accent = Palette.Mint,
                )
            }
        }
    }

    if (confirmDelete) {
        AlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text(strings.actionDeleteAll) },
            text = { Text(strings.deleteAllBody) },
            confirmButton = {
                TextButton(onClick = {
                    confirmDelete = false
                    vm.deleteAllData()
                }) { Text(strings.actionDelete, color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { confirmDelete = false }) { Text(strings.cancel) }
            },
        )
    }
}

/** A monospace box with its own copy action. Used for the install line and the token line. */
@Composable
private fun CopyBlock(label: String, text: String) {
    val strings = LocalStrings.current
    val clipboard = LocalClipboardManager.current
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1600)
            copied = false
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(12.dp))
                    .background(
                        if (LocalDarkTheme.current) Color.Black.copy(alpha = 0.35f) else Color.White.copy(alpha = 0.6f),
                    )
                    .padding(10.dp),
            ) {
                CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                    SelectionContainer {
                        Text(
                            text = text.ifEmpty { "—" },
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }
            }
            Spacer(Modifier.width(8.dp))
            Text(
                text = if (copied) strings.copied else strings.actionCopy,
                style = MaterialTheme.typography.labelLarge,
                color = if (copied) Palette.Mint else MaterialTheme.colorScheme.primary,
                modifier = Modifier
                    .clip(RoundedCornerShape(12.dp))
                    .clickable(enabled = text.isNotEmpty()) {
                        clipboard.setText(AnnotatedString(text))
                        copied = true
                    }
                    .padding(8.dp),
            )
        }
    }
}

/** The sentence that explains a failed install step, in the app's own words. */
private fun installFailureText(failure: InstallFailure?, strings: Strings): String? = when (failure) {
    null -> null
    InstallFailure.NO_SESSION -> strings.installFailureNoSession
    InstallFailure.NOT_ROOT -> strings.installFailureNotRoot
    InstallFailure.BUSY -> strings.installFailureBusy
    InstallFailure.SSH_LOST -> strings.installFailureSshLost
    InstallFailure.INSTALL_FAILED -> strings.installFailureInstall
    InstallFailure.SERVICE_INACTIVE -> strings.installFailureService
    InstallFailure.HEALTH_UNREACHABLE -> strings.installFailureHealth
    InstallFailure.TOKEN_REFUSED -> strings.installFailureToken
    InstallFailure.API_UNREACHABLE -> strings.installFailureApi
}

/**
 * The Install screen: one read-only check, one explicit confirmation, then the signed installer, the
 * token and a real health check. The manual commands stay in the Advanced section for the cases
 * where the automatic path cannot run.
 *
 * All state comes from the view model, so leaving this screen and coming back shows the same step,
 * the same failure and the same running install.
 */
@Composable
fun InstallScreen(vm: OperatorViewModel, onBack: () -> Unit) {
    val strings = LocalStrings.current
    val state = vm.install
    var token by remember { mutableStateOf("") }
    var tokenSaved by remember { mutableStateOf(false) }
    var manualOpen by remember { mutableStateOf(false) }

    val nameValid = InstallGuide.validInstanceName(state.instance)
    val command = if (nameValid) InstallGuide.installCommand(state.instance) else ""
    val connected = vm.connection.localPort != null

    val headline = when (state.stage) {
        InstallStage.DISCONNECTED -> strings.installFailureNoSession
        InstallStage.CHECKING -> strings.installChecking
        InstallStage.NOT_INSTALLED -> strings.installNotInstalled
        InstallStage.STOPPED -> strings.installStopped
        InstallStage.CONFIRMING -> strings.installConfirmTitle
        InstallStage.INSTALLING -> strings.installInstalling
        InstallStage.INSTALLED -> strings.installDone
        InstallStage.NEEDS_TOKEN -> strings.installNeedsToken
        InstallStage.FAILED -> strings.installFailedTitle
    }
    val headlineColor = when (state.stage) {
        InstallStage.INSTALLED -> Palette.Mint
        InstallStage.FAILED -> Palette.Rose
        InstallStage.INSTALLING, InstallStage.CHECKING, InstallStage.CONFIRMING -> Palette.Amber
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }

    if (state.stage == InstallStage.CONFIRMING) {
        AlertDialog(
            onDismissRequest = { vm.cancelInstall() },
            title = { Text(strings.installConfirmTitle) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(strings.installConfirmBody, style = MaterialTheme.typography.bodySmall)
                    Text(
                        text = "root@${vm.selected?.host ?: ""}  ·  ${state.instance}",
                        style = MaterialTheme.typography.labelLarge,
                        color = Palette.Amber,
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = { vm.confirmInstall() }) { Text(strings.installConfirmAction) }
            },
            dismissButton = {
                TextButton(onClick = { vm.cancelInstall() }) { Text(strings.cancel) }
            },
        )
    }

    scrollScreen {
        Header(title = strings.installTitle, onBack = onBack)
        GlassCard {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                GlyphIcon(Glyph.Server, tint = Palette.Aqua)
                Text(strings.installAutoTitle, style = MaterialTheme.typography.titleMedium)
            }
            Text(
                text = headline,
                style = MaterialTheme.typography.bodyMedium,
                color = headlineColor,
            )
            val failure = installFailureText(state.failure, strings)
            if (failure != null && state.stage == InstallStage.FAILED) {
                Text(text = failure, style = MaterialTheme.typography.bodySmall, color = Palette.Rose)
            }
            if (state.probe?.isRoot == false) {
                Text(
                    text = strings.installFailureNotRoot,
                    style = MaterialTheme.typography.bodySmall,
                    color = Palette.Rose,
                )
            }
            GlassField(
                value = state.instance,
                onValueChange = { vm.setInstallInstance(it) },
                label = strings.installInstanceField,
                helper = strings.installInstanceHint,
            )
            GlassButton(
                text = if (state.stage == InstallStage.CHECKING) strings.installChecking else strings.installCheckServer,
                onClick = { vm.checkInstallTarget() },
                enabled = connected && !state.busy,
                modifier = Modifier.fillMaxWidth(),
                accent = Palette.Aqua,
            )
            when (state.stage) {
                InstallStage.NOT_INSTALLED, InstallStage.STOPPED -> GlassPrimaryButton(
                    text = strings.installAutoTitle,
                    onClick = { vm.requestInstall() },
                    enabled = connected && nameValid && !state.busy,
                    modifier = Modifier.fillMaxWidth(),
                )
                InstallStage.FAILED -> GlassPrimaryButton(
                    text = strings.installRetry,
                    onClick = { vm.retryInstall() },
                    modifier = Modifier.fillMaxWidth(),
                )
                InstallStage.INSTALLED -> Text(
                    text = strings.installRunningNow,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                else -> Unit
            }
            if (state.stage == InstallStage.INSTALLING || state.stage == InstallStage.FAILED) {
                InstallSteps(state)
            }
        }
        if (state.output.isNotEmpty() && (state.stage == InstallStage.INSTALLING || state.stage == InstallStage.FAILED)) {
            GlassCard {
                Text(strings.installLogTitle, style = MaterialTheme.typography.labelLarge)
                SelectionContainer {
                    Text(
                        text = state.output.joinToString("\n"),
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = FontFamily.Monospace,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
        if (state.stage == InstallStage.INSTALLED || state.stage == InstallStage.NEEDS_TOKEN) {
            GlassCard {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    GlyphIcon(Glyph.Server, tint = Palette.Mint)
                    Text(strings.agentTitle, style = MaterialTheme.typography.titleMedium)
                }
                val version = vm.agent.report?.version ?: state.probe?.version
                if (version != null) {
                    Text(
                        text = "${strings.labelAgentVersion}: $version",
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
                val agentState = vm.agent.report?.tunnelState
                if (agentState != null) {
                    Text(text = "${strings.labelTunnel}: $agentState", style = MaterialTheme.typography.bodySmall)
                }
                val agentError = vm.agent.error
                if (agentError != null) {
                    Text(text = agentError, style = MaterialTheme.typography.bodySmall, color = Palette.Amber)
                }
            }
        }
        GlassCard {
            Row(
                modifier = Modifier.fillMaxWidth().clickable { manualOpen = !manualOpen },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(strings.installAdvanced, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                Text(
                    text = if (manualOpen) "\u2212" else "+",
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            AnimatedVisibility(visible = manualOpen) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        text = strings.installAdvancedHint,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        text = strings.installStepsTitle,
                        style = MaterialTheme.typography.labelLarge,
                    )
                    listOf("1", "2", "3").zip(
                        listOf(strings.installStepOne, strings.installStepTwo, strings.installStepThree),
                    ).forEach { (number, step) ->
                        Text(
                            text = "$number. $step",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    CopyBlock(label = strings.installCommandLabel, text = command)
                    CopyBlock(label = strings.installTokenLabel, text = InstallGuide.tokenCommand())
                    GlassField(
                        value = token,
                        onValueChange = {
                            token = it
                            tokenSaved = false
                        },
                        label = strings.installTokenLabel,
                        helper = strings.installTokenHint,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    )
                    if (tokenSaved) {
                        Text(
                            text = strings.installTokenSave,
                            style = MaterialTheme.typography.labelLarge,
                            color = Palette.Mint,
                        )
                    }
                    GlassButton(
                        text = strings.installTokenSave,
                        onClick = { if (vm.saveAgentToken(token)) tokenSaved = true },
                        modifier = Modifier.fillMaxWidth(),
                        accent = Palette.Violet,
                    )
                    GlassPrimaryButton(
                        text = if (vm.agentCheck == AgentCheck.RUNNING) {
                            strings.installVerifyRunning
                        } else {
                            strings.installVerify
                        },
                        onClick = { vm.verifyAgent() },
                        enabled = vm.agentCheck != AgentCheck.RUNNING && connected,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    val checkText = when (vm.agentCheck) {
                        AgentCheck.REACHABLE -> strings.installVerifyReachable to Palette.Mint
                        AgentCheck.SETUP_MODE -> strings.installVerifySetup to Palette.Amber
                        AgentCheck.TOKEN_REFUSED -> strings.installVerifyTokenRefused to Palette.Rose
                        AgentCheck.UNREACHABLE -> strings.installVerifyUnreachable to Palette.Rose
                        else -> null
                    }
                    if (checkText != null) {
                        Text(
                            text = checkText.first,
                            style = MaterialTheme.typography.bodySmall,
                            color = checkText.second,
                        )
                    }
                    Text(
                        text = strings.installAdminNote,
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    if (!connected) {
                        Text(
                            text = strings.errorNoForward,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

/** The four steps of the automatic install, each with the state the view model recorded. */
@Composable
private fun InstallSteps(state: InstallState) {
    val strings = LocalStrings.current
    val labels = mapOf(
        InstallStep.DOWNLOAD to strings.installStepDownload,
        InstallStep.INSTALL to strings.installStepInstall,
        InstallStep.TOKEN to strings.installStepToken,
        InstallStep.VERIFY to strings.installStepVerify,
    )
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        InstallStep.entries.forEachIndexed { index, step ->
            val mark = when (state.stepState(step)) {
                StepState.DONE -> "✓"
                StepState.RUNNING -> "•"
                StepState.FAILED -> "×"
                StepState.PENDING -> "${index + 1}"
            }
            val color = when (state.stepState(step)) {
                StepState.DONE -> Palette.Mint
                StepState.RUNNING -> Palette.Amber
                StepState.FAILED -> Palette.Rose
                StepState.PENDING -> MaterialTheme.colorScheme.onSurfaceVariant
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(text = mark, style = MaterialTheme.typography.labelLarge, color = color)
                Text(
                    text = labels.getValue(step),
                    style = MaterialTheme.typography.bodySmall,
                    color = color,
                )
            }
        }
    }
}

@Composable
private fun TunnelRow(
    tunnel: HostTunnel,
    busy: Boolean,
    onAction: (LifecycleAction) -> Unit,
    onEdit: () -> Unit,
    onRemove: () -> Unit,
) {
    val strings = LocalStrings.current
    GlassCard(contentPadding = PaddingValues(16.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            GlyphIcon(
                Glyph.Server,
                tint = if (tunnel.active) Palette.Mint else MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Column(Modifier.weight(1f)) {
                Text(
                    text = tunnel.instance,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = listOfNotNull(
                        if (tunnel.active) strings.tunnelsActive else strings.tunnelsStopped,
                        if (tunnel.enabled) strings.tunnelsEnabled else null,
                        tunnel.sub,
                    ).joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (tunnel.current) {
                GlassPill(text = strings.tunnelsCurrent, accent = Palette.Aqua)
            }
        }
        tunnel.agentListen?.let { listen ->
            Text(
                text = "${strings.labelAgentEndpoint}: $listen",
                style = MaterialTheme.typography.bodySmall,
                fontFamily = FontFamily.Monospace,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (tunnel.current) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                GlassButton(
                    text = strings.actionStart,
                    onClick = { onAction(LifecycleAction.START) },
                    modifier = Modifier.weight(1f),
                    accent = Palette.Mint,
                )
                GlassButton(
                    text = strings.actionStop,
                    onClick = { onAction(LifecycleAction.STOP) },
                    modifier = Modifier.weight(1f),
                    accent = Palette.Rose,
                )
                GlassButton(
                    text = strings.actionRestart,
                    onClick = { onAction(LifecycleAction.RESTART) },
                    modifier = Modifier.weight(1f),
                    accent = Palette.Amber,
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                GlassButton(
                    text = strings.actionEdit,
                    onClick = onEdit,
                    modifier = Modifier.weight(1f),
                    accent = Palette.Indigo,
                )
                GlassButton(
                    text = strings.actionRemove,
                    onClick = onRemove,
                    modifier = Modifier.weight(1f),
                    accent = Palette.Violet,
                )
            }
            if (busy) {
                Text(
                    text = strings.tunnelBusy,
                    style = MaterialTheme.typography.bodySmall,
                    color = Palette.Amber,
                )
            }
        } else {
            Text(
                text = strings.tunnelsBody,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
fun TunnelsScreen(vm: OperatorViewModel, onBack: () -> Unit) {
    val strings = LocalStrings.current
    val state = vm.tunnels
    val current = state.tunnels.firstOrNull { it.current }
    var confirmAction by remember { mutableStateOf<LifecycleAction?>(null) }
    var editOpen by remember { mutableStateOf(false) }
    var removeOpen by remember { mutableStateOf(false) }

    LaunchedEffect(vm.connection.localPort) {
        if (vm.connection.localPort != null) vm.refreshTunnels()
    }

    scrollScreen {
        Header(
            title = strings.tunnelsTitle,
            subtitle = strings.tunnelsBody,
            onBack = onBack,
            trailing = {
                Text(
                    text = strings.actionRefresh,
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier
                        .clip(RoundedCornerShape(12.dp))
                        .clickable(enabled = !state.loading && state.busyAction == null) { vm.refreshTunnels() }
                        .padding(8.dp),
                )
            },
        )
        if (vm.connection.localPort == null) {
            GlassCard {
                Text(
                    text = strings.errorNoForward,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        if (state.loading) {
            GlassCard { Text(strings.working, style = MaterialTheme.typography.bodySmall) }
        }
        state.error?.let { message ->
            GlassCard {
                Text(
                    text = "${strings.statusFailed}: $message",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
            }
        }
        if (!state.loading && state.error == null && vm.connection.localPort != null) {
            if (state.tunnels.isEmpty()) {
                GlassCard {
                    Text(
                        text = strings.tunnelsEmpty,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            state.tunnels.forEach { tunnel ->
                TunnelRow(
                    tunnel = tunnel,
                    busy = state.busyAction != null,
                    onAction = { action -> confirmAction = action },
                    onEdit = { editOpen = true },
                    onRemove = { removeOpen = true },
                )
            }
        }
        state.actionResult?.let { result ->
            Text(
                text = strings.tunnelResult.format(result) +
                    if (state.actionReplayed) strings.tunnelReplayed else "",
                style = MaterialTheme.typography.bodySmall,
                color = if (result == "applied") Palette.Mint else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        state.actionError?.let { message ->
            Text(
                text = message,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
            )
        }
        state.readAt?.let { readAt ->
            Text(
                text = "${strings.labelReadAt}: $readAt",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }

    val action = confirmAction
    if (action != null && current != null) {
        val label = when (action) {
            LifecycleAction.START -> strings.actionStart
            LifecycleAction.STOP -> strings.actionStop
            LifecycleAction.RESTART -> strings.actionRestart
        }
        AlertDialog(
            onDismissRequest = { confirmAction = null },
            title = { Text(strings.tunnelConfirmTitle.format(label, current.instance)) },
            text = { Text(strings.tunnelsBody) },
            confirmButton = {
                TextButton(onClick = {
                    confirmAction = null
                    vm.tunnelAction(action)
                }) { Text(strings.confirm) }
            },
            dismissButton = {
                TextButton(onClick = { confirmAction = null }) { Text(strings.cancel) }
            },
        )
    }

    if (editOpen && current != null) {
        TunnelEditDialog(
            instance = current.instance,
            onDismiss = { editOpen = false },
            onConfirm = { peer, backups ->
                editOpen = false
                vm.editTunnel(peer, backups)
            },
        )
    }

    if (removeOpen && current != null) {
        TunnelRemoveDialog(
            instance = current.instance,
            onDismiss = { removeOpen = false },
            onConfirm = { typed ->
                removeOpen = false
                vm.removeTunnel(typed)
            },
        )
    }
}

@Composable
private fun TunnelEditDialog(
    instance: String,
    onDismiss: () -> Unit,
    onConfirm: (peerHost: String, backupHosts: List<String>) -> Unit,
) {
    val strings = LocalStrings.current
    var peer by remember { mutableStateOf("") }
    var backups by remember { mutableStateOf("") }
    val hosts = backups.split("\n").map { it.trim() }.filter { it.isNotEmpty() }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(strings.tunnelEditTitle) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(instance, style = MaterialTheme.typography.labelLarge, fontFamily = FontFamily.Monospace)
                GlassField(
                    value = peer,
                    onValueChange = { peer = it },
                    label = strings.tunnelPeerHost,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                )
                GlassField(
                    value = backups,
                    onValueChange = { backups = it },
                    label = strings.tunnelBackupHosts,
                    singleLine = false,
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = peer.isNotBlank() && hosts.size <= 3,
                onClick = { onConfirm(peer, hosts) },
            ) { Text(strings.confirm) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(strings.cancel) } },
    )
}

@Composable
private fun TunnelRemoveDialog(
    instance: String,
    onDismiss: () -> Unit,
    onConfirm: (String) -> Unit,
) {
    val strings = LocalStrings.current
    var typed by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(strings.tunnelRemoveTitle) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = strings.tunnelRemoveBody,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                GlassField(
                    value = typed,
                    onValueChange = { typed = it },
                    label = strings.tunnelRemoveField,
                )
            }
        },
        confirmButton = {
            TextButton(
                enabled = typed.trim() == instance,
                onClick = { onConfirm(typed.trim()) },
            ) { Text(strings.actionRemove, color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(strings.cancel) } },
    )
}

@Composable
fun ConnectionTrustDialog(vm: OperatorViewModel) {
    val pending = vm.pendingTrust ?: return
    val strings = LocalStrings.current
    AlertDialog(
        onDismissRequest = { vm.dismissTrust() },
        title = { Text(strings.trustTitle) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                    Text(
                        text = strings.trustBody.format(pending.fingerprint),
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = FontFamily.Monospace,
                    )
                }
                Text(
                    text = strings.trustNote,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { vm.trustHostKey() }) {
                Text(strings.trustAction, fontWeight = FontWeight.SemiBold)
            }
        },
        dismissButton = {
            TextButton(onClick = { vm.dismissTrust() }) { Text(strings.cancel) }
        },
    )
}

@Composable
fun EnginesScreen(vm: OperatorViewModel, onBack: () -> Unit) {
    val strings = LocalStrings.current
    LaunchedEffect(vm.connection.localPort, vm.selectedId) {
        if (vm.connection.localPort != null) vm.refreshEngines()
    }
    scrollScreen {
        Header(title = strings.engineLabelNav, subtitle = strings.transportLabel, onBack = onBack, trailing = {
            Text(
                text = strings.actionRefresh,
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier
                    .clip(RoundedCornerShape(12.dp))
                    .clickable(enabled = vm.connection.localPort != null) { vm.refreshEngines() }
                    .padding(8.dp),
            )
        })
        if (vm.connection.localPort == null) {
            GlassCard { Text(strings.connectFirstHint, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
            return@scrollScreen
        }
        vm.enginesError?.let { message ->
            GlassCard { Text("${strings.statusFailed}: $message", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error) }
        }
        val catalog = vm.enginesCatalog
        if (catalog == null && vm.enginesError == null) {
            GlassCard { Text(strings.working, style = MaterialTheme.typography.bodySmall) }
        }
        catalog?.engines?.forEach { engine ->
            GlassCard {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(text = engine.id, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurface)
                        Text(
                            text = engine.maturity ?: strings.unknown,
                            style = MaterialTheme.typography.labelSmall,
                            color = if (engine.guidedAvailable) Palette.Mint else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Text(
                        text = io.baft.operator.core.EngineGuide.guide(engine.id)?.what ?: strings.noEngineInfo,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        text = "${strings.directionLabel} · ${engine.directions.joinToString().ifBlank { strings.unknown }}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        text = "${strings.carrierLabel} · ${engine.carrier ?: strings.unknown}  ${strings.securityLabel} · ${engine.security ?: strings.unknown}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    if (engine.osList != null) {
                        Text(text = "${strings.osLabel} · ${engine.osList}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    if (engine.minAgent != null) {
                        Text(text = "${strings.minAgentLabel} · ${engine.minAgent}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    if (!engine.guidedAvailable) {
                        Text(
                            text = "${strings.guideUnavailable} · ${engine.guidedReason ?: strings.unsupportedReason}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                        )
                    }
                    if (engine.reverseState != null) {
                        Text(
                            text = "${strings.reverseLabel} · ${engine.reverseState}${engine.reverseReason?.let { " ($it)" } ?: ""}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
        catalog?.let {
            Text(
                text = "${strings.contractLabel} ${it.contractVersion ?: "?"} · ${strings.agentTitle} ${it.agentVersion ?: strings.unknown}",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
fun DiagnosticsScreen(vm: OperatorViewModel, onBack: () -> Unit) {
    val strings = LocalStrings.current
    LaunchedEffect(vm.connection.localPort, vm.selectedId) {
        if (vm.connection.localPort != null) vm.refreshDiagnostics()
    }
    scrollScreen {
        Header(title = strings.diagLabel, subtitle = strings.diagSubtitle, onBack = onBack, trailing = {
            Text(
                text = strings.runCheck,
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier
                    .clip(RoundedCornerShape(12.dp))
                    .clickable(enabled = !vm.diagnosticsBusy && vm.connection.localPort != null) { vm.runDiagnostics() }
                    .padding(8.dp),
            )
        })
        if (vm.connection.localPort == null) {
            GlassCard { Text(strings.connectFirstHint, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
            return@scrollScreen
        }
        vm.diagnosticsError?.let { message ->
            GlassCard { Text("${strings.statusFailed}: $message", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error) }
        }
        if (vm.diagnosticsBusy) {
            GlassCard { Text(strings.working, style = MaterialTheme.typography.bodySmall) }
        }
        val report = vm.diagnostics
        if (report == null && !vm.diagnosticsBusy && vm.diagnosticsError == null) {
            GlassCard { Text(strings.noReport, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
        report?.let { r ->
            GlassCard {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(text = if (r.isVerified) strings.verifiedLabel else strings.unverifiedLabel, style = MaterialTheme.typography.titleSmall, color = if (r.isVerified) Palette.Mint else MaterialTheme.colorScheme.error)
                    Text(text = "${strings.topTier} · ${r.highestPassedTier ?: strings.unknown}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    r.nextActionText?.let { Text(text = "${strings.nextStepLabel} · $it", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
            }
            r.tiers.forEach { tier ->
                GlassCard {
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(text = "${tier.id}: ${tier.resultOrUnknown}", style = MaterialTheme.typography.bodyMedium, color = when (tier.resultOrUnknown) {
                            "pass" -> Palette.Mint
                            "fail" -> MaterialTheme.colorScheme.error
                            else -> MaterialTheme.colorScheme.onSurfaceVariant
                        })
                        tier.evidence?.let { Text(text = it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                        tier.next?.let { Text(text = "${strings.nextStepLabel} · $it", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                    }
                }
            }
        }
    }
}

internal fun ServerProfile.matchesQuery(query: String): Boolean {
    val term = query.trim()
    return name.contains(term, true) || host.contains(term, true) || user.contains(term, true)
}

@Composable
private fun ConfirmRemoval(detail: String, action: String, dismiss: () -> Unit, confirm: () -> Unit) {
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text(action) },
        text = { Text(detail) },
        confirmButton = { GlassButton(action, confirm, accent = MaterialTheme.colorScheme.error) },
        dismissButton = { GlassButton(LocalStrings.current.cancel, dismiss) },
    )
}
