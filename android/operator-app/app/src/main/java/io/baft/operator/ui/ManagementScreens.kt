package io.baft.operator.ui

// Management screens: operator session, operation ledger, fleet and operator
// accounts. Every value here came from the Agent through the SSH forward;
// nothing is generated locally. The Agent decides each request; these screens
// only hide what the current role cannot open.

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import io.baft.operator.core.AuthRules
import io.baft.operator.core.OperationRecord
import io.baft.operator.core.OperatorAccount
import io.baft.operator.core.Role
import io.baft.operator.core.StateKind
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

@Composable
private fun NoteBox(text: String, error: Boolean = false) {
    val color = if (error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(if (error) MaterialTheme.colorScheme.error.copy(alpha = 0.12f) else MaterialTheme.colorScheme.surface.copy(alpha = 0.35f))
            .border(1.dp, color.copy(alpha = 0.45f), RoundedCornerShape(16.dp))
            .padding(12.dp),
    ) {
        Text(text = text, style = MaterialTheme.typography.bodySmall, color = color)
    }
}

@Composable
private fun SessionErrorNote(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    val key = vm.management.sessionError ?: return
    val text = when (key) {
        "BAD_CREDENTIALS" -> strings.authErrBadCredentials
        "EXPIRED" -> strings.authErrExpired
        "REVOKED" -> strings.authErrRevoked
        "DISABLED" -> strings.authErrDisabled
        "FORBIDDEN" -> strings.authErrForbidden
        "LOCKED" -> strings.authErrLocked
        "NO_STORE" -> strings.authErrNoStore
        "no-forward" -> strings.authNoForward
        else -> strings.authErrOther
    }
    NoteBox(text, error = true)
}

@Composable
private fun ConnectFirstNote(text: String) {
    val strings = LocalStrings.current
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(MaterialTheme.colorScheme.surface.copy(alpha = 0.35f))
            .padding(14.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(text, style = MaterialTheme.typography.bodyMedium)
            Text(strings.errorNoForward, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun StatePill(state: String) {
    val strings = LocalStrings.current
    val label = when (state) {
        "queued" -> strings.opsStateQueued
        "running" -> strings.opsStateRunning
        "succeeded" -> strings.opsStateSucceeded
        "failed" -> strings.opsStateFailed
        "cancelled" -> strings.opsStateCancelled
        "interrupted" -> strings.opsStateInterrupted
        else -> state.ifBlank { strings.unknown }
    }
    val accent = when (StateKind.of(state)) {
        StateKind.OK -> MaterialTheme.colorScheme.secondary
        StateKind.BAD -> MaterialTheme.colorScheme.error
        StateKind.WARN -> MaterialTheme.colorScheme.tertiary
        StateKind.INFO -> MaterialTheme.colorScheme.primary
        StateKind.UNKNOWN -> MaterialTheme.colorScheme.outline
    }
    GlassPill(text = label, accent = accent)
}

@Composable
fun SessionCard(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    val state = vm.management
    var operator by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }

    GlassCard(modifier = Modifier.fillMaxWidth()) {
        Text(strings.labelSession, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
        if (state.hasSession) {
            val expiry = vm.sessionExpiryKind()
            val expiryText = when (expiry) {
                AuthRules.Expiry.LIVE -> "${strings.sessionLive} · ${vm.formattedExpiry(state.sessionExpiresUnix)}"
                AuthRules.Expiry.RENEW_SOON -> strings.sessionRenewSoon
                AuthRules.Expiry.EXPIRED -> strings.sessionExpired
                AuthRules.Expiry.UNKNOWN -> strings.sessionUnknownExpiry
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text(strings.labelOperator, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(state.sessionOperator ?: strings.unknown, style = MaterialTheme.typography.bodyMedium)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text(strings.labelRole, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(state.sessionRole?.wire ?: strings.unknown, style = MaterialTheme.typography.bodyMedium)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text(strings.labelSessionExpiry, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(expiryText, style = MaterialTheme.typography.bodyMedium)
            }
            if (expiry == AuthRules.Expiry.RENEW_SOON || expiry == AuthRules.Expiry.EXPIRED) {
                NoteBox(strings.sessionRenewSoon, error = expiry == AuthRules.Expiry.EXPIRED)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                GlassButton(text = strings.actionRenew, onClick = { vm.renewSession() }, enabled = !state.sessionBusy)
                GlassButton(text = strings.actionRefreshSession, onClick = { vm.refreshSession() }, enabled = !state.sessionBusy)
            }
            if (state.sessionBusy) Text(strings.working, style = MaterialTheme.typography.bodySmall)
            SessionErrorNote(vm)
            GlassButton(text = strings.operatorSignOut, onClick = { vm.signOutOperator() }, enabled = !state.sessionBusy)
        } else {
            Text(strings.sessionNone, style = MaterialTheme.typography.bodyMedium)
            GlassField(value = operator, onValueChange = { operator = it }, label = strings.fieldOperator)
            GlassField(
                value = password,
                onValueChange = { password = it },
                label = strings.fieldOperatorPassword,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            )
            SessionErrorNote(vm)
            if (state.sessionBusy) Text(strings.working, style = MaterialTheme.typography.bodySmall)
            GlassPrimaryButton(
                text = strings.operatorSignIn,
                onClick = {
                    val name = operator
                    val secret = password
                    password = ""
                    vm.signInOperator(name, secret)
                },
                enabled = !state.sessionBusy && operator.isNotBlank() && password.isNotBlank(),
            )
            Text(strings.operatorSignInNote, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
fun OperationsScreen(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    val state = vm.management
    var kind by remember { mutableStateOf(state.filterKind) }
    var opState by remember { mutableStateOf(state.filterState) }
    var target by remember { mutableStateOf(state.filterTarget) }
    var from by remember { mutableStateOf(state.filterFrom) }
    var to by remember { mutableStateOf(state.filterTo) }

    LaunchedEffect(vm.connection.localPort) {
        if (vm.connection.localPort != null && state.operations.isEmpty() && !state.loading) {
            vm.refreshOperations()
        }
    }

    scrollScreen {
        Header(title = strings.opsTitle, subtitle = strings.opsBody)
        if (vm.connection.localPort == null) {
            ConnectFirstNote(strings.authNoForward)
        } else {
            GlassCard(modifier = Modifier.fillMaxWidth()) {
                Text(strings.opsFilterKind, style = MaterialTheme.typography.titleSmall)
                GlassSegmented(
                    options = listOf(strings.opsSelectKind) + OperationRecord.KINDS,
                    selected = OperationRecord.KINDS.indexOf(kind) + 1,
                    onSelect = { index -> kind = if (index == 0) "" else OperationRecord.KINDS[index - 1] },
                )
                Text(strings.opsFilterState, style = MaterialTheme.typography.titleSmall)
                GlassSegmented(
                    options = listOf(strings.opsSelectKind) + OperationRecord.STATES,
                    selected = OperationRecord.STATES.indexOf(opState) + 1,
                    onSelect = { index -> opState = if (index == 0) "" else OperationRecord.STATES[index - 1] },
                )
                GlassField(value = target, onValueChange = { target = it }, label = strings.opsFilterTarget)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Box(Modifier.weight(1f)) {
                        GlassField(value = from, onValueChange = { from = it }, label = strings.opsFilterFrom)
                    }
                    Box(Modifier.weight(1f)) {
                        GlassField(value = to, onValueChange = { to = it }, label = strings.opsFilterTo)
                    }
                }
                Text(strings.opsDateHint, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    GlassPrimaryButton(
                        text = strings.opsActionFilterYes,
                        onClick = { vm.applyOperationsFilters(kind, opState, target, from, to) },
                        enabled = !state.loading,
                    )
                    GlassButton(
                        text = strings.opsActionFilterNo,
                        onClick = {
                            kind = ""; opState = ""; target = ""; from = ""; to = ""
                            vm.applyOperationsFilters("", "", "", "", "")
                        },
                        enabled = !state.loading,
                    )
                }
                GlassButton(text = strings.opsRefresh, onClick = { vm.refreshOperations() }, enabled = !state.loading)
            }

            when {
                state.loading && state.operations.isEmpty() -> Text(strings.opsLoading, style = MaterialTheme.typography.bodyMedium)
                state.error == "no-store" || state.noStore -> NoteBox(strings.secNoStore, error = true)
                state.error == "no-forward" -> NoteBox(strings.authNoForward, error = true)
                state.error == "expired" -> NoteBox(strings.authErrExpired, error = true)
                state.error == "revoked" -> NoteBox(strings.authErrRevoked, error = true)
                state.error == "disabled" -> NoteBox(strings.authErrDisabled, error = true)
                state.error == "forbidden" -> NoteBox(strings.authErrForbidden, error = true)
                state.error == "unavailable" -> NoteBox(strings.opsUnavailable, error = true)
                state.error == "other" -> NoteBox(strings.authErrOther, error = true)
                state.error == "no-credential" -> NoteBox(strings.authErrOther, error = true)
                state.operations.isEmpty() -> {
                    val filtered = state.filterKind.isNotBlank() || state.filterState.isNotBlank() ||
                        state.filterTarget.isNotBlank() || state.filterFrom.isNotBlank() || state.filterTo.isNotBlank()
                    Text(if (filtered) strings.opsEmptyFilter else strings.opsEmpty, style = MaterialTheme.typography.bodyMedium)
                }
                else -> {
                    state.operations.forEach { record -> OperationRow(vm, record) }
                    if (state.loading) Text(strings.opsLoading, style = MaterialTheme.typography.bodySmall)
                    state.operationsNext?.let {
                        GlassButton(text = strings.opsNext, onClick = { vm.moreOperations() }, enabled = !state.loading)
                    }
                }
            }
            if (state.readAt != null) {
                Text("${strings.labelReadAt}: ${state.readAt}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
    OperationDetailDialog(vm)
}

@Composable
private fun OperationRow(vm: OperatorViewModel, record: OperationRecord) {
    val strings = LocalStrings.current
    GlassCard(modifier = Modifier.fillMaxWidth().clickable { vm.selectOperation(record) }) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(Modifier.weight(1f)) {
                Text(record.kind.ifBlank { strings.unknown }, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                Text("${strings.opsTarget}: ${record.target ?: strings.unknown}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            StatePill(record.state)
        }
        record.summary?.let { summary -> Text(summary, style = MaterialTheme.typography.bodySmall) }
        if (record.state == "interrupted") NoteBox(strings.opsInterruptedNote, error = true)
        if (record.state == "failed") NoteBox(strings.opsFailedNote, error = true)
    }
}

@Composable
private fun OperationDetailDialog(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    val record = vm.management.selectedOperation ?: return
    AlertDialog(
        onDismissRequest = { vm.selectOperation(null) },
        title = { Text(strings.opsDetail) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                DetailRow(strings.opsId, record.id.ifBlank { strings.unknown })
                DetailRow(strings.opsKind, record.kind.ifBlank { strings.unknown })
                DetailRow(strings.opsTarget, record.target ?: strings.unknown)
                DetailRow(strings.opsStateRunning, vm.operationStateLabel(record.state, strings))
                if (record.state == "interrupted") NoteBox(strings.opsInterruptedNote, error = true)
                if (record.state == "failed") NoteBox(strings.opsFailedNote, error = true)
                DetailRow(strings.opsStarted, vm.formattedTime(record.startedUnix))
                DetailRow(strings.opsUpdated, vm.formattedTime(record.updatedUnix))
                record.durationS?.let { DetailRow(strings.opsDuration, "${it}s") }
                record.summary?.let { DetailRow(strings.opsResult, it) }
            }
        },
        confirmButton = { TextButton(onClick = { vm.selectOperation(null) }) { Text(strings.secClose) } },
    )
}

@Composable
private fun DetailRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
fun FleetScreen(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    val state = vm.management
    LaunchedEffect(vm.connection.localPort) {
        if (vm.connection.localPort != null && state.fleet == null && !state.loading) vm.refreshFleet()
    }
    scrollScreen {
        Header(title = strings.fleetTitle, subtitle = strings.fleetBody)
        if (vm.connection.localPort == null) {
            ConnectFirstNote(strings.fleetNoForward)
        } else {
            GlassButton(text = strings.fleetRefresh, onClick = { vm.refreshFleet() }, enabled = !state.loading)
            when {
                state.fleetError == "no-forward" -> NoteBox(strings.fleetNoForward, error = true)
                state.fleetError == "no-store" -> NoteBox(strings.secNoStore, error = true)
                state.fleetError == "expired" -> NoteBox(strings.authErrExpired, error = true)
                state.fleetError == "revoked" -> NoteBox(strings.authErrRevoked, error = true)
                state.fleetError == "disabled" -> NoteBox(strings.authErrDisabled, error = true)
                state.fleetError == "forbidden" -> NoteBox(strings.authErrForbidden, error = true)
                state.fleetError == "unavailable" -> NoteBox(strings.fleetUnavailable, error = true)
                state.fleetError == "other" -> NoteBox(strings.authErrOther, error = true)
                state.fleet == null && state.loading -> Text(strings.fleetLoading, style = MaterialTheme.typography.bodyMedium)
                state.fleet == null -> Text(strings.fleetEmpty, style = MaterialTheme.typography.bodyMedium)
                else -> {
                    val fleet = state.fleet
                    fleet.hub?.let { hub ->
                        GlassCard(modifier = Modifier.fillMaxWidth()) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                GlyphIcon(Glyph.Server)
                                Column {
                                    Text(strings.fleetHub, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                                    Text(
                                        if (hub.listener) strings.fleetHubNote else strings.unknown,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                    fleet.latestTag?.let { tag ->
                        Text("${strings.fleetLatest}: $tag", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    if (fleet.nodes.isEmpty() && fleet.offers.isEmpty()) {
                        Text(strings.fleetEmpty, style = MaterialTheme.typography.bodyMedium)
                    }
                    fleet.nodes.forEach { node ->
                        GlassCard(modifier = Modifier.fillMaxWidth()) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Column(Modifier.weight(1f)) {
                                    Text(node.nodeId.ifBlank { strings.unknown }, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                                    val freshness = when (node.freshness) {
                                        "live" -> strings.fleetLive
                                        "stale" -> strings.fleetStale
                                        else -> node.freshness ?: strings.fleetUnknown
                                    }
                                    Text(
                                        if (node.live) freshness else "$freshness · ${node.ageS?.let { "${it}s" } ?: strings.unknown}",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                if (node.live) {
                                    node.version?.let { GlassPill(text = it) }
                                }
                            }
                            if (node.live && node.instances.isNotEmpty()) {
                                HorizontalDivider()
                                Text(strings.fleetInstances, style = MaterialTheme.typography.titleSmall)
                                node.instances.forEach { instance ->
                                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                        Text(instance.name.ifBlank { strings.unknown }, style = MaterialTheme.typography.bodyMedium)
                                        Text(
                                            listOfNotNull(instance.tunnel, instance.integrity, instance.health).joinToString(" · ").ifBlank { strings.unknown },
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                }
                            }
                        }
                    }
                    if (fleet.offers.isNotEmpty()) {
                        Text(strings.fleetOffer, style = MaterialTheme.typography.titleSmall)
                        fleet.offers.forEach { offer ->
                            GlassCard(modifier = Modifier.fillMaxWidth()) {
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                    Text(offer.id.ifBlank { strings.unknown }, style = MaterialTheme.typography.bodyMedium)
                                    Text(offer.state ?: strings.unknown, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                                offer.nodeId?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                            }
                        }
                    }
                }
            }
            if (state.readAt != null) {
                Text("${strings.labelReadAt}: ${state.readAt}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

private sealed interface AccountConfirm {
    data class RolePick(val account: OperatorAccount) : AccountConfirm
    data class Disable(val account: OperatorAccount, val disable: Boolean) : AccountConfirm
    data class Revoke(val account: OperatorAccount) : AccountConfirm
}

@Composable
fun SecurityScreen(vm: OperatorViewModel) {
    val strings = LocalStrings.current
    val state = vm.management
    var confirm by remember { mutableStateOf<AccountConfirm?>(null) }
    var showCreate by remember { mutableStateOf(false) }

    LaunchedEffect(vm.connection.localPort) {
        if (vm.connection.localPort != null && state.accounts.isEmpty() && !state.loading) vm.refreshAccounts()
    }

    scrollScreen {
        Header(title = strings.secTitle, subtitle = strings.secBody)
        if (vm.connection.localPort == null) {
            ConnectFirstNote(strings.secNoForward)
        } else if (!vm.canManageAccounts()) {
            NoteBox(strings.secForbidden, error = true)
            GlassButton(text = strings.secRefresh, onClick = { vm.refreshAccounts() }, enabled = !state.loading)
        } else {
            SessionCard(vm)
            GlassButton(text = strings.secRefresh, onClick = { vm.refreshAccounts() }, enabled = !state.loading)
            GlassPrimaryButton(text = strings.secCreateTitle, onClick = { showCreate = true }, enabled = state.accountBusy == null)

            state.accountResult?.let { NoteBox(strings.secResult) }
            state.accountRevoked?.let { revoked -> NoteBox(String.format(strings.secRevoked, revoked)) }
            state.accountError?.let { error ->
                val text = when (error) {
                    "expired" -> strings.authErrExpired
                    "revoked" -> strings.authErrRevoked
                    "disabled" -> strings.authErrDisabled
                    "forbidden" -> strings.secForbidden
                    else -> String.format(strings.secError, error)
                }
                NoteBox(text, error = true)
            }
            if (state.accountBusy != null) Text(strings.secBusy, style = MaterialTheme.typography.bodySmall)

            when {
                state.accountsError == "no-store" -> NoteBox(strings.secNoStore, error = true)
                state.accountsError == "no-forward" -> NoteBox(strings.secNoForward, error = true)
                state.accountsError == "expired" -> NoteBox(strings.authErrExpired, error = true)
                state.accountsError == "revoked" -> NoteBox(strings.authErrRevoked, error = true)
                state.accountsError == "disabled" -> NoteBox(strings.authErrDisabled, error = true)
                state.accountsError == "forbidden" -> NoteBox(strings.secForbidden, error = true)
                state.accountsError == "unavailable" -> NoteBox(strings.secUnavailable, error = true)
                state.accountsError == "other" -> NoteBox(strings.authErrOther, error = true)
                state.accounts.isEmpty() && state.loading -> Text(strings.secLoading, style = MaterialTheme.typography.bodyMedium)
                state.accounts.isEmpty() -> Text(strings.secUnavailable, style = MaterialTheme.typography.bodyMedium)
                else -> state.accounts.forEach { account -> AccountRow(vm, account, strings) { pick -> confirm = pick } }
            }
            if (state.readAt != null) {
                Text("${strings.labelReadAt}: ${state.readAt}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }

    confirm?.let { pick ->
        when (pick) {
            is AccountConfirm.Disable -> ConfirmDialog(
                title = if (pick.disable) strings.actionDisable else strings.actionEnable,
                body = String.format(if (pick.disable) strings.secConfirmDisable else strings.secConfirmEnable, pick.account.operator),
                vm = vm,
                onDismiss = { confirm = null },
                onConfirm = {
                    vm.setAccountDisabled(pick.account.operator, pick.disable)
                    confirm = null
                },
            )
            is AccountConfirm.Revoke -> ConfirmDialog(
                title = strings.actionRevoke,
                body = String.format(strings.secConfirmRevoke, pick.account.operator),
                vm = vm,
                onDismiss = { confirm = null },
                onConfirm = {
                    vm.revokeAccounts(pick.account.operator)
                    confirm = null
                },
            )
            is AccountConfirm.RolePick -> RoleDialog(
                account = pick.account,
                vm = vm,
                onDismiss = { confirm = null },
                onPick = { role ->
                    vm.changeAccountRole(pick.account.operator, role)
                    confirm = null
                },
            )
        }
    }

    if (showCreate) {
        CreateAccountDialog(
            vm = vm,
            onDismiss = { showCreate = false },
            onCreate = { name, role, secret ->
                vm.createAccount(name, role, secret)
                showCreate = false
            },
        )
    }
}

@Composable
private fun AccountRow(vm: OperatorViewModel, account: OperatorAccount, strings: Strings, onPick: (AccountConfirm) -> Unit) {
    val busy = vm.management.accountBusy != null
    GlassCard(modifier = Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(Modifier.weight(1f)) {
                Text(account.operator.ifBlank { strings.unknown }, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                val roleLabel = vm.roleLabel(account.roleOrNull, strings)
                val tags = listOfNotNull(
                    roleLabel,
                    if (account.disabled) strings.secDisabled else null,
                    if (account.locked) strings.secLocked else null,
                ).joinToString(" · ")
                Text(tags, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text("${account.activeSessions} ${strings.secActive}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        account.createdUnix?.let { created ->
            Text("${strings.secCreated}: ${vm.formattedTime(created)}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (vm.isLastOwner(account)) NoteBox(strings.secLastOwnerNote, error = true)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            GlassButton(text = strings.secChangeRole, onClick = { onPick(AccountConfirm.RolePick(account)) }, enabled = !busy)
            if (account.disabled) {
                GlassButton(text = strings.actionEnable, onClick = { onPick(AccountConfirm.Disable(account, false)) }, enabled = !busy)
            } else {
                GlassButton(text = strings.actionDisable, onClick = { onPick(AccountConfirm.Disable(account, true)) }, enabled = !busy)
            }
        }
        GlassButton(text = strings.actionRevoke, onClick = { onPick(AccountConfirm.Revoke(account)) }, enabled = !busy && account.activeSessions > 0)
    }
}

@Composable
private fun ConfirmDialog(title: String, body: String, vm: OperatorViewModel, onDismiss: () -> Unit, onConfirm: () -> Unit) {
    val strings = LocalStrings.current
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = { Text(body) },
        confirmButton = {
            TextButton(onClick = onConfirm, enabled = vm.management.accountBusy == null) { Text(strings.confirm) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(strings.cancel) } },
    )
}

@Composable
private fun RoleDialog(account: OperatorAccount, vm: OperatorViewModel, onDismiss: () -> Unit, onPick: (Role) -> Unit) {
    val strings = LocalStrings.current
    val roles = Role.entries
    var selected by remember { mutableStateOf(roles.indexOf(account.roleOrNull).coerceAtLeast(0)) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(strings.secChangeRole) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(account.operator, style = MaterialTheme.typography.titleSmall)
                GlassSegmented(
                    options = roles.map { vm.roleLabel(it, strings) },
                    selected = selected,
                    onSelect = { selected = it },
                )
                if (vm.isLastOwner(account)) NoteBox(strings.secLastOwnerNote, error = true)
            }
        },
        confirmButton = {
            TextButton(onClick = { onPick(roles[selected]) }, enabled = vm.management.accountBusy == null) { Text(strings.confirm) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(strings.cancel) } },
    )
}

@Composable
private fun CreateAccountDialog(vm: OperatorViewModel, onDismiss: () -> Unit, onCreate: (String, Role, String) -> Unit) {
    val strings = LocalStrings.current
    var name by remember { mutableStateOf("") }
    var secret by remember { mutableStateOf("") }
    var roleIndex by remember { mutableStateOf(Role.entries.indexOf(Role.OPERATOR).coerceAtLeast(0)) }
    val roles = Role.entries
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(strings.secCreateTitle) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(strings.secCreateBody, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                GlassField(value = name, onValueChange = { name = it }, label = strings.fieldOperator)
                GlassField(
                    value = secret,
                    onValueChange = { secret = it },
                    label = strings.fieldOperatorPassword,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    helper = strings.secPasswordHint,
                )
                GlassSegmented(
                    options = roles.map { vm.roleLabel(it, strings) },
                    selected = roleIndex,
                    onSelect = { roleIndex = it },
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    val pickedName = name
                    val pickedSecret = secret
                    secret = ""
                    onCreate(pickedName, roles[roleIndex], pickedSecret)
                },
                enabled = vm.management.accountBusy == null && name.isNotBlank() && secret.length >= 12,
            ) { Text(strings.secCreate) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(strings.cancel) } },
    )
}

// ---------------------------------------------------------------------------
// Management hub: session card plus entry points. Kept inside the shell so
// the existing tabs, theme and language stay exactly as they are.

@Composable
fun ManagementScreen(
    vm: OperatorViewModel,
    onOpenOperations: () -> Unit,
    onOpenFleet: () -> Unit,
    onOpenSecurity: () -> Unit,
) {
    val strings = LocalStrings.current
    scrollScreen {
        Header(title = strings.tabManagement, subtitle = strings.managementBody)
        SessionCard(vm)
        GlassCard(modifier = Modifier.fillMaxWidth()) {
            ManagementRow(strings.navOperations, Glyph.Logs) { onOpenOperations() }
            HorizontalDivider()
            ManagementRow(strings.navFleet, Glyph.Server) { onOpenFleet() }
            HorizontalDivider()
            ManagementRow(strings.navSecurity, Glyph.Shield) { onOpenSecurity() }
        }
    }
}

@Composable
private fun ManagementRow(title: String, glyph: Glyph, onClick: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        GlyphIcon(glyph)
        Text(title, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
        Text("›", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
