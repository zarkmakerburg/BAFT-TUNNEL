package io.baft.operator.ui

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.baft.operator.agent.AgentApiClient
import io.baft.operator.core.AgentStatusReport
import io.baft.operator.core.FieldError
import io.baft.operator.core.HostKeyPin
import io.baft.operator.core.Lang
import io.baft.operator.core.ProfileEdits
import io.baft.operator.core.ProfileValidator
import io.baft.operator.core.Redaction
import io.baft.operator.core.ServerProfile
import io.baft.operator.core.ThemeMode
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

    private fun stamp(): String =
        SimpleDateFormat("HH:mm:ss", Locale.US).format(Date())
}
