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
import io.baft.operator.ssh.SshClient
import io.baft.operator.ssh.SshSession
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.joinAll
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

class OperatorViewModel @JvmOverloads constructor(
    application: Application,
    private val ssh: SshClient = JschSshClient(),
) : AndroidViewModel(application) {

    private val repository = ProfileRepository(application)
    private val preferences = AppPreferences(application)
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
    var diagnosticsLoading by mutableStateOf(false)
        private set
    var diagnosticsStored by mutableStateOf(false)
        private set
    var geo by mutableStateOf<GeoReport?>(null)
        private set
    var geoError by mutableStateOf<String?>(null)
        private set
    var agentCheck by mutableStateOf(AgentCheck.IDLE)
        private set
    var management by mutableStateOf(ManagementState())
        private set
    var install by mutableStateOf(InstallFlow.disconnected())
        private set

    private var storedSessionActive = false

    private var session: SshSession? = null
    private var shell: ShellChannel? = null
    private var terminalJob: Job? = null
    private var installJob: Job? = null
    private var generation = 0L
    private var enginesSequence = 0L
    // A run supersedes earlier stored-report reads within this connection. Old HTTP work still
    // belongs to connectionWork and drains normally; only its permission to publish is retired.
    private var diagnosticsSequence = 0L
    private var connectionWork = SupervisorJob(viewModelScope.coroutineContext[Job])
    private val hostWrites = mutableMapOf<Any, String>()

    private companion object {
        // Admission and lifecycle invalidation run on the main thread. Register ownership before
        // opening SSH, including across ViewModel replacement. A later owner waits until earlier
        // owners release their forwards and their noncancellable HTTP workers have drained.
        val connectionOwners = mutableListOf<Job>()
    }

    /** A request retains its node and credentials even when the selected profile later changes. */
    private data class NodeTarget(
        val generation: Long,
        val profile: ServerProfile,
        val store: SessionStore,
    )

    private data class LiveContext(val target: NodeTarget, val live: SshSession, val port: Int) {
        val profile: ServerProfile get() = target.profile
    }

    val selected: ServerProfile?
        get() = profiles.firstOrNull { it.id == selectedId }

    init {
        try {
            profiles = repository.load()
            selectedId = profiles.firstOrNull()?.id
        } catch (error: Exception) {
            addLog("profiles could not be read: ${error.javaClass.simpleName}")
        }
        loadSelectedSession()
    }

    private fun loadSelectedSession() {
        storedSessionActive = false
        management = ManagementState()
        val profile = selected ?: return
        runCatching { SessionStore(getApplication(), profile).load() }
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
        if (selectedId == id || profiles.none { it.id == id }) return
        invalidateConnection()
        selectedId = id
        loadSelectedSession()
    }

    private fun sameNode(left: ServerProfile, right: ServerProfile): Boolean =
        left.id == right.id && left.host == right.host && left.sshPort == right.sshPort &&
            left.user == right.user && left.hostKeyPin?.encode() == right.hostKeyPin?.encode()

    private fun target(): NodeTarget? = selected?.let {
        NodeTarget(generation, it, SessionStore(getApplication(), it))
    }

    private fun liveContext(): LiveContext? {
        val target = target() ?: return null
        val live = session ?: return null
        val port = connection.localPort ?: return null
        if (!live.connected || connection.phase != ConnectionState.Phase.CONNECTED) return null
        return LiveContext(target, live, port)
    }

    private fun isCurrent(target: NodeTarget): Boolean =
        target.generation == generation && selected?.let { sameNode(it, target.profile) } == true

    private suspend fun checkCurrent(target: NodeTarget) {
        currentCoroutineContext().ensureActive()
        if (!isCurrent(target)) throw CancellationException("node connection changed")
    }

    private fun launchFor(
        target: NodeTarget,
        write: String? = null,
        action: suspend CoroutineScope.() -> Unit,
    ): Job {
        val writeKey = write?.let { label -> Any().also { hostWrites[it] = label } }
        return viewModelScope.launch(connectionWork) {
            try {
                checkCurrent(target)
                action()
            } finally {
                // A cancelled old job must not clear a new node's pending operation.
                if (isCurrent(target) && writeKey != null) hostWrites.remove(writeKey)
            }
        }
    }

    /** Check ownership on both sides of every suspension, including exceptions and cancellation. */
    private suspend fun <T> request(target: NodeTarget, action: suspend () -> T): Result<T> {
        checkCurrent(target)
        val result = try {
            Result.success(action())
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Result.failure(error)
        }
        checkCurrent(target)
        return result
    }

    private suspend fun <T> request(context: LiveContext, action: suspend () -> T): Result<T> =
        request(context.target, action)

    private fun invalidateConnection() {
        if (hostWrites.isNotEmpty()) {
            addLog(
                "connection to ${selected?.name ?: "server"} closed while ${hostWrites.values.joinToString()} " +
                    "was pending; the host outcome is unknown; reconnect and verify before retrying",
            )
        }
        generation += 1
        connectionWork.cancel()
        connectionOwners.removeAll { it.isCompleted }
        connectionWork = SupervisorJob(viewModelScope.coroutineContext[Job])
        hostWrites.clear()
        installJob = null
        closeShell()
        runCatching { session?.close() }
        session = null
        pendingTrust = null
        busy = false
        connection = ConnectionState()
        agent = AgentSnapshot()
        tunnels = TunnelsState()
        enginesCatalog = null
        enginesError = null
        enginesSequence += 1
        diagnostics = null
        diagnosticsError = null
        diagnosticsBusy = false
        diagnosticsLoading = false
        diagnosticsStored = false
        diagnosticsSequence += 1
        geo = null
        geoError = null
        agentCheck = AgentCheck.IDLE
        terminal = ""
        install = InstallFlow.disconnected()
        management = ManagementState()
        storedSessionActive = false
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
        val previous = profiles.firstOrNull { it.id == profile.id }
        val identityChanged = previous != null && !sameNode(previous, profile)
        val selectionChanged = selectedId != profile.id || identityChanged ||
            selected?.localForwardPort != profile.localForwardPort
        if (identityChanged && !clearSavedSession(requireNotNull(previous))) {
            return listOf(FieldError("save", "the previous node session could not be removed"))
        }
        val next = ProfileEdits.upsert(profiles, profile)
        val committed = ProfileEdits.commit(next) { repository.save(it) }
        if (committed == null) {
            addLog("profile could not be saved: the profile file could not be written")
            return listOf(FieldError("save", "the profile file could not be written"))
        }
        if (selectionChanged) invalidateConnection()
        profiles = committed
        selectedId = profile.id
        if (selectionChanged) loadSelectedSession()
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
        val removed = profiles.firstOrNull { it.id == id } ?: return
        if (!clearSavedSession(removed)) return
        val next = ProfileEdits.remove(profiles, id)
        val committed = ProfileEdits.commit(next) { repository.save(it) }
        if (committed == null) {
            addLog("profile could not be deleted: the profile file could not be written")
            return
        }
        val deletingSelected = selectedId == id
        if (deletingSelected) invalidateConnection()
        profiles = committed
        if (deletingSelected) {
            selectedId = committed.firstOrNull()?.id
            loadSelectedSession()
        }
        addLog("profile deleted")
    }

    /** Do not replace/delete an identity while its old persisted credential could be resurrected. */
    private fun clearSavedSession(profile: ServerProfile): Boolean {
        val result = runCatching { SessionStore(getApplication(), profile).clear() }
        if (result.isFailure) {
            addLog("node session could not be removed: ${result.exceptionOrNull()?.javaClass?.simpleName}")
            return false
        }
        if (selected?.let { sameNode(it, profile) } == true) {
            storedSessionActive = false
            management = management.copy(sessionOperator = null, sessionRole = null, sessionExpiresUnix = null)
        }
        return true
    }

    fun deleteAllData() {
        invalidateConnection()
        try {
            repository.deleteAll()
            SessionStore.clearAll(getApplication())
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
        if (selected == null) {
            addLog("no server selected")
            return
        }
        if (connection.phase == ConnectionState.Phase.CONNECTING) return
        invalidateConnection()
        loadSelectedSession()
        val target = target() ?: return
        val owner = connectionWork
        val draining = connectionOwners.toList()
        connectionOwners.add(owner)
        connection = ConnectionState(ConnectionState.Phase.CONNECTING)
        busy = true
        launchFor(target) {
            // HTTP IO can outlive cancellation. Never give a reused local port to another node
            // until every worker that could still send the previous node's credentials has ended.
            draining.joinAll()
            checkCurrent(target)
            connectionOwners.removeAll { it.isCompleted }
            var opened: SshSession? = null
            val messages = mutableListOf<String>()
            try {
                val result = request(target) {
                    withContext(Dispatchers.IO) {
                        ssh.connect(target.profile) { messages.add(it) }.also { opened = it }
                    }
                }
                busy = false
                messages.forEach(::addLog)
                result.onSuccess { connected ->
                    session = connected
                    connection = ConnectionState(
                        ConnectionState.Phase.CONNECTED,
                        localPort = connected.localForwardPort,
                        hostKey = connected.hostKeyFingerprint,
                    )
                    addLog("connected; Agent forward on 127.0.0.1:${connected.localForwardPort}")
                    refreshAgent()
                    refreshEngines()
                    refreshDiagnostics()
                    refreshGeo()
                    if (storedSessionActive) refreshSession()
                }.onFailure { error ->
                    if (error is HostKeyNotPinned) {
                        pendingTrust = PendingTrust(target.profile.id, error.fingerprint)
                        connection = ConnectionState()
                        addLog("first connection to ${target.profile.host}: the key is not pinned yet")
                    } else {
                        val message = Redaction.line(error.message ?: error.javaClass.simpleName)
                        connection = ConnectionState(ConnectionState.Phase.FAILED, message = message)
                        addLog("connection failed: $message")
                    }
                }
            } finally {
                // withContext can be cancelled after SSH opened but before it returns the object.
                // Ownership is transferred only by assigning this exact session above.
                if (opened !== session) runCatching { opened?.close() }
                // A refused/failed connection has no forward to own. Do not block a replacement
                // controller until someone explicitly disconnects a connection that never opened.
                if (opened == null || opened !== session) owner.cancel()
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
        invalidateConnection()
        loadSelectedSession()
        addLog("disconnected")
    }

    fun refreshAgent() {
        val context = liveContext() ?: run {
            addLog("no live forward to read the Agent API")
            return
        }
        launchFor(context.target) {
            request(context) { agentApi.status(context.port, context.profile.agentToken) }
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
        val context = liveContext() ?: run {
            tunnels = tunnels.copy(error = null)
            addLog("no live forward to read the tunnel list")
            return
        }
        if (tunnels.loading || tunnels.busyAction != null) return
        tunnels = tunnels.copy(loading = true, error = null)
        launchFor(context.target) {
            request(context) { agentApi.tunnels(context.port, context.profile.agentToken) }
                .onSuccess { list ->
                    tunnels = TunnelsState(tunnels = list.tunnels, readAt = stamp())
                    addLog("tunnel list read: ${list.tunnels.size} of ${list.total}")
                }
                .onFailure { error ->
                    val message = Redaction.line(failureText(error))
                    tunnels = tunnels.copy(loading = false, error = message)
                    addLog("tunnel list failed: $message")
                }
        }
    }

    /** Reads the engine catalog from the Agent, preserving failures separately from evidence. */
    fun refreshEngines() {
        val context = liveContext() ?: return
        val sequence = ++enginesSequence
        launchFor(context.target) {
            val answer = request(context) { agentApi.engines(context.port, context.profile.agentToken) }
            if (sequence != enginesSequence) {
                addLog("engine catalog read ignored: a newer request owns the catalog")
                return@launchFor
            }
            answer
                .onSuccess { cat ->
                    enginesCatalog = cat
                    enginesError = null
                    addLog("engine catalog read: ${cat.engines.size}")
                }
                .onFailure { error ->
                    val message = Redaction.line(featureFailureText(error))
                    enginesCatalog = null
                    enginesError = message
                    addLog("engine catalog failed: $message")
                }
        }
    }

    /** Reads the diagnostics report the Agent stored. Null means none yet. */
    fun refreshDiagnostics() {
        val context = liveContext() ?: return
        if (diagnosticsBusy) return
        val sequence = ++diagnosticsSequence
        diagnosticsLoading = true
        launchFor(context.target) {
            val answer = request(context) { agentApi.diagnostics(context.port, context.profile.agentToken) }
            if (sequence != diagnosticsSequence) {
                addLog("diagnostics read ignored: a newer request owns the report")
                return@launchFor
            }
            diagnosticsLoading = false
            diagnosticsStored = answer.getOrNull() != null
            answer
                .onSuccess { report ->
                    diagnostics = report
                    diagnosticsError = null
                    addLog(if (report == null) "no diagnostics report stored" else "diagnostics read: ${report.tiers.size} tiers")
                }
                .onFailure { error ->
                    val message = Redaction.line(featureFailureText(error))
                    diagnostics = null
                    diagnosticsError = message
                    addLog("diagnostics read failed: $message")
                }
        }
    }

    /** Runs every diagnostics tier on the Agent. A command finishing is not a pass; the report says. */
    fun runDiagnostics() {
        val context = liveContext() ?: return
        if (diagnosticsBusy) return
        val sequence = ++diagnosticsSequence
        diagnosticsBusy = true
        diagnosticsLoading = false
        diagnosticsStored = false
        diagnostics = null
        diagnosticsError = null
        launchFor(context.target, write = "diagnostics run") {
            val answer = request(context) { agentApi.runDiagnostics(context.port, context.profile.agentToken) }
            if (sequence != diagnosticsSequence) return@launchFor
            answer
                .onSuccess { report ->
                    diagnostics = report
                    diagnosticsError = null
                    addLog("diagnostics ran: verified=${report.isVerified}")
                }
                .onFailure { error ->
                    val message = Redaction.line(featureFailureText(error))
                    val code = (error as? AgentApiException)?.httpCode
                    val unconfirmed = code == null || code >= 500
                    val outcome = if (unconfirmed) {
                        "diagnostics outcome is unconfirmed; read the stored report before retrying: $message"
                    } else {
                        "diagnostics run refused: $message"
                    }
                    diagnosticsError = outcome
                    addLog(outcome)
                }
            diagnosticsBusy = false
        }
    }

    /** Reads the country of the local and peer node. Country only, never the address. */
    fun refreshGeo() {
        val context = liveContext() ?: return
        launchFor(context.target) {
            request(context) { agentApi.geo(context.port, context.profile.agentToken) }
                .onSuccess { report ->
                    geo = report
                    geoError = null
                    addLog("geo read: local=${report.local?.code}, peer=${report.peer?.code}")
                }
                .onFailure { error ->
                    val message = Redaction.line(featureFailureText(error))
                    geo = null
                    geoError = message
                    addLog("geo read failed: $message")
                }
        }
    }

    /** Start, stop or restart the instance this Agent controls. One action at a time. */
    fun tunnelAction(action: LifecycleAction) {
        val context = liveContext() ?: run {
            tunnels = tunnels.copy(actionError = "no live forward")
            addLog("tunnel ${action.wire} refused: no live forward")
            return
        }
        if (tunnels.busyAction != null || tunnels.loading) return
        val body = TunnelRequests.lifecycle(action, TunnelRequests.newIdempotencyKey())
        tunnels = tunnels.copy(
            busyAction = action.wire, actionResult = null, actionReplayed = false, actionError = null,
        )
        launchFor(context.target, write = "tunnel ${action.wire}") {
            request(context) { agentApi.lifecycle(context.port, context.profile.agentToken, body) }
                .onSuccess { receipt -> afterReceipt(action.wire, receipt) }
                .onFailure { error -> afterActionFailure(action.wire, error) }
        }
    }

    /** Changes the peer addresses of a forward instance; the Agent keeps ports, keys and identities. */
    fun editTunnel(peerHost: String, backupHosts: List<String>) {
        val context = liveContext() ?: run {
            tunnels = tunnels.copy(actionError = "no live forward")
            addLog("tunnel edit refused: no live forward")
            return
        }
        if (tunnels.busyAction != null || tunnels.loading) return
        val body = TunnelRequests.edit(
            TunnelRequests.newIdempotencyKey(), peerHost.trim(),
            backupHosts.map { it.trim() }.filter { it.isNotEmpty() },
        )
        tunnels = tunnels.copy(
            busyAction = "edit", actionResult = null, actionReplayed = false, actionError = null,
        )
        launchFor(context.target, write = "tunnel edit") {
            request(context) { agentApi.editTunnel(context.port, context.profile.agentToken, body) }
                .onSuccess { receipt -> afterReceipt("edit", receipt) }
                .onFailure { error -> afterActionFailure("edit", error) }
        }
    }

    /** Removes the instance this Agent controls; [confirmName] must repeat its name. */
    fun removeTunnel(confirmName: String) {
        val context = liveContext() ?: run {
            tunnels = tunnels.copy(actionError = "no live forward")
            addLog("tunnel remove refused: no live forward")
            return
        }
        if (tunnels.busyAction != null || tunnels.loading) return
        val body = TunnelRequests.remove(TunnelRequests.newIdempotencyKey(), confirmName.trim())
        tunnels = tunnels.copy(
            busyAction = "remove", actionResult = null, actionReplayed = false, actionError = null,
        )
        launchFor(context.target, write = "tunnel remove") {
            request(context) { agentApi.removeTunnel(context.port, context.profile.agentToken, body) }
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
        val context = liveContext() ?: run {
            agentCheck = AgentCheck.UNREACHABLE
            addLog("verify: no live forward; connect to the server first")
            return
        }
        if (agentCheck == AgentCheck.RUNNING) return
        agentCheck = AgentCheck.RUNNING
        launchFor(context.target) {
            if (!request(context) { agentApi.health(context.port) }.getOrDefault(false)) {
                agentCheck = AgentCheck.UNREACHABLE
                addLog("verify: nothing answers on the forward; the Agent is not installed or not running")
                return@launchFor
            }
            addLog("verify: the Agent health route answered")
            request(context) { agentApi.status(context.port, context.profile.agentToken) }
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
        val context = liveContext() ?: run {
            install = install.copy(stage = InstallStage.DISCONNECTED, failure = InstallFailure.NO_SESSION)
            addLog("install check: no live SSH session")
            return
        }
        val instance = install.instance
        if (!InstallGuide.validInstanceName(instance)) {
            install = install.copy(stage = InstallStage.NOT_INSTALLED, failure = null)
            addLog("install check: the instance name is not valid")
            return
        }
        val command = AgentInstaller.probeCommand(instance)
        install = InstallFlow.checking(install)
        installJob = launchFor(context.target) {
            val probe = request(context) {
                withContext(Dispatchers.IO) {
                    val answer = context.live.exec(command, timeoutMs = 30_000)
                    if (answer.timedOut) null else AgentInstaller.parseProbe(answer.stdout)
                }
            }.getOrNull()
            if (probe == null) {
                install = InstallFlow.failed(install, InstallFailure.SSH_LOST)
                addLog("install check: the server did not answer")
                return@launchFor
            }
            addLog(
                "install check: unit=${probe.activeState ?: "absent"} token=${probe.tokenPresent} " +
                    "root=${probe.isRoot}",
            )
            install = InstallFlow.checked(install, probe)
            if (probe.presence == AgentPresence.RUNNING) confirmAgentAnswers(context)
        }
    }

    /** Shows the confirmation. The install itself starts only from [confirmInstall]. */
    fun requestInstall() {
        install = InstallFlow.request(install)
        addLog("install requested: waiting for the operator's confirmation")
    }

    fun cancelInstall() {
        if (install.stage != InstallStage.CONFIRMING) {
            if (install.busy) addLog("the running install cannot be rolled back by dismissing its screen")
            return
        }
        install = InstallFlow.cancel(install)
        addLog("install confirmation dismissed; no installer was started")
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
        val context = liveContext()
        val instance = install.instance
        if (!InstallGuide.validInstanceName(instance)) return
        if (context == null) {
            install = InstallFlow.failed(install, InstallFailure.NO_SESSION)
            return
        }
        if (install.stage != InstallStage.CONFIRMING) {
            if (install.busy) install = install.copy(failure = InstallFailure.BUSY)
            return
        }
        val command = AgentInstaller.installCommand(instance)
        install = InstallFlow.confirmed(install)
        addLog("install started over the SSH session to ${context.profile.name}")
        installJob = launchFor(context.target, write = "Agent installation") {
            val lines = Channel<String>(Channel.UNLIMITED)
            val collector = launch {
                for (line in lines) {
                    checkCurrent(context.target)
                    if (line.isNotBlank()) install = InstallFlow.output(install, listOf(Redaction.line(line)))
                }
            }
            val answer = try {
                request(context) {
                    withContext(Dispatchers.IO) {
                        context.live.exec(command, timeoutMs = 15 * 60_000) { line -> lines.trySend(line) }
                    }
                }.getOrNull()
            } finally {
                lines.close()
            }
            collector.join()
            checkCurrent(context.target)
            if (answer == null || answer.timedOut) {
                install = InstallFlow.failed(install, InstallFailure.SSH_LOST)
                addLog("install: the SSH session ended before a final result; the host outcome is unknown")
                return@launchFor
            }
            if (!answer.ok) {
                install = InstallFlow.failed(
                    install, InstallFailure.INSTALL_FAILED,
                    AgentInstaller.tail(answer.stderr.ifBlank { answer.stdout }),
                )
                addLog("install failed: exit ${answer.exitCode}")
                return@launchFor
            }
            install = InstallFlow.step(install, InstallStep.DOWNLOAD, StepState.DONE)
            install = InstallFlow.step(install, InstallStep.INSTALL, StepState.DONE)
            install = InstallFlow.step(install, InstallStep.TOKEN, StepState.RUNNING)
            val tokenAnswer = request(context) {
                withContext(Dispatchers.IO) {
                    context.live.exec(AgentInstaller.readTokenCommand(), timeoutMs = 20_000)
                }
            }.getOrNull()
            val token = tokenAnswer?.takeIf { it.ok }?.stdout?.let(AgentInstaller::cleanToken)
            if (token == null) {
                install = InstallFlow.failed(install, InstallFailure.TOKEN_REFUSED)
                addLog("install: the installer finished but the token file could not be read")
                return@launchFor
            }
            // Preserve a display-name/password edit, but never substitute the currently selected
            // node for the immutable target that produced this token.
            val original = profiles.firstOrNull { sameNode(it, context.profile) } ?: return@launchFor
            val saved = saveProfile(original.copy(agentToken = token))
            if (saved.isNotEmpty()) {
                install = InstallFlow.failed(install, InstallFailure.API_UNREACHABLE)
                addLog("install: the token could not be sealed in the profile")
                return@launchFor
            }
            addLog("install: the Agent token was sealed in the profile")
            install = InstallFlow.step(install, InstallStep.TOKEN, StepState.DONE)
            install = InstallFlow.step(install, InstallStep.VERIFY, StepState.RUNNING)
            val probe = request(context) {
                withContext(Dispatchers.IO) {
                    AgentInstaller.parseProbe(
                        context.live.exec(AgentInstaller.probeCommand(instance), timeoutMs = 30_000).stdout,
                    )
                }
            }.getOrNull()
            if (probe != null && probe.activeState != null && probe.activeState != "active") {
                install = InstallFlow.failed(install, InstallFailure.SERVICE_INACTIVE)
                addLog("install: the Agent unit is not active (${probe.activeState})")
                return@launchFor
            }
            val health = request(context) { agentApi.health(context.port) }.getOrDefault(false)
            if (!health) {
                install = InstallFlow.failed(install, InstallFailure.HEALTH_UNREACHABLE)
                addLog("install: /v1/health did not answer after the install")
                return@launchFor
            }
            val status = request(context) { agentApi.status(context.port, token) }.getOrNull()
            if (status == null) {
                install = InstallFlow.failed(install, InstallFailure.API_UNREACHABLE)
                addLog("install: /v1/status did not accept the token")
                return@launchFor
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
    private suspend fun confirmAgentAnswers(context: LiveContext) {
        if (!request(context) { agentApi.health(context.port) }.getOrDefault(false)) {
            install = InstallFlow.failed(install, InstallFailure.HEALTH_UNREACHABLE)
            return
        }
        val status = request(context) { agentApi.status(context.port, context.profile.agentToken) }.getOrNull()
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
        val context = liveContext() ?: run {
            addLog("open a connection before the terminal")
            return
        }
        if (terminalJob != null) return
        terminalJob = launchFor(context.target) {
            var opened: ShellChannel? = null
            try {
                val channel = request(context) {
                    withContext(Dispatchers.IO) { context.live.openShell().also { opened = it } }
                }.getOrElse { error ->
                    addLog("terminal could not open: ${Redaction.line(failureText(error))}")
                    return@launchFor
                }
                shell = channel
                terminal = ""
                addLog("terminal opened")
                val buffer = ByteArray(4096)
                while (isActive) {
                    val read = request(context) {
                        withContext(Dispatchers.IO) { channel.output.read(buffer) }
                    }.getOrElse { error ->
                        addLog("terminal read stopped: ${error.javaClass.simpleName}")
                        return@launchFor
                    }
                    if (read < 0) break
                    terminal = (terminal + String(buffer, 0, read, Charsets.UTF_8)).takeLast(40_000)
                }
            } finally {
                runCatching { opened?.close() }
                if (isCurrent(context.target) && shell === opened) {
                    shell = null
                    terminalJob = null
                    addLog("terminal closed")
                }
            }
        }
    }

    fun sendTerminal(text: String) {
        val context = liveContext() ?: return
        val channel = shell ?: run {
            addLog("terminal is not open")
            return
        }
        launchFor(context.target, write = "terminal input") {
            request(context) {
                withContext(Dispatchers.IO) {
                    channel.input.write(text.toByteArray(Charsets.UTF_8))
                    channel.input.flush()
                }
            }.onFailure { error -> addLog("terminal write failed: ${error.javaClass.simpleName}") }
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
        val context = liveContext() ?: run {
            management = management.copy(sessionError = "no-forward")
            addLog("operator sign-in: no live forward")
            return
        }
        management = management.copy(sessionBusy = true, sessionError = null)
        launchFor(context.target, write = "operator sign-in") {
            val answer = request(context) { ManagementApiClient().login(context.port, name, password) }
                .getOrElse { error ->
                    management = management.copy(sessionBusy = false, sessionError = "other")
                    addLog("operator sign-in failed: ${error.javaClass.simpleName}")
                    return@launchFor
                }
            management = management.copy(sessionBusy = false)
            val grant = answer.value
            if (answer.status == 200 && AuthRules.accepted(grant, 200)) {
                if (acceptGrant(context.target, grant)) {
                    addLog("operator signed in: ${grant?.operator}:${grant?.role}")
                }
            } else {
                val failure = AuthRules.failure(answer.status, answer.reason)
                management = management.copy(sessionError = failure.name)
                addLog("operator sign-in refused: ${failure.name}")
            }
        }
    }

    fun signOutOperator() {
        if (management.sessionBusy) return
        val target = target() ?: return
        val context = liveContext()
        val token = storedCredential(target)
        // Local sign-out belongs to this captured node, even if the remote logout is interrupted.
        val cleared = runCatching { target.store.clear() }
        if (cleared.isFailure) {
            management = management.copy(sessionError = "other")
            addLog("local operator session could not be removed")
            return
        }
        storedSessionActive = false
        management = ManagementState()
        if (context != null && token != null) {
            management = management.copy(sessionBusy = true)
            launchFor(context.target, write = "operator sign-out") {
                request(context) { ManagementApiClient().logout(context.port, token) }
                management = management.copy(sessionBusy = false)
            }
        }
        addLog("operator signed out locally")
    }

    fun renewSession() {
        if (management.sessionBusy) return
        val context = liveContext() ?: run {
            management = management.copy(sessionError = "no-forward")
            return
        }
        val token = storedCredential(context.target) ?: run {
            management = management.copy(sessionError = "expired")
            return
        }
        management = management.copy(sessionBusy = true, sessionError = null)
        launchFor(context.target, write = "operator session renewal") {
            val answer = request(context) { ManagementApiClient().renew(context.port, token) }
                .getOrElse { error ->
                    management = management.copy(sessionBusy = false, sessionError = "other")
                    addLog("session renewal failed: ${error.javaClass.simpleName}")
                    return@launchFor
                }
            val grant = answer.value
            management = management.copy(sessionBusy = false)
            if (answer.status == 200 && AuthRules.accepted(grant, 200)) {
                if (acceptGrant(context.target, grant)) addLog("session renewed")
            } else {
                val failure = AuthRules.failure(answer.status, answer.reason)
                management = management.copy(sessionError = failure.name)
                addLog("session renewal refused: ${failure.name}")
            }
        }
    }

    /** Re-reads who the Agent says this credential is; a 401 drops this node's local session. */
    fun refreshSession() {
        if (management.sessionBusy) return
        val context = liveContext() ?: return
        val credential = storedCredential(context.target)
            ?: context.profile.agentToken.takeIf { it.isNotBlank() } ?: return
        management = management.copy(sessionBusy = true)
        launchFor(context.target) {
            val answer = request(context) { ManagementApiClient().whoAmI(context.port, credential) }.getOrNull()
            management = management.copy(sessionBusy = false)
            if (answer == null) {
                management = management.copy(sessionError = "other")
                addLog("session read failed")
                return@launchFor
            }
            if (answer.status == 401 || answer.status == 503) {
                val failure = AuthRules.failure(answer.status, answer.reason)
                dropSession(context.target)
                management = management.copy(sessionError = failure.name)
                addLog("session refused by the Agent: ${failure.name}")
                return@launchFor
            }
            val identity = answer.value
            if (identity == null) {
                management = management.copy(sessionError = "other")
                addLog("identity document not published")
                return@launchFor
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
        val context = liveContext() ?: run {
            management = management.copy(fleetError = "no-forward")
            return
        }
        val credential = storedCredential(context.target)
            ?: context.profile.agentToken.takeIf { it.isNotBlank() } ?: run {
                management = management.copy(fleetError = "no-credential")
                return
            }
        if (management.loading) return
        management = management.copy(loading = true, fleetError = null)
        launchFor(context.target) {
            val answer = request(context) { ManagementApiClient().fleet(context.port, credential) }.getOrNull()
            management = management.copy(loading = false, readAt = stamp())
            when {
                answer == null -> management = setFleetError("other")
                answer.status == 503 -> management = management.copy(
                    fleetError = "no-store", noStore = true,
                )
                answer.status == 401 -> {
                    dropSession(context.target)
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
        val context = liveContext() ?: run {
            management = management.copy(accountsError = "no-forward")
            return
        }
        val credential = storedCredential(context.target)
            ?: context.profile.agentToken.takeIf { it.isNotBlank() } ?: run {
                management = management.copy(accountsError = "no-credential")
                return
            }
        if (management.loading) return
        management = management.copy(loading = true, accountsError = null)
        launchFor(context.target) {
            val answer = request(context) { ManagementApiClient().operators(context.port, credential) }.getOrNull()
            management = management.copy(loading = false, readAt = stamp())
            when {
                answer == null -> management = management.copy(accountsError = "other")
                answer.status == 503 -> management = management.copy(accountsError = "no-store", noStore = true)
                answer.status == 401 -> {
                    dropSession(context.target)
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
        val context = liveContext() ?: return
        val credential = storedCredential(context.target)
            ?: context.profile.agentToken.takeIf { it.isNotBlank() } ?: return
        val name = operator.trim()
        if (name.isEmpty()) return
        management = management.copy(accountBusy = "create", accountError = null, accountResult = null)
        launchFor(context.target, write = "account create") {
            val answer = request(context) {
                ManagementApiClient().createAccount(context.port, credential, name, role, password)
            }.getOrNull()
            accountDone(context.target, answer, revoked = 0)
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
    private fun dropSession(target: NodeTarget) {
        if (!isCurrent(target) || !storedSessionActive) return
        runCatching { target.store.clear() }
            .onFailure { addLog("refused session could not be removed: ${it.javaClass.simpleName}") }
        storedSessionActive = false
        management = management.copy(
            sessionOperator = null, sessionRole = null, sessionExpiresUnix = null,
        )
    }

    private fun sessionFailureKey(reason: String?): String = when (reason) {
        "session_revoked" -> "revoked"
        "account_disabled" -> "disabled"
        else -> "expired"
    }

    private fun storedCredential(target: NodeTarget): String? {
        if (!isCurrent(target) || !storedSessionActive) return null
        return runCatching { target.store.load() }.getOrNull()?.session?.takeIf { it.isNotBlank() }
    }

    private fun acceptGrant(target: NodeTarget, grant: SessionGrant?): Boolean {
        if (!isCurrent(target)) return false
        val token = grant?.session ?: return false
        val name = grant.operator.orEmpty()
        val role = grant.roleOrNull
        val expiry = grant.expiresUnix
        val saved = runCatching { target.store.save(token, name, role, expiry) }
        if (saved.isFailure) {
            management = management.copy(sessionError = "other")
            addLog("session could not be sealed: ${saved.exceptionOrNull()?.javaClass?.simpleName}")
            return false
        }
        storedSessionActive = true
        management = management.copy(
            sessionOperator = name.ifBlank { null }, sessionRole = role,
            sessionExpiresUnix = expiry, sessionError = null,
        )
        return true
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
        val context = liveContext() ?: run {
            management = management.copy(error = "no-forward")
            return
        }
        val credential = storedCredential(context.target)
            ?: context.profile.agentToken.takeIf { it.isNotBlank() } ?: run {
                management = management.copy(error = "no-credential")
                return
            }
        if (management.loading) return
        management = management.copy(loading = true, error = null)
        launchFor(context.target) {
            val answer = request(context) { ManagementApiClient().operations(context.port, credential, filter) }.getOrNull()
            management = management.copy(loading = false, readAt = stamp())
            when {
                answer == null -> management = management.copy(error = "other")
                answer.status == 503 -> management = management.copy(error = "no-store", noStore = true)
                answer.status == 401 -> {
                    dropSession(context.target)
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
        val context = liveContext() ?: return
        val credential = storedCredential(context.target)
            ?: context.profile.agentToken.takeIf { it.isNotBlank() } ?: return
        management = management.copy(accountBusy = busyKey, accountError = null, accountResult = null, accountRevoked = null)
        launchFor(context.target, write = "account change") {
            val answer = request(context) { action(context.port, credential) }.getOrNull()
            accountDone(context.target, answer, revoked = answer?.value?.revokedSessions ?: 0)
        }
    }

    private fun accountDone(
        target: NodeTarget,
        answer: AgentAnswer<io.baft.operator.core.ManagementAnswer>?,
        revoked: Int,
    ) {
        management = management.copy(accountBusy = null)
        val value = answer?.value
        when {
            answer == null -> management = management.copy(accountError = "other")
            answer.status == 401 -> {
                dropSession(target)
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
        generation += 1
        connectionWork.cancel()
        connectionOwners.removeAll { it.isCompleted }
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

    private fun featureFailureText(error: Throwable): String {
        val code = (error as? AgentApiException)?.httpCode
        val message = failureText(error)
        return if (code == null) message else "HTTP $code: $message"
    }

    private fun stamp(): String =
        SimpleDateFormat("HH:mm:ss", Locale.US).format(Date())
}
