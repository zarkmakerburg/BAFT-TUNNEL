package io.baft.operator.ui

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.baft.operator.agent.AgentApiClient
import io.baft.operator.agent.AgentApiException
import io.baft.operator.core.AgentStatusReport
import io.baft.operator.core.FieldError
import io.baft.operator.core.HostKeyPin
import io.baft.operator.core.HostTunnel
import io.baft.operator.core.LifecycleAction
import io.baft.operator.core.Lang
import io.baft.operator.core.ProfileEdits
import io.baft.operator.core.ProfileValidator
import io.baft.operator.core.Redaction
import io.baft.operator.core.ServerProfile
import io.baft.operator.core.ThemeMode
import io.baft.operator.core.TunnelReceipt
import io.baft.operator.core.TunnelRequests
import io.baft.operator.data.AppPreferences
import io.baft.operator.data.ProfileRepository
import io.baft.operator.ssh.HostKeyNotPinned
import io.baft.operator.ssh.JschSshClient
import io.baft.operator.ssh.ShellChannel
import io.baft.operator.ssh.SshConnection
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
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
    var agentCheck by mutableStateOf(AgentCheck.IDLE)
        private set

    private var session: SshConnection? = null
    private var shell: ShellChannel? = null
    private var terminalJob: Job? = null

    val selected: ServerProfile?
        get() = profiles.firstOrNull { it.id == selectedId }

    init {
        try {
            profiles = repository.load()
            selectedId = profiles.firstOrNull()?.id
        } catch (error: Exception) {
            addLog("profiles could not be read: ${error.javaClass.simpleName}")
        }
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
            profiles = emptyList()
            selectedId = null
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
        closeShell()
        runCatching { session?.close() }
        session = null
        connection = ConnectionState()
        agent = AgentSnapshot()
        tunnels = TunnelsState()
        agentCheck = AgentCheck.IDLE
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
