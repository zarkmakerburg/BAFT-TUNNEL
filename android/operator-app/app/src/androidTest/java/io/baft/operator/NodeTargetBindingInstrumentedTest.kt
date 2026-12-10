package io.baft.operator

import android.app.Application
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.core.AgentInstaller
import io.baft.operator.core.LifecycleAction
import io.baft.operator.core.Role
import io.baft.operator.core.ServerProfile
import io.baft.operator.data.ProfileRepository
import io.baft.operator.data.SessionStore
import io.baft.operator.ssh.ExecResult
import io.baft.operator.ssh.HostKeyNotPinned
import io.baft.operator.ssh.ShellChannel
import io.baft.operator.ssh.SshClient
import io.baft.operator.ssh.SshFailure
import io.baft.operator.ssh.SshSession
import io.baft.operator.ui.ConnectionState
import io.baft.operator.ui.InstallStage
import io.baft.operator.ui.ManagementState
import io.baft.operator.ui.OperatorViewModel
import java.io.File
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Exercises the production ViewModel, real HTTP clients and Android Keystore. Only SSH is replaced:
 * these tests establish node ownership and cancellation behavior, not a real-host SSH/LAB result.
 * Removing selection invalidation or the guarded async result boundaries must fail these cases.
 */
@RunWith(AndroidJUnit4::class)
class NodeTargetBindingInstrumentedTest {
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private val application get() = instrumentation.targetContext.applicationContext as Application
    private val a = ServerProfile(
        id = "node-a", name = "Node A", host = "192.0.2.10", user = "root",
        password = "test-password", agentToken = "agent-token-a",
    )
    private val b = a.copy(id = "node-b", name = "Node B", host = "192.0.2.20", agentToken = "agent-token-b")
    private val models = mutableListOf<OperatorViewModel>()

    @Before
    fun seedTwoNodes() {
        SessionStore.clearAll(application)
        ProfileRepository(application).save(listOf(a, b))
    }

    @After
    fun closeTestConnections() {
        onMain { models.forEach { it.disconnect() } }
        SessionStore.clearAll(application)
        ProfileRepository(application).deleteAll()
    }

    @Test
    fun selectingAnotherNodeClosesTheForwardAndClearsAllNodeEvidence() {
        SessionStore(application, a).save("btops_node_a", "alice", Role.OWNER, 4102444800)
        TestHttpServer { Reply(200, """{"agent":"A"}""") }.use { server ->
            val live = FakeSession(server.port)
            val vm = model { _, _ -> live }
            onMain { vm.connect() }
            await { vm.connection.phase == ConnectionState.Phase.CONNECTED && vm.agent.report != null }
            onMain {
                vm.applyOperationsFilters("old-kind", "old-state", "old-target", "2026-01-01", "2026-02-01")
                vm.select(b.id)
                assertTrue(live.closed)
                assertEquals(b.id, vm.selectedId)
                assertEquals(ConnectionState(), vm.connection)
                assertEquals(ManagementState(), vm.management)
                assertNull(vm.agent.report)
                assertNull(vm.agent.fetchedAt)
                assertTrue(vm.tunnels.tunnels.isEmpty())
                assertNull(vm.pendingTrust)
                assertEquals("", vm.terminal)
                vm.tunnelAction(LifecycleAction.START)
                vm.requestInstall()
                vm.confirmInstall()
            }
            assertTrue("B cannot run a command over A's SSH object", live.commands.isEmpty())
            assertFalse("no B token is sent down A's forward", requests(server).any { it.bearer == b.agentToken })
        }
    }

    @Test
    fun savingAnotherProfileAlsoInvalidatesTheConnectedNode() {
        TestHttpServer { Reply(200, """{"agent":"A"}""") }.use { server ->
            val live = FakeSession(server.port)
            val vm = model { _, _ -> live }
            onMain { vm.connect() }
            await { vm.connection.phase == ConnectionState.Phase.CONNECTED }
            onMain {
                assertTrue(vm.saveProfile(b.copy(name = "Renamed B")).isEmpty())
                assertTrue(live.closed)
                assertEquals(b.id, vm.selectedId)
                assertEquals(ConnectionState(), vm.connection)
                assertEquals(ManagementState(), vm.management)
            }
        }
    }

    @Test
    fun anEndpointEditInvalidatesTheConnectionAndCannotResurrectTheOldSession() {
        SessionStore(application, a).save("btops_node_a", "alice", Role.OWNER, 4102444800)
        TestHttpServer { Reply(200, """{"agent":"A"}""") }.use { server ->
            val live = FakeSession(server.port)
            val vm = model { _, _ -> live }
            onMain { vm.connect() }
            await { vm.connection.phase == ConnectionState.Phase.CONNECTED }
            val renamed = a.copy(name = "New display name", password = "new-password")
            val moved = renamed.copy(host = "192.0.2.99")
            onMain {
                assertTrue(vm.saveProfile(renamed).isEmpty())
                assertFalse("a label/password edit preserves the same live node", live.closed)
                assertEquals("btops_node_a", SessionStore(application, renamed).load()?.session)
                assertTrue(vm.saveProfile(moved).isEmpty())
                assertTrue(live.closed)
                assertEquals(ConnectionState(), vm.connection)
                assertEquals(ManagementState(), vm.management)
                assertNull(SessionStore(application, a).load())
                assertNull(SessionStore(application, moved).load())
                assertTrue(vm.saveProfile(a).isEmpty())
                assertFalse("restoring an old endpoint requires a fresh operator sign-in", vm.management.hasSession)
            }
        }
    }

    @Test
    fun aLateConnectionIsClosedInsteadOfReplacingTheNewNodeConnection() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        TestHttpServer { Reply(200, """{"agent":"B"}""") }.use { server ->
            val old = FakeSession(server.port)
            val current = FakeSession(server.port)
            val currentOpens = AtomicInteger()
            val vm = model { profile, _ ->
                if (profile.id == a.id) {
                    started.countDown()
                    assertTrue(release.await(10, TimeUnit.SECONDS))
                    old
                } else {
                    assertTrue("the cancelled connection is closed before B can open", old.closed)
                    currentOpens.incrementAndGet()
                    current
                }
            }
            try {
                onMain { vm.connect() }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                onMain { vm.select(b.id); vm.connect() }
                instrumentation.waitForIdleSync()
                onMain {
                    assertEquals(ConnectionState.Phase.CONNECTING, vm.connection.phase)
                    assertEquals("a new forward must wait for the old SSH worker", 0, currentOpens.get())
                }
                release.countDown()
                await { old.closed && vm.agent.report?.agent == "B" }
                onMain {
                    assertEquals(b.id, vm.selectedId)
                    assertEquals(ConnectionState.Phase.CONNECTED, vm.connection.phase)
                    assertEquals("B", vm.agent.report?.agent)
                    assertFalse(current.closed)
                }
            } finally {
                release.countDown()
            }
        }
    }

    @Test
    fun anOldStatusResponseCannotBecomeTheNewNodesStatus() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        TestHttpServer {
            started.countDown()
            assertTrue(release.await(10, TimeUnit.SECONDS))
            Reply(200, """{"agent":"A-late"}""")
        }.use { oldServer ->
            TestHttpServer { Reply(200, """{"agent":"B"}""") }.use { newServer ->
                val old = FakeSession(oldServer.port)
                val currentOpens = AtomicInteger()
                val vm = model { profile, _ ->
                    if (profile.id == a.id) old else {
                        currentOpens.incrementAndGet()
                        FakeSession(newServer.port)
                    }
                }
                try {
                    onMain { vm.connect() }
                    assertTrue(started.await(5, TimeUnit.SECONDS))
                    onMain { vm.select(b.id); vm.connect() }
                    instrumentation.waitForIdleSync()
                    onMain {
                        assertNull(vm.agent.report)
                        assertEquals("a new forward must wait for the old HTTP worker", 0, currentOpens.get())
                    }
                    release.countDown()
                    // B is allowed to open only after the cancelled A HTTP worker has ended.
                    await { vm.agent.report?.agent == "B" }
                    onMain {
                        assertTrue(old.closed)
                        assertEquals("B", vm.agent.report?.agent)
                        assertNull(vm.agent.error)
                    }
                    assertTrue(requests(oldServer).all { it.bearer == a.agentToken })
                    assertTrue(requests(newServer).all { it.bearer == b.agentToken })
                } finally {
                    release.countDown()
                }
            }
        }
    }

    @Test
    fun aFreshViewModelWaitsForTheClearedOwnersHttpWorkerBeforeReusingItsPort() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val nextOpens = AtomicInteger()
        TestHttpServer { request ->
            if (request.bearer == a.agentToken) {
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                Reply(200, """{"agent":"old-A"}""")
            } else Reply(200, """{"agent":"B"}""")
        }.use { server ->
            val oldSession = FakeSession(server.port)
            val previous = model { _, _ -> oldSession }
            val previousStore = ViewModelStore()
            onMain {
                val managed = ViewModelProvider(previousStore, object : ViewModelProvider.Factory {
                    @Suppress("UNCHECKED_CAST")
                    override fun <T : ViewModel> create(modelClass: Class<T>): T {
                        require(modelClass == OperatorViewModel::class.java)
                        return previous as T
                    }
                })[OperatorViewModel::class.java]
                assertTrue(managed === previous)
                managed.connect()
            }
            try {
                assertTrue(started.await(5, TimeUnit.SECONDS))
                val replacement = model { _, _ ->
                    nextOpens.incrementAndGet()
                    FakeSession(server.port)
                }
                // Start replacement admission before clearing the old owner as well: observing
                // retirement only after onCleared would miss a connector already opening SSH.
                onMain { replacement.select(b.id); replacement.connect(); previousStore.clear() }
                instrumentation.waitForIdleSync()
                onMain {
                    assertTrue(oldSession.closed)
                    assertEquals(0, nextOpens.get())
                    assertEquals(ConnectionState.Phase.CONNECTING, replacement.connection.phase)
                    assertNull(replacement.agent.report)
                }
                release.countDown()
                await { replacement.agent.report?.agent == "B" }
                onMain {
                    assertNull(previous.agent.report)
                    assertEquals(b.id, replacement.selectedId)
                    assertEquals(1, nextOpens.get())
                }
                assertEquals(listOf(a.agentToken, b.agentToken), requests(server).map { it.bearer })
            } finally {
                release.countDown()
                onMain { previousStore.clear() }
            }
        }
    }

    @Test
    fun failedAndUntrustedConnectionsReleaseTheirOwnershipForTheNextController() {
        TestHttpServer { Reply(200, """{"agent":"B"}""") }.use { server ->
            // Merely constructing a controller must not acquire connection ownership.
            model { _, _ -> error("the idle controller must not connect") }
            for (failure in listOf(SshFailure("refused"), HostKeyNotPinned("SHA256:untrusted"))) {
                val failed = model { _, _ -> throw failure }
                val replacement = model { _, _ -> FakeSession(server.port) }
                try {
                    onMain { failed.connect() }
                    await {
                        failed.connection.phase == ConnectionState.Phase.FAILED || failed.pendingTrust != null
                    }
                    // The old controller remains alive, with no explicit disconnect or clearing.
                    onMain { replacement.select(b.id); replacement.connect() }
                    await { replacement.agent.report?.agent == "B" }
                    onMain {
                        assertEquals(b.id, replacement.selectedId)
                        assertEquals(ConnectionState.Phase.CONNECTED, replacement.connection.phase)
                    }
                } finally {
                    onMain { failed.disconnect(); replacement.disconnect() }
                }
            }
        }
    }

    @Test
    fun deletingAConnectingNodeDiscardsItsLateTrustPrompt() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        TestHttpServer { Reply(200, """{"agent":"B"}""") }.use { server ->
            val vm = model { profile, _ ->
                if (profile.id == a.id) {
                    started.countDown()
                    assertTrue(release.await(10, TimeUnit.SECONDS))
                    throw HostKeyNotPinned("SHA256:old-node")
                } else FakeSession(server.port)
            }
            try {
                onMain { vm.connect() }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                onMain {
                    vm.deleteProfile(a.id)
                    assertEquals(b.id, vm.selectedId)
                    assertEquals(ConnectionState(), vm.connection)
                    assertFalse(vm.busy)
                    assertNull(vm.pendingTrust)
                    vm.connect()
                }
                release.countDown()
                await { vm.agent.report?.agent == "B" }
                onMain {
                    assertEquals(b.id, vm.selectedId)
                    assertEquals(ConnectionState.Phase.CONNECTED, vm.connection.phase)
                    assertFalse(vm.busy)
                    assertNull("A's completed handshake cannot ask for trust under B", vm.pendingTrust)
                }
            } finally {
                release.countDown()
            }
        }
    }

    @Test
    fun switchingDuringInstallNeverReadsOrSavesATokenForTheNewNode() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val finished = CountDownLatch(1)
        TestHttpServer { Reply(200, """{"agent":"A"}""") }.use { server ->
            val live = FakeSession(server.port) { command ->
                assertEquals(AgentInstaller.installCommand("original"), command)
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                finished.countDown()
                ExecResult(0, "installation finished", "", false)
            }
            val vm = model { profile, _ -> if (profile.id == a.id) live else FakeSession(server.port) }
            try {
                onMain { vm.connect() }
                await { vm.connection.phase == ConnectionState.Phase.CONNECTED }
                onMain { vm.setInstallInstance("original"); vm.requestInstall(); vm.confirmInstall() }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                onMain { vm.select(b.id); vm.setInstallInstance("different") }
                release.countDown()
                assertTrue(finished.await(5, TimeUnit.SECONDS))
                onMain { vm.connect() }
                // The new connection can become ready only after all old installer callbacks end.
                await { vm.connection.phase == ConnectionState.Phase.CONNECTED }
                onMain {
                    assertTrue(live.closed)
                    assertEquals(b.id, vm.selectedId)
                    assertEquals(InstallStage.DISCONNECTED, vm.install.stage)
                    assertEquals(b.agentToken, vm.selected?.agentToken)
                    assertTrue(vm.log.any { it.contains("outcome is unknown") && it.contains("Node A") })
                }
                assertEquals("no token/probe command follows the stale installer", 1, live.commands.size)
                assertEquals(b.agentToken, ProfileRepository(application).load().single { it.id == b.id }.agentToken)
            } finally {
                release.countDown()
            }
        }
    }

    @Test
    fun aLateLoginGrantIsNotSavedOrDisplayedForTheNextNode() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        TestHttpServer { request ->
            if (request.route == "/v1/auth/login") {
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                Reply(200, """{"kind":"operator_session","session":"btops_late_a","operator":"alice","role":"owner","expires_unix":4102444800}""")
            } else Reply(200, """{"agent":"test"}""")
        }.use { server ->
            val vm = model { _, _ -> FakeSession(server.port) }
            try {
                onMain { vm.connect() }
                await { vm.connection.phase == ConnectionState.Phase.CONNECTED }
                onMain { vm.signInOperator("alice", "only-a-password") }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                onMain { vm.select(b.id); vm.connect() }
                release.countDown()
                await { vm.connection.phase == ConnectionState.Phase.CONNECTED }
                onMain {
                    assertEquals(b.id, vm.selectedId)
                    assertEquals(ManagementState(), vm.management)
                    assertNull(SessionStore(application, b).load())
                    assertNull(SessionStore(application, a).load())
                }
                assertEquals(1, requests(server).count { it.route == "/v1/auth/login" })
            } finally {
                release.countDown()
            }
        }
    }

    @Test
    fun selectingBLoadsAndSendsOnlyBsSavedOperatorSession() {
        SessionStore(application, a).save("btops_node_a", "alice", Role.OWNER, 4102444800)
        SessionStore(application, b).save("btops_node_b", "bob", Role.VIEWER, 4102444800)
        TestHttpServer { request ->
            if (request.route == "/v1/auth/whoami") {
                Reply(200, """{"kind":"operator_session","operator":"bob","role":"viewer","expires_unix":4102444800}""")
            } else Reply(200, """{"agent":"B"}""")
        }.use { server ->
            val vm = model { _, _ -> FakeSession(server.port) }
            onMain {
                assertEquals("alice", vm.management.sessionOperator)
                vm.select(b.id)
                assertEquals("bob", vm.management.sessionOperator)
                assertEquals(Role.VIEWER, vm.management.sessionRole)
                vm.connect()
            }
            await { requests(server).any { it.route == "/v1/auth/whoami" } && !vm.management.sessionBusy }
            assertEquals("btops_node_b", requests(server).single { it.route == "/v1/auth/whoami" }.bearer)
            assertFalse(requests(server).any { it.bearer == "btops_node_a" || it.bearer == a.agentToken })
        }
    }

    @Test
    fun anUnsealedLoginGrantIsNotDisplayedAsSignedIn() {
        val directory = File(application.filesDir, "session")
        directory.deleteRecursively()
        directory.writeText("a file blocks creation of the session directory")
        try {
            TestHttpServer { request ->
                if (request.route == "/v1/auth/login") {
                    Reply(200, """{"kind":"operator_session","session":"btops_cannot_be_saved","operator":"alice","role":"owner","expires_unix":4102444800}""")
                } else Reply(200, """{"agent":"A"}""")
            }.use { server ->
                val vm = model { _, _ -> FakeSession(server.port) }
                onMain { vm.connect() }
                await { vm.connection.phase == ConnectionState.Phase.CONNECTED }
                onMain { vm.signInOperator("alice", "test-password") }
                await { !vm.management.sessionBusy }
                onMain {
                    assertFalse(vm.management.hasSession)
                    assertNull(vm.management.sessionRole)
                    assertEquals("other", vm.management.sessionError)
                }
            }
        } finally {
            directory.delete()
        }
    }

    private fun model(open: (ServerProfile, (String) -> Unit) -> SshSession): OperatorViewModel {
        lateinit var model: OperatorViewModel
        onMain {
            model = OperatorViewModel(application, object : SshClient {
                override fun connect(profile: ServerProfile, log: (String) -> Unit): SshSession = open(profile, log)
            })
            models.add(model)
        }
        return model
    }

    private fun onMain(action: () -> Unit) = instrumentation.runOnMainSync { action() }

    private fun await(condition: () -> Boolean) {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(8)
        while (System.nanoTime() < deadline) {
            var done = false
            onMain { done = condition() }
            if (done) return
            Thread.sleep(20)
        }
        onMain { assertTrue("ViewModel did not reach the expected state", condition()) }
    }

    private fun requests(server: TestHttpServer): List<ReceivedRequest> =
        synchronized(server.requests) { server.requests.toList() }

    private class FakeSession(
        override val localForwardPort: Int,
        private val execute: (String) -> ExecResult = { ExecResult(0, "", "", false) },
    ) : SshSession {
        @Volatile var closed = false
        override val hostKeyFingerprint: String = "SHA256:test"
        override val connected: Boolean get() = !closed
        val commands: MutableList<String> = Collections.synchronizedList(mutableListOf())

        override fun exec(command: String, timeoutMs: Int, maxBytes: Int, onLine: (String) -> Unit): ExecResult {
            commands.add(command)
            return execute(command)
        }

        override fun openShell(cols: Int, rows: Int): ShellChannel = error("terminal not used in these tests")
        override fun close() { closed = true }
    }
}
