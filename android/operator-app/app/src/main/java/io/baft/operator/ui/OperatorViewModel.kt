package io.baft.operator.ui

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.baft.operator.agent.AgentApiClient
import io.baft.operator.agent.AgentApiException
import io.baft.operator.agent.AgentAnswer
import io.baft.operator.agent.ManagementApiClient
import io.baft.operator.core.AgentInstaller
import io.baft.operator.core.AgentPresence
import io.baft.operator.core.AgentProbe
import io.baft.operator.core.AgentStatusReport
import io.baft.operator.core.InstallGuide
import io.baft.operator.core.AuthRules
import io.baft.operator.core.FleetList
import io.baft.operator.core.DiagnosticsReport
import io.baft.operator.core.EnginesCatalog
import io.baft.operator.core.FieldError
import io.baft.operator.core.GeoReport
import io.baft.operator.core.HostKeyPin
import io.baft.operator.core.HostTunnel
import io.baft.operator.core.LifecycleAction
import io.baft.operator.core.OperationsFilter
import io.baft.operator.core.OperationPage
import io.baft.operator.core.Lang
import io.baft.operator.core.ProfileEdits
import io.baft.operator.core.ProfileValidator
import io.baft.operator.core.Role
import io.baft.operator.core.SessionGrant
import io.baft.operator.core.Redaction
import io.baft.operator.core.ServerProfile
import io.baft.operator.core.ThemeMode
import io.baft.operator.core.TunnelReceipt
import io.baft.operator.core.TunnelRequests
import io.baft.operator.data.AppPreferences
import io.baft.operator.data.SessionStore
import io.baft.operator.data.ProfileRepository
import io.baft.operator.ssh.HostKeyNotPinned
import io.baft.operator.ssh.JschSshClient
import io.baft.operator.ssh.ShellChannel
import io.baft.operator.ssh.SshConnection
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class ConnectionState(
    val phase: Phase = Phase.DISCONNECTED,
    val localPort: Int? = null,
    val hostKey: String? = null,
    val message: String? = null,
) {
    enum class Phase { DISCONNECTED, CONNECTING, CONNECTED, FAILED }
}

data class AgentSnapshot(
    val report: AgentStatusReport? = null,
    val error: String? = null,
    val fetchedAt: String? = null,
)

/**
 * The tunnel list and the last action, as the Agent answered them. `actionResult` holds the receipt
 * word (`applied`, `refused`, `rolled_back`) and never a value the app invented.
 */
data class TunnelsState(
    val loading: Boolean = false,
    val tunnels: List<HostTunnel> = emptyList(),
    val readAt: String? = null,
    val error: String? = null,
    val busyAction: String? = null,
    val actionResult: String? = null,
    val actionReplayed: Boolean = false,
    val actionError: String? = null,
)

/** What the Install screen's verify action found. */
enum class AgentCheck { IDLE, RUNNING, REACHABLE, SETUP_MODE, TOKEN_REFUSED, UNREACHABLE }

/** The operator-session and management state, as the Agent answered it. */
data class ManagementState(
    val loading: Boolean = false,
    val readAt: String? = null,
    val error: String? = null,
    val noStore: Boolean = false,
    val sessionOperator: String? = null,
    val sessionRole: Role? = null,
    val sessionExpiresUnix: Long? = null,
    val sessionBusy: Boolean = false,
    val sessionError: String? = null,
    val operations: List<io.baft.operator.core.OperationRecord> = emptyList(),
    val operationsTotal: Int = 0,
    val operationsNext: Int? = null,
    val operationsOffset: Int = 0,
    val filterKind: String = "",
    val filterState: String = "",
    val filterTarget: String = "",
    val filterFrom: String = "",
    val filterTo: String = "",
    val selectedOperation: io.baft.operator.core.OperationRecord? = null,
    val fleet: FleetList? = null,
    val fleetError: String? = null,
    val accounts: List<io.baft.operator.core.OperatorAccount> = emptyList(),
    val accountsError: String? = null,
    val accountBusy: String? = null,
    val accountResult: String? = null,
    val accountError: String? = null,
    val accountRevoked: Int? = null,
    val renewNotice: Boolean = false,
) {
    val hasSession: Boolean
        get() = sessionOperator != null
}

/** A server key that the operator has seen but not accepted yet. */
data class PendingTrust(val profileId: String, val fingerprint: String)

class OperatorViewModel(application: Application) : AndroidViewModel(application) {

    private val repository = ProfileRepository(application)
    private val preferences = AppPreferences(application)
    private val ssh = JschSshClient()
    private val agentApi = AgentApiClient()

    var profiles by mutableStateOf<List<ServerProfile>>(emptyList())
        private set
    var selectedId by mutableStateOf<String?>(null)
        private set
    var connection by mutableStateOf(ConnectionState())
        private set
    var agent by mutableStateOf(AgentSnapshot())
        private set
    var log by mutableStateOf<List<String>>(emptyList())
        private set
    var terminal by mutableStateOf("")
        private set
    var pendingTrust by mutableStateOf<PendingTrust?>(null)
        private set
    var themeMode by mutableStateOf(preferences.themeMode)
        private set
    var lang by mutableStateOf(preferences.lang)
        private set
    var busy by mutableStateOf(false)
        private set
    var tunnels by mutableStateOf(TunnelsState())
        private set
    var enginesCatalog by mutableStateOf<EnginesCatalog?>(null)
        private set
    var enginesError by mutableStateOf<String?>(null)
        private set
    var diagnostics by mutableStateOf<DiagnosticsReport?>(null)
        private set
    var diagnosticsError by mutableStateOf<String?>(null)
        private set
    var diagnosticsBusy by mutableStateOf(false)
        private set
    var geo by mutableStateOf<GeoReport?>(null)
        private set
    var agentCheck by mutableStateOf(AgentCheck.IDLE)
        private set
    var management by mutableStateOf(ManagementState())
        private set
    var install by mutableStateOf(InstallFlow.disconnected())
        private set

    private val sessionStore = SessionStore(application)
    private var storedSessionActive = false

    private var session: SshConnection? = null
    private var shell: ShellChannel? = null
    private var terminalJob: Job? = null
    private var installJob: Job? = null

    val selected: ServerProfile?
        get() = profiles.firstOrNull { it.id == selectedId }

    init {
        try {
            profiles = repository.load()
            selectedId = profiles.firstOrNull()?.id
        } catch (error: Exception) {
            addLog("profiles could not be read: ${error.javaClass.simpleName}")
        }
        runCatching { sessionStore.load() }
            .onSuccess { saved ->
                if (saved == null) return@onSuccess
                storedSessionActive = true
                management = management.copy(
                    sessionOperator = saved.operator.ifBlank { null },
                    sessionRole = saved.role,
                    sessionExpiresUnix = saved.expiresUnix,
                )
            }
            .onFailure { failure -> addLog("session store could not be read: ${failure.javaClass.simpleName}") }
    }

    fun select(id: String) {
        selectedId = id
    }

    fun setTheme(mode: ThemeMode) {
        themeMode = mode
        preferences.themeMode = mode
    }

    fun setLanguage(language: Lang) {
        lang = language
        preferences.lang = language
    }

    fun addLog(line: String) {
        log = (log + "${stamp()} ${Redaction.line(line)}").takeLast(500)
    }

    fun clearLog() {
        log = emptyList()
    }

    fun saveProfile(profile: ServerProfile): List<FieldError> {
        val errors = ProfileValidator.validate(profile)
        if (errors.isNotEmpty()) return errors
        val next = ProfileEdits.upsert(profiles, profile)
        val committed = ProfileEdits.commit(next) { repository.save(it) }
        if (committed == null) {
            addLog("profile could not be saved: the profile file could not be written")
            return listOf(FieldError("save", "the profile file could not be written"))
        }
        profiles = committed
        selectedId = profile.id
        addLog("profile saved: ${profile.name} (${profile.user}@${profile.host}:${profile.sshPort})")
        return emptyList()
    }

    /** Saves the profile and starts the connection. The sign-in form calls this. */
    fun signIn(profile: ServerProfile): List<FieldError> {
        val errors = saveProfile(profile)
        if (errors.isEmpty()) connect()
        return errors
    }

    fun deleteProfile(id: String) {
        if (session != null && selectedId == id) disconnect()
        val next = ProfileEdits.remove(profiles, id)
        val committed = ProfileEdits.commit(next) { repository.save(it) }
        if (committed == null) {
            addLog("profile could not be deleted: the profile file could not be written")
            return
        }
        profiles = committed
        if (selectedId == id) selectedId = committed.firstOrNull()?.id
        addLog("profile deleted")
    }

    fun deleteAllData() {
        disconnect()
        try {
            repository.deleteAll()
            runCatching { sessionStore.clear() }
            storedSessionActive = false
            profiles = emptyList()
            selectedId = null
            management = ManagementState()
            addLog("all local data deleted")
        } catch (error: Exception) {
            addLog("data could not be deleted: ${error.javaClass.simpleName}")
        }
    }

    fun connect() {
        val profile = selected ?: run {
            addLog("no server selected")
            return
        }
        if (connection.phase == ConnectionState.Phase.CONNECTING) return
        if (session?.connected == true) disconnect()
        connection = ConnectionState(ConnectionState.Phase.CONNECTING)
        agent = AgentSnapshot()
        tunnels = TunnelsState()
        agentCheck = AgentCheck.IDLE
        if (!install.busy) install = InstallFlow.disconnected(install.instance)
        management = management.copy(
            operations = emptyList(), fleet = null, accounts = emptyList(),
            selectedOperation = null, accountBusy = null, sessionBusy = false, loading = false,
        )
        busy = true
        viewModelScope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching { ssh.connect(profile) { line -> addLog(line) } }
            }
            busy = false
            result.onSuccess { opened ->
                session = opened
                connection = ConnectionState(
                    ConnectionState.Phase.CONNECTED,
                    localPort = opened.localForwardPort,
                    hostKey = opened.hostKeyFingerprint,
                )
                addLog("connected; Agent forward on 127.0.0.1:${opened.localForwardPort}")
                refreshAgent()
                if (storedSessionActive) refreshSession()
            }.onFailure { error ->
                if (error is HostKeyNotPinned) {
                    pendingTrust = PendingTrust(profile.id, error.fingerprint)
                    connection = ConnectionState()
                    addLog("first connection to ${profile.host}: the key is not pinned yet")
                } else {
                    val message = Redaction.line(error.message ?: error.javaClass.simpleName)
                    connection = ConnectionState(ConnectionState.Phase.FAILED, message = message)
                    addLog("connection failed: $message")
                }
            }
        }
    }

    /** Pins the key the operator just confirmed, then connects again. */
    fun trustHostKey() {
        val pending = pendingTrust ?: return
        val profile = profiles.firstOrNull { it.id == pending.profileId } ?: run {
            pendingTrust = null
            return
        }
        val errors = saveProfile(profile.copy(hostKeyPin = HostKeyPin.Fingerprint(pending.fingerprint)))
        pendingTrust = null
        if (errors.isEmpty()) {
            addLog("host key pinned by the operator: ${pending.fingerprint}")
            connect()
        }
    }

    fun dismissTrust() {
        pendingTrust = null
    }

    fun disconnect() {
        installJob?.cancel()
        installJob = null
        closeShell()
        runCatching { session?.close() }
        session = null
        connection = ConnectionState()
        agent = AgentSnapshot()
        tunnels = TunnelsState()
        agentCheck = AgentCheck.IDLE
        install = InstallFlow.disconnected(install.instance)
        management = management.copy(
            operations = emptyList(), fleet = null, accounts = emptyList(),
            selectedOperation = null, accountBusy = null, sessionBusy = false, loading = false,
        )
        addLog("disconnected")
    }

    fun refreshAgent() {
        val profile = selected
        val port = connection.localPort
        if (profile == null || port == null) {
            addLog("no live forward to read the Agent API")
            return
        }
        viewModelScope.launch {
            runCatching { agentApi.status(port, profile.agentToken) }
                .onSuccess { report ->
                    agent = AgentSnapshot(report = report, fetchedAt = stamp())
                    addLog("agent status read")
                }
                .onFailure { error ->
                    val message = Redaction.line(error.message ?: error.javaClass.simpleName)
                    agent = AgentSnapshot(error = message, fetchedAt = stamp())
                    addLog("agent status failed: $message")
                }
        }
    }

    /** Reads the host tunnel list through the live forward. Nothing is shown until the Agent answers. */
    fun refreshTunnels() {
        val profile = selected ?: run {
            addLog("no server selected")
            return
        }
        val port = connection.localPort
        if (port == null) {
            tunnels = tunnels.copy(error = null)
            addLog("no live forward to read the tunnel list")
            return
        }
        if (tunnels.loading || tunnels.busyAction != null) return
        tunnels = tunnels.copy(loading = true, error = null)
        viewModelScope.launch {
            runCatching { agentApi.tunnels(port, profile.agentToken) }
                .onSuccess { list ->
                    tunnels = TunnelsState(
                        tunnels = list.tunnels,
                        readAt = stamp(),
                    )
                    addLog("tunnel list read: ${list.tunnels.size} of ${list.total}")
                }
                .onFailure { error ->
                    val message = Redaction.line(failureText(error))
                    tunnels = tunnels.copy(loading = false, error = message)
                    addLog("tunnel list failed: $message")
                }
        }
    }

    /** Reads the engine catalog from the Agent. Null means unknown, never a fake list. */
    fun refreshEngines() {
        val profile = selected ?: return
        val port = connection.localPort ?: return
        viewModelScope.launch {
            runCatching { agentApi.engines(port, profile.agentToken) }
                .onSuccess { cat ->
                    enginesCatalog = cat
                    enginesError = if (cat == null) "engine catalog is not the published document" else null
                    addLog("engine catalog read: ${cat?.engines?.size ?: 0}")
                }
                .onFailure { error ->
                    val message = Redaction.line(failureText(error))
                    enginesError = message
                    addLog("engine catalog failed: $message")
                }
        }
    }

    /** Reads the diagnostics report the Agent stored. Null means none yet. */
    fun refreshDiagnostics() {
        val profile = selected ?: return
        val port = connection.localPort ?: return
        viewModelScope.launch {
            runCatching { agentApi.diagnostics(port, profile.agentToken) }
                .onSuccess { report ->
                    diagnostics = report
                    diagnosticsError = if (report == null) "no diagnostics report yet" else null
                    addLog("diagnostics read: ${report?.tiers?.size ?: 0} tiers")
                }
                .onFailure { error ->
                    val message = Redaction.line(failureText(error))
                    diagnosticsError = message
                    addLog("diagnostics read failed: $message")
                }
        }
    }

    /** Runs every diagnostics tier on the Agent. A command finishing is not a pass; the report says. */
    fun runDiagnostics() {
        val profile = selected ?: return
        val port = connection.localPort ?: return
        if (diagnosticsBusy) return
        diagnosticsBusy = true
        viewModelScope.launch {
            runCatching { agentApi.runDiagnostics(port, profile.agentToken) }
                .onSuccess { report ->
                    diagnostics = report
                    diagnosticsError = if (report == null) "diagnostics did not return a report" else null
                    addLog("diagnostics ran: verified=${report?.isVerified}")
                }
                .onFailure { error ->
                    val message = Redaction.line(failureText(error))
                    diagnosticsError = message
                    addLog("diagnostics run failed: $message")
                }
            diagnosticsBusy = false
        }
    }

    /** Reads the country of the local and peer node. Country only, never the address. */
    fun refreshGeo() {
        val profile = selected ?: return
        val port = connection.localPort ?: return
        viewModelScope.launch {
            runCatching { agentApi.geo(port, profile.agentToken) }
                .onSuccess { report ->
                    geo = report
                    addLog("geo read: local=${report?.local?.code}, peer=${report?.peer?.code}")
                }
                .onFailure { error ->
                    val message = Redaction.line(failureText(error))
                    addLog("geo read failed: $message")
                }
        }
    }

    /** Start, stop or restart the instance this Agent controls. One action at a time. */
    fun tunnelAction(action: LifecycleAction) {
        val profile = selected ?: return
        val port = connection.localPort
        if (port == null) {
            tunnels = tunnels.copy(actionError = "no live forward")
            addLog("tunnel ${action.wire} refused: no live forward")
            return
        }
        if (tunnels.busyAction != null || tunnels.loading) return
        tunnels = tunnels.copy(
            busyAction = action.wire,
            actionResult = null,
            actionReplayed = false,
            actionError = null,
        )
        viewModelScope.launch {
            runCatching {
                agentApi.lifecycle(
                    port,
                    profile.agentToken,
                    TunnelRequests.lifecycle(action, TunnelRequests.newIdempotencyKey()),
                )
            }
                .onSuccess { receipt -> afterReceipt(action.wire, receipt) }
                .onFailure { error -> afterActionFailure(action.wire, error) }
        }
    }

    /** Changes the peer addresses of a forward instance; the Agent keeps ports, keys and identities. */
    fun editTunnel(peerHost: String, backupHosts: List<String>) {
        val profile = selected ?: return
        val port = connection.localPort
        if (port == null) {
            tunnels = tunnels.copy(actionError = "no live forward")
            addLog("tunnel edit refused: no live forward")
            return
        }
        if (tunnels.busyAction != null || tunnels.loading) return
        val backups = backupHosts.map { it.trim() }.filter { it.isNotEmpty() }
        tunnels = tunnels.copy(
            busyAction = "edit",
            actionResult = null,
            actionReplayed = false,
            actionError = null,
        )
        viewModelScope.launch {
            runCatching {
                agentApi.editTunnel(
                    port,
                    profile.agentToken,
                    TunnelRequests.edit(
                        TunnelRequests.newIdempotencyKey(),
                        peerHost.trim(),
                        backups,
                    ),
                )
            }
                .onSuccess { receipt -> afterReceipt("edit", receipt) }
                .onFailure { error -> afterActionFailure("edit", error) }
        }
    }

    /** Removes the instance this Agent controls; [confirmName] must repeat its name. */
    fun removeTunnel(confirmName: String) {
        val profile = selected ?: return
        val port = connection.localPort
        if (port == null) {
            tunnels = tunnels.copy(actionError = "no live forward")
            addLog("tunnel remove refused: no live forward")
            return
        }
        if (tunnels.busyAction != null || tunnels.loading) return
        tunnels = tunnels.copy(
            busyAction = "remove",
            actionResult = null,
            actionReplayed = false,
            actionError = null,
        )
        viewModelScope.launch {
            runCatching {
                agentApi.removeTunnel(
                    port,
                    profile.agentToken,
                    TunnelRequests.remove(
                        TunnelRequests.newIdempotencyKey(),
                        confirmName.trim(),
                    ),
                )
            }
                .onSuccess { receipt -> afterReceipt("remove", receipt) }
                .onFailure { error -> afterActionFailure("remove", error) }
        }
    }

    /** Saves a pasted Agent token into the sealed profile of the selected server. */
    fun saveAgentToken(token: String): Boolean {
        val profile = selected ?: return false
        val errors = saveProfile(profile.copy(agentToken = token.trim()))
        return errors.isEmpty()
    }

    /**
     * Checks the forward and the token: `/v1/health` needs no token, `/v1/status` does. The result
     * says which of the two failed, so a wrong token is never shown as "not installed".
     */
    fun verifyAgent() {
        val profile = selected ?: run {
            addLog("no server selected")
            return
        }
        val port = connection.localPort
        if (port == null) {
            agentCheck = AgentCheck.UNREACHABLE
            addLog("verify: no live forward; connect to the server first")
            return
        }
        if (agentCheck == AgentCheck.RUNNING) return
        agentCheck = AgentCheck.RUNNING
        viewModelScope.launch {
            if (!agentApi.health(port)) {
                agentCheck = AgentCheck.UNREACHABLE
                addLog("verify: nothing answers on the forward; the Agent is not installed or not running")
                return@launch
            }
            addLog("verify: the Agent health route answered")
            runCatching { agentApi.status(port, profile.agentToken) }
                .onSuccess { report ->
                    agentCheck = if (report.setupPending) AgentCheck.SETUP_MODE else AgentCheck.REACHABLE
                    addLog("verify: the Agent answered with status")
                }
                .onFailure { error ->
                    val refused = (error as? AgentApiException)?.httpCode == 401
                    agentCheck = if (refused) AgentCheck.TOKEN_REFUSED else AgentCheck.UNREACHABLE
                    addLog("verify failed: ${Redaction.line(failureText(error))}")
                }
        }
    }

    // ---------------------------------------------------------------------------
    // The Install screen. The state lives here, not in the composable, so moving to another tab or
    // rotating the device keeps the step list, the output and the control of a running install.

    /** The instance name the operator typed. Ignored while a check or an install is running. */
    fun setInstallInstance(name: String) {
        if (install.busy) return
        install = install.copy(instance = name)
    }

    /** Read-only probe: root account, unit state, token file and version. Nothing is changed. */
    fun checkInstallTarget() {
        if (install.busy) {
            install = install.copy(failure = InstallFailure.BUSY)
            return
        }
        val live = session
        if (live == null || !live.connected || connection.localPort == null) {
            install = install.copy(stage = InstallStage.DISCONNECTED, failure = InstallFailure.NO_SESSION)
            addLog("install check: no live SSH session")
            return
        }
        if (!InstallGuide.validInstanceName(install.instance)) {
            install = install.copy(stage = InstallStage.NOT_INSTALLED, failure = null)
            addLog("install check: the instance name is not valid")
            return
        }
        install = InstallFlow.checking(install)
        installJob = viewModelScope.launch {
            val probe = withContext(Dispatchers.IO) {
                runCatching {
                    val answer = live.exec(
                        AgentInstaller.probeCommand(install.instance),
                        timeoutMs = 30_000,
                    )
                    if (answer.timedOut) null else AgentInstaller.parseProbe(answer.stdout)
                }.getOrNull()
            }
            if (probe == null) {
                install = InstallFlow.failed(install, InstallFailure.SSH_LOST)
                addLog("install check: the server did not answer")
                return@launch
            }
            addLog(
                "install check: unit=${probe.activeState ?: "absent"} token=${probe.tokenPresent} " +
                    "root=${probe.isRoot}",
            )
            install = InstallFlow.checked(install, probe)
            if (probe.presence == AgentPresence.RUNNING) confirmAgentAnswers()
        }
    }

    /** Shows the confirmation. The install itself starts only from [confirmInstall]. */
    fun requestInstall() {
        install = InstallFlow.request(install)
        addLog("install requested: waiting for the operator's confirmation")
    }

    fun cancelInstall() {
        install = InstallFlow.cancel(install)
        addLog("install cancelled")
    }

    /**
     * Runs the signed installer over the approved SSH session, then reads the Agent token from its
     * root-only file, seals it in the profile and proves the Agent answers.
     */
    fun confirmInstall() {
        if (installJob?.isActive == true) {
            install = install.copy(failure = InstallFailure.BUSY)
            return
        }
        val profile = selected
        val live = session
        val instance = install.instance
        if (!InstallGuide.validInstanceName(instance)) return
        if (profile == null || live == null || !live.connected) {
            install = InstallFlow.failed(install, InstallFailure.NO_SESSION)
            return
        }
        if (install.stage != InstallStage.CONFIRMING) {
            if (install.busy) install = install.copy(failure = InstallFailure.BUSY)
            return
        }
        install = InstallFlow.confirmed(install)
        addLog("install started over the SSH session")
        installJob = viewModelScope.launch {
            val lines = Channel<String>(Channel.UNLIMITED)
            val collector = launch {
                for (line in lines) {
                    if (line.isNotBlank()) install = InstallFlow.output(install, listOf(line))
                }
            }
            val answer = withContext(Dispatchers.IO) {
                runCatching {
                    live.exec(
                        AgentInstaller.installCommand(instance),
                        timeoutMs = 15 * 60_000,
                    ) { line -> lines.trySend(line) }
                }.getOrNull()
            }
            lines.close()
            collector.join()
            if (answer == null || answer.timedOut) {
                install = InstallFlow.failed(install, InstallFailure.SSH_LOST)
                addLog("install: the SSH session ended before the installer finished")
                return@launch
            }
            if (!answer.ok) {
                install = InstallFlow.failed(
                    install,
                    InstallFailure.INSTALL_FAILED,
                    AgentInstaller.tail(answer.stderr.ifBlank { answer.stdout }),
                )
                addLog("install failed: exit ${answer.exitCode}")
                return@launch
            }
            install = InstallFlow.step(install, InstallStep.DOWNLOAD, StepState.DONE)
            install = InstallFlow.step(install, InstallStep.INSTALL, StepState.DONE)
            install = InstallFlow.step(install, InstallStep.TOKEN, StepState.RUNNING)
            val tokenAnswer = withContext(Dispatchers.IO) {
                runCatching { live.exec(AgentInstaller.readTokenCommand(), timeoutMs = 20_000) }.getOrNull()
            }
            val token = tokenAnswer?.takeIf { it.ok }?.stdout?.let(AgentInstaller::cleanToken)
            if (token == null) {
                install = InstallFlow.failed(install, InstallFailure.TOKEN_REFUSED)
                addLog("install: the installer finished but the token file could not be read")
                return@launch
            }
            val saved = saveProfile(profile.copy(agentToken = token))
            if (saved.isNotEmpty()) {
                install = InstallFlow.failed(install, InstallFailure.API_UNREACHABLE)
                addLog("install: the token could not be sealed in the profile")
                return@launch
            }
            addLog("install: the Agent token was sealed in the profile")
            install = InstallFlow.step(install, InstallStep.TOKEN, StepState.DONE)
            install = InstallFlow.step(install, InstallStep.VERIFY, StepState.RUNNING)
            val probe = withContext(Dispatchers.IO) {
                runCatching {
                    AgentInstaller.parseProbe(
                        live.exec(AgentInstaller.probeCommand(instance), timeoutMs = 30_000).stdout,
                    )
                }.getOrNull()
            }
            if (probe != null && probe.activeState != null && probe.activeState != "active") {
                install = InstallFlow.failed(install, InstallFailure.SERVICE_INACTIVE)
                addLog("install: the Agent unit is not active (${probe.activeState})")
                return@launch
            }
            val port = connection.localPort
            val health = port != null && agentApi.health(port)
            if (!health) {
                install = InstallFlow.failed(install, InstallFailure.HEALTH_UNREACHABLE)
                addLog("install: /v1/health did not answer after the install")
                return@launch
            }
            val status = port?.let { runCatching { agentApi.status(it, token) }.getOrNull() }
            if (status == null) {
                install = InstallFlow.failed(install, InstallFailure.API_UNREACHABLE)
                addLog("install: /v1/status did not accept the token")
                return@launch
            }
            install = InstallFlow.installed(install, probe)
            agent = AgentSnapshot(report = status, fetchedAt = stamp())
            agentCheck = AgentCheck.REACHABLE
            addLog("install: the Agent answers with status ${status.agent ?: "unknown"}")
            refreshTunnels()
        }
    }

    /** "Try again" after a failure: back to the state the last probe found, nothing runs. */
    fun retryInstall() {
        install = InstallFlow.retry(install)
    }

    /** Reads the Agent health and status with the stored token, for an already-running Agent. */
    private suspend fun confirmAgentAnswers() {
        val port = connection.localPort ?: return
        val token = selected?.agentToken.orEmpty()
        if (!agentApi.health(port)) {
            install = InstallFlow.failed(install, InstallFailure.HEALTH_UNREACHABLE)
            return
        }
        val status = runCatching { agentApi.status(port, token) }.getOrNull()
        if (status == null) {
            install = InstallFlow.needsToken(install)
            return
        }
        agent = AgentSnapshot(report = status, fetchedAt = stamp())
        agentCheck = AgentCheck.REACHABLE
        install = InstallFlow.installed(install, install.probe)
        addLog("install check: the Agent is already installed and answers; nothing was installed")
    }

    fun openTerminal() {
        val live = session ?: run {
            addLog("open a connection before the terminal")
            return
        }
        if (terminalJob != null) return
        val channel = try {
            live.openShell()
        } catch (error: Exception) {
            addLog("terminal could not open: ${Redaction.line(error.message ?: error.javaClass.simpleName)}")
            return
        }
        shell = channel
        terminal = ""
        addLog("terminal opened")
        terminalJob = viewModelScope.launch(Dispatchers.IO) {
            val buffer = ByteArray(4096)
            try {
                while (isActive) {
                    val read = channel.output.read(buffer)
                    if (read < 0) break
                    val text = String(buffer, 0, read, Charsets.UTF_8)
                    withContext(Dispatchers.Main) { terminal = (terminal + text).takeLast(40_000) }
                }
            } catch (error: Exception) {
                withContext(Dispatchers.Main) {
                    addLog("terminal read stopped: ${error.javaClass.simpleName}")
                }
            } finally {
                withContext(Dispatchers.Main) {
                    shell = null
                    addLog("terminal closed")
                }
            }
        }
    }

    fun sendTerminal(text: String) {
        val channel = shell
        if (channel == null) {
            addLog("terminal is not open")
            return
        }
        viewModelScope.launch(Dispatchers.IO) {
            runCatching {
                channel.input.write(text.toByteArray(Charsets.UTF_8))
                channel.input.flush()
            }.onFailure { error ->
                withContext(Dispatchers.Main) {
                    addLog("terminal write failed: ${error.javaClass.simpleName}")
                }
            }
        }
    }

    fun closeShell() {
        terminalJob?.cancel()
        terminalJob = null
        runCatching { shell?.close() }
        shell = null
    }


    // ---------------------------------------------------------------------------
    // Operator sessions and the management reads. The session token, when the
    // operator signed in as an operator, replaces the Agent token on these
    // routes. The password never reaches this far: it is sent once by
    // `signInOperator` and then dropped.

    fun signInOperator(operator: String, password: String) {
        if (management.sessionBusy) return
        val name = operator.trim()
        if (name.isEmpty()) return
        val port = connection.localPort
        if (port == null) {
            management = management.copy(sessionError = "no-forward")
            addLog("operator sign-in: no live forward")
            return
        }
        management = management.copy(sessionBusy = true, sessionError = null)
        viewModelScope.launch {
            val answer = runCatching { ManagementApiClient().login(port, name, password) }
                .getOrElse { error ->
                    addLog("operator sign-in failed: ${error.javaClass.simpleName}")
                    return@launch
                }
            management = management.copy(sessionBusy = false)
            val grant = answer.value
            if (answer.status == 200 && AuthRules.accepted(grant, 200)) {
                acceptGrant(grant)
                addLog("operator signed in: ${grant?.operator}:${grant?.role}")
            } else {
                val failure = AuthRules.failure(answer.status, answer.reason)
                management = management.copy(sessionError = failure.name)
                addLog("operator sign-in refused: ${failure.name}")
            }
        }
    }

    fun signOutOperator() {
        if (management.sessionBusy) return
        val port = connection.localPort
        val token = storedCredential()
        if (port != null && token != null) {
            management = management.copy(sessionBusy = true)
            viewModelScope.launch {
                runCatching { ManagementApiClient().logout(port, token) }
                runCatching { sessionStore.clear() }
                storedSessionActive = false
                management = management.copy(
                    sessionBusy = false,
                    sessionOperator = null,
                    sessionRole = null,
                    sessionExpiresUnix = null,
                    sessionError = null,
                )
            }
        } else {
            runCatching { sessionStore.clear() }
            storedSessionActive = false
            management = management.copy(
                sessionOperator = null, sessionRole = null, sessionExpiresUnix = null, sessionError = null,
            )
        }
        addLog("operator signed out")
    }

    fun renewSession() {
        if (management.sessionBusy) return
        val port = connection.localPort
        val token = storedCredential() ?: run {
            management = management.copy(sessionError = "expired")
            return
        }
        if (port == null) {
            management = management.copy(sessionError = "no-forward")
            return
        }
        management = management.copy(sessionBusy = true, sessionError = null)
        viewModelScope.launch {
            val answer = runCatching { ManagementApiClient().renew(port, token) }
                .getOrElse { error ->
                    management = management.copy(sessionBusy = false, sessionError = "other")
                    addLog("session renewal failed: ${error.javaClass.simpleName}")
                    return@launch
                }
            val grant = answer.value
            management = management.copy(sessionBusy = false)
            if (answer.status == 200 && AuthRules.accepted(grant, 200)) {
                acceptGrant(grant)
                addLog("session renewed")
            } else {
                val failure = AuthRules.failure(answer.status, answer.reason)
                management = management.copy(sessionError = failure.name)
                addLog("session renewal refused: ${failure.name}")
            }
        }
    }

    /** Re-reads who the Agent says this credential is; a 401 drops the local session display. */
    fun refreshSession() {
        if (management.sessionBusy) return
        val port = connection.localPort
        val credential = storedCredential() ?: selected?.agentToken?.takeIf { it.isNotBlank() }
        if (port == null || credential == null) return
        management = management.copy(sessionBusy = true)
        viewModelScope.launch {
            val answer = runCatching { ManagementApiClient().whoAmI(port, credential) }.getOrNull()
            management = management.copy(sessionBusy = false)
            if (answer == null) {
                management = management.copy(sessionError = "other")
                addLog("session read failed")
                return@launch
            }
            if (answer.status == 401 || answer.status == 503) {
                val failure = AuthRules.failure(answer.status, answer.reason)
                if (storedSessionActive) {
                    runCatching { sessionStore.clear() }
                    storedSessionActive = false
                    management = management.copy(
                        sessionOperator = null, sessionRole = null, sessionExpiresUnix = null,
                    )
                }
                management = management.copy(sessionError = failure.name)
                addLog("session refused by the Agent: ${failure.name}")
                return@launch
            }
            val identity = answer.value
            if (identity == null) {
                management = management.copy(sessionError = "other")
                addLog("identity document not published")
                return@launch
            }
            management = management.copy(
                sessionOperator = identity.operator ?: identity.kind,
                sessionRole = identity.roleOrNull,
                sessionExpiresUnix = identity.expiresUnix,
                sessionError = null,
            )
        }
    }

    fun refreshOperations(offset: Int? = null) {
        val filter = currentFilter(offset ?: management.operationsOffset)
        loadPage(filter, append = offset != null && offset != 0 && management.operations.isNotEmpty())
    }

    fun applyOperationsFilters(kind: String, state: String, target: String, from: String, to: String) {
        management = management.copy(
            filterKind = kind, filterState = state, filterTarget = target, filterFrom = from, filterTo = to,
            operations = emptyList(), operationsNext = null, operationsOffset = 0,
        )
        loadPage(currentFilter(0), append = false)
    }

    fun moreOperations() {
        val next = management.operationsNext ?: return
        loadPage(currentFilter(next), append = true)
    }

    fun selectOperation(record: io.baft.operator.core.OperationRecord?) {
        management = management.copy(selectedOperation = record)
    }

    fun refreshFleet() {
        val credential = storedCredential() ?: selected?.agentToken?.takeIf { it.isNotBlank() } ?: run {
            management = management.copy(fleetError = "no-credential")
            return
        }
        val port = connection.localPort
        if (port == null) {
            management = management.copy(fleetError = "no-forward")
            addLog("fleet read: no live forward")
            return
        }
        if (management.loading) return
        management = management.copy(loading = true, fleetError = null)
        viewModelScope.launch {
            val answer = runCatching { ManagementApiClient().fleet(port, credential) }.getOrNull()
            management = management.copy(loading = false, readAt = stamp())
            when {
                answer == null -> management = setFleetError("other")
                answer.status == 503 -> management = management.copy(
                    fleetError = "no-store", noStore = true,
                )
                answer.status == 401 -> {
                    dropSession()
                    management = management.copy(fleetError = sessionFailureKey(answer.reason))
                }
                answer.status == 403 -> management = management.copy(fleetError = "forbidden")
                answer.value == null -> management = setFleetError("unavailable")
                else -> {
                    management = management.copy(fleet = answer.value, fleetError = null)
                    addLog("fleet read: ${answer.value.nodes.size} node(s)")
                }
            }
        }
    }

    fun refreshAccounts() {
        val credential = storedCredential() ?: selected?.agentToken?.takeIf { it.isNotBlank() } ?: run {
            management = management.copy(accountsError = "no-credential")
            return
        }
        val port = connection.localPort
        if (port == null) {
            management = management.copy(accountsError = "no-forward")
            return
        }
        if (management.loading) return
        management = management.copy(loading = true, accountsError = null)
        viewModelScope.launch {
            val answer = runCatching { ManagementApiClient().operators(port, credential) }.getOrNull()
            management = management.copy(loading = false, readAt = stamp())
            when {
                answer == null -> management = management.copy(accountsError = "other")
                answer.status == 503 -> management = management.copy(accountsError = "no-store", noStore = true)
                answer.status == 401 -> {
                    dropSession()
                    management = management.copy(accountsError = sessionFailureKey(answer.reason))
                }
                answer.status == 403 -> management = management.copy(accountsError = "forbidden")
                answer.value == null -> management = management.copy(accountsError = "unavailable")
                else -> {
                    management = management.copy(accounts = answer.value.operators, accountsError = null)
                    addLog("account list read: ${answer.value.operators.size}")
                }
            }
        }
    }

    fun createAccount(operator: String, role: Role, password: String) {
        if (management.accountBusy != null) return
        val credential = storedCredential() ?: selected?.agentToken?.takeIf { it.isNotBlank() }
        val port = connection.localPort
        if (credential == null || port == null) return
        val name = operator.trim()
        if (name.isEmpty()) return
        management = management.copy(accountBusy = "create", accountError = null, accountResult = null)
        viewModelScope.launch {
            val answer = runCatching {
                ManagementApiClient().createAccount(port, credential, name, role, password)
            }.getOrNull()
            accountDone(answer, revoked = 0)
        }
    }

    fun changeAccountRole(operator: String, role: Role) =
        accountChange("role:$operator:$role") { port, credential ->
            ManagementApiClient().setRole(port, credential, operator, role)
        }

    fun setAccountDisabled(operator: String, disabled: Boolean) =
        accountChange("${if (disabled) "disable" else "enable"}:$operator") { port, credential ->
            ManagementApiClient().setDisabled(port, credential, operator, disabled)
        }

    fun revokeAccounts(operator: String) =
        accountChange("revoke:$operator") { port, credential ->
            ManagementApiClient().revoke(port, credential, operator)
        }

    /** The expiry the Agent published, shown in the app's time zone. */
    private fun formatUnix(unix: Long?): String {
        if (unix == null) return "unknown"
        val formatter = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm", Locale.US)
            .withZone(ZoneId.systemDefault())
        return formatter.format(Instant.ofEpochSecond(unix))
    }

    fun sessionErrorKey(): String? = management.sessionError

    fun formattedExpiry(unix: Long?): String = formatUnix(unix)

    fun formattedTime(unix: Long?): String = formatUnix(unix)

    fun sessionExpiryKind(): AuthRules.Expiry {
        val now = System.currentTimeMillis() / 1000L
        return AuthRules.expiry(management.sessionExpiresUnix, now)
    }

    fun operationStateLabel(state: String, strings: io.baft.operator.ui.i18n.Strings): String = when (state) {
        "queued" -> strings.opsStateQueued
        "running" -> strings.opsStateRunning
        "succeeded" -> strings.opsStateSucceeded
        "failed" -> strings.opsStateFailed
        "cancelled" -> strings.opsStateCancelled
        "interrupted" -> strings.opsStateInterrupted
        else -> state.ifBlank { strings.unknown }
    }

    fun roleLabel(role: Role?, strings: io.baft.operator.ui.i18n.Strings): String = when (role) {
        Role.VIEWER -> strings.roleViewer
        Role.OPERATOR -> strings.roleOperator
        Role.ADMINISTRATOR -> strings.roleAdministrator
        Role.OWNER -> strings.roleOwner
        null -> strings.unknown
    }

    fun isLastOwner(account: io.baft.operator.core.OperatorAccount): Boolean {
        if (account.roleOrNull != Role.OWNER || account.disabled) return false
        val owners = management.accounts.filter {
            it.roleOrNull == Role.OWNER && !it.disabled
        }
        return owners.size <= 1
    }

    fun canManageAccounts(): Boolean = management.sessionRole == Role.OWNER

    /** Drops the local session display when the Agent refuses the credential as expired/revoked. */
    private fun dropSession() {
        if (!storedSessionActive) return
        runCatching { sessionStore.clear() }
        storedSessionActive = false
        management = management.copy(
            sessionOperator = null,
            sessionRole = null,
            sessionExpiresUnix = null,
        )
    }

    private fun sessionFailureKey(reason: String?): String = when (reason) {
        "session_revoked" -> "revoked"
        "account_disabled" -> "disabled"
        else -> "expired"
    }

    private fun storedCredential(): String? {
        if (!storedSessionActive) return null
        return runCatching { sessionStore.load() }.getOrNull()?.session?.takeIf { it.isNotBlank() }
    }

    private fun acceptGrant(grant: SessionGrant?) {
        val token = grant?.session ?: return
        val name = grant.operator.orEmpty()
        val role = grant.roleOrNull
        val expiry = grant.expiresUnix
        runCatching { sessionStore.save(token, name, role, expiry) }
            .onSuccess { storedSessionActive = true }
            .onFailure { addLog("session could not be sealed: ${it.javaClass.simpleName}") }
        management = management.copy(
            sessionOperator = name.ifBlank { null },
            sessionRole = role,
            sessionExpiresUnix = expiry,
            sessionError = null,
        )
    }

    private fun currentFilter(offset: Int): OperationsFilter {
        val since = OperationsFilter.fromDate(management.filterFrom)
        val untilText = management.filterTo
        val until = OperationsFilter.fromDate(untilText)?.plus(86_400L)
        return OperationsFilter(
            kind = management.filterKind.takeIf { it.isNotBlank() },
            state = management.filterState.takeIf { it.isNotBlank() },
            target = management.filterTarget.takeIf { it.isNotBlank() },
            sinceUnix = since,
            untilUnix = until,
            limit = 25,
            offset = offset,
        )
    }

    private fun loadPage(filter: OperationsFilter, append: Boolean) {
        val credential = storedCredential() ?: selected?.agentToken?.takeIf { it.isNotBlank() } ?: run {
            management = management.copy(error = "no-credential")
            return
        }
        val port = connection.localPort
        if (port == null) {
            management = management.copy(error = "no-forward")
            addLog("ledger read: no live forward")
            return
        }
        if (management.loading) return
        management = management.copy(loading = true, error = null)
        viewModelScope.launch {
            val answer = runCatching { ManagementApiClient().operations(port, credential, filter) }.getOrNull()
            management = management.copy(loading = false, readAt = stamp())
            when {
                answer == null -> management = management.copy(error = "other")
                answer.status == 503 -> management = management.copy(error = "no-store", noStore = true)
                answer.status == 401 -> {
                    dropSession()
                    management = management.copy(error = sessionFailureKey(answer.reason))
                }
                answer.status == 403 -> management = management.copy(error = "forbidden")
                answer.value == null -> management = management.copy(error = "unavailable")
                else -> {
                    val page = answer.value
                    management = management.copy(
                        operations = if (append) {
                            management.operations + page.operations
                        } else {
                            page.operations
                        },
                        operationsTotal = page.total,
                        operationsNext = page.nextOffset,
                        operationsOffset = page.offset,
                        error = null,
                    )
                    addLog("ledger read: ${page.operations.size} record(s)")
                }
            }
        }
    }

    private fun setFleetError(error: String): ManagementState {
        addLog("fleet read failed: $error")
        return management.copy(fleetError = error)
    }

    private fun accountChange(
        busyKey: String,
        action: suspend (Int, String) -> AgentAnswer<io.baft.operator.core.ManagementAnswer>,
    ) {
        if (management.accountBusy != null) return
        val credential = storedCredential() ?: selected?.agentToken?.takeIf { it.isNotBlank() }
        val port = connection.localPort
        if (credential == null || port == null) return
        management = management.copy(accountBusy = busyKey, accountError = null, accountResult = null, accountRevoked = null)
        viewModelScope.launch {
            val answer = runCatching { action(port, credential) }.getOrNull()
            accountDone(answer, revoked = answer?.value?.revokedSessions ?: 0)
        }
    }

    private fun accountDone(
        answer: AgentAnswer<io.baft.operator.core.ManagementAnswer>?,
        revoked: Int,
    ) {
        management = management.copy(accountBusy = null)
        val value = answer?.value
        when {
            answer == null -> management = management.copy(accountError = "other")
            answer.status == 401 -> {
                dropSession()
                management = management.copy(accountError = sessionFailureKey(answer.reason))
            }
            answer.status == 403 -> management = management.copy(accountError = "forbidden")
            answer.status == 409 -> management = management.copy(
                accountError = value?.error ?: "conflict",
            )
            answer.status == 200 || answer.status == 201 -> management = management.copy(
                accountResult = value?.error ?: "ok",
                accountRevoked = if (revoked > 0) revoked else null,
                accountError = null,
            )
            else -> management = management.copy(accountError = value?.error ?: answer.message ?: "other")
        }
        addLog("account change answered: ${answer?.status}")
        refreshAccounts()
    }

    override fun onCleared() {
        closeShell()
        runCatching { session?.close() }
        session = null
        super.onCleared()
    }

    private fun afterReceipt(action: String, receipt: TunnelReceipt) {
        tunnels = tunnels.copy(
            busyAction = null,
            actionResult = receipt.result,
            actionReplayed = receipt.replayed,
            actionError = receipt.reason ?: receipt.error,
        )
        addLog("tunnel $action: ${receipt.result ?: "no result"}${if (receipt.replayed) " (replayed)" else ""}")
        refreshTunnels()
    }

    private fun afterActionFailure(action: String, error: Throwable) {
        val message = Redaction.line(failureText(error))
        tunnels = tunnels.copy(busyAction = null, actionResult = null, actionError = message)
        addLog("tunnel $action failed: $message")
    }

    private fun failureText(error: Throwable): String =
        (error as? AgentApiException)?.message ?: error.message ?: error.javaClass.simpleName

    private fun stamp(): String =
        SimpleDateFormat("HH:mm:ss", Locale.US).format(Date())
}
