package io.baft.operator

import android.app.Application
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewModelScope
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
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.Job
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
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
    private data class ModelFixture(val model: OperatorViewModel, val store: ViewModelStore, val scope: Job)
    private val models = mutableListOf<ModelFixture>()

    @Before
    fun seedTwoNodes() {
        SessionStore.clearAll(application)
        ProfileRepository(application).save(listOf(a, b))
    }

    @After
    fun closeTestConnections() {
        try {
            clearModelsAndAwait(models)
        } finally {
            SessionStore.clearAll(application)
            ProfileRepository(application).deleteAll()
        }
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
                assertFeaturesCleared(vm)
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
        TestHttpServer { request ->
            if (request.route == "/v1/status") {
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                Reply(200, """{"agent":"A-late"}""")
            } else featureReply(request, "A", "IR")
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
                if (request.route == "/v1/status") started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                Reply(200, """{"agent":"old-A"}""")
            } else Reply(200, """{"agent":"B"}""")
        }.use { server ->
            val oldSession = FakeSession(server.port)
            val previous = model { _, _ -> oldSession }
            val previousStore = models.single { it.model === previous }.store
            onMain { previous.connect() }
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
                val traffic = requests(server)
                assertEquals(
                    listOf(a.agentToken, b.agentToken),
                    traffic.filter { it.route == "/v1/status" }.map { it.bearer },
                )
                assertTrue(
                    "initial feature reads also finish before the port changes owners",
                    traffic.indexOfLast { it.bearer == a.agentToken } <
                        traffic.indexOfFirst { it.bearer == b.agentToken },
                )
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
    fun closingAResponseFixtureDrainsItsViewModelBeforeTheNextControllerConnects() {
        val featureReadsStarted = CountDownLatch(3)
        val releaseFeatureReplies = CountDownLatch(1)
        TestHttpServer { request ->
            if (request.route in featureRoutes) {
                featureReadsStarted.countDown()
                assertTrue(releaseFeatureReplies.await(10, TimeUnit.SECONDS))
            }
            featureReply(request, "A", "IR")
        }.use { oldServer ->
            TestHttpServer { featureReply(it, "B", "DE") }.use { nextServer ->
                val oldSession = FakeSession(oldServer.port)
                val previous = model { _, _ -> oldSession }
                try {
                    onMain { previous.connect() }
                    assertTrue(featureReadsStarted.await(5, TimeUnit.SECONDS))
                    await { previous.agent.report?.agent == "A" }
                    // Match the preceding test's exit: status is ready, but all three accepted
                    // feature responses are still held. Closing only the listener leaves their
                    // HTTP clients alive for the six-second read timeout and blocks the next owner.
                    oldServer.close()
                    clearModelsAndAwait(models.filter { it.model === previous })
                    assertTrue(oldSession.closed)

                    val nextStarted = CountDownLatch(1)
                    val next = model { _, _ ->
                        nextStarted.countDown()
                        FakeSession(nextServer.port)
                    }
                    onMain { next.select(b.id); next.connect() }
                    assertTrue("fixture teardown drained the previous owner", nextStarted.await(5, TimeUnit.SECONDS))
                    await { next.agent.report?.agent == "B" && hasFeatures(next, "B", "DE") }
                    assertTrue(requests(oldServer).all { it.bearer == a.agentToken })
                    assertTrue(requests(nextServer).all { it.bearer == b.agentToken })
                } finally {
                    releaseFeatureReplies.countDown()
                }
            }
        }
    }

    @Test
    fun selectingAnotherNodeDiscardsPendingTrustWithoutPinningEitherNode() {
        val opens = AtomicInteger()
        val vm = model { _, _ ->
            opens.incrementAndGet()
            throw HostKeyNotPinned("SHA256:node-a-only")
        }
        onMain { vm.connect() }
        await { vm.pendingTrust != null }
        onMain {
            assertEquals(a.id, vm.pendingTrust?.profileId)
            vm.select(b.id)
            assertNull(vm.pendingTrust)
            vm.trustHostKey()
            assertEquals(b.id, vm.selectedId)
            assertTrue(vm.profiles.all { it.hostKeyPin == null })
            assertEquals(ConnectionState(), vm.connection)
        }
        assertEquals("dismissed trust cannot initiate a second connection", 1, opens.get())
        assertTrue(ProfileRepository(application).load().all { it.hostKeyPin == null })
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

    @Test
    fun connectingLoadsTheNewReportsAndSelectingAnotherNodeClearsThem() {
        TestHttpServer { featureReply(it, "A", "IR") }.use { oldServer ->
            TestHttpServer { featureReply(it, "B", "DE") }.use { newServer ->
                val old = FakeSession(oldServer.port)
                val vm = model { profile, _ -> if (profile.id == a.id) old else FakeSession(newServer.port) }
                onMain { vm.connect() }
                await { vm.agent.report?.agent == "A" && hasFeatures(vm, "A", "IR") }
                onMain {
                    vm.select(b.id)
                    assertFeaturesCleared(vm)
                    vm.refreshEngines()
                    vm.refreshDiagnostics()
                    vm.refreshGeo()
                    vm.runDiagnostics()
                }
                assertTrue(old.closed)
                assertEquals("a disconnected selection cannot start feature work", 4, requests(oldServer).size)
                onMain { vm.connect() }
                await { vm.agent.report?.agent == "B" && hasFeatures(vm, "B", "DE") }
                for ((server, profile) in listOf(oldServer to a, newServer to b)) {
                    val traffic = requests(server)
                    assertEquals(setOf("/v1/status", "/v1/engines", "/v1/diagnostics", "/v1/geo"), traffic.map { it.route }.toSet())
                    assertTrue(traffic.all { it.method == "GET" && it.bearer == profile.agentToken })
                }
            }
        }
    }

    @Test
    fun delayedFeatureReadsCannotBecomeTheNextSelectedNodesEvidence() {
        assertDelayedFeatureReadsAreDiscarded(editIdentity = false)
    }

    @Test
    fun delayedFeatureReadFailuresCannotLeakAfterASameIdEndpointEdit() {
        assertDelayedFeatureReadsAreDiscarded(editIdentity = true)
    }

    private fun assertDelayedFeatureReadsAreDiscarded(editIdentity: Boolean) {
        val started = CountDownLatch(3)
        val release = CountDownLatch(1)
        val nextProfile = if (editIdentity) a.copy(host = "192.0.2.99") else b
        TestHttpServer { request ->
            if (request.route in featureRoutes) {
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                if (editIdentity) Reply(503, """{"error":"old endpoint unavailable"}""")
                else featureReply(request, "A-late", "IR")
            } else featureReply(request, "A", "IR")
        }.use { oldServer ->
            TestHttpServer { featureReply(it, "B", "DE") }.use { newServer ->
                val old = FakeSession(oldServer.port)
                val nextOpens = AtomicInteger()
                val vm = model { profile, _ ->
                    if (profile.host == a.host) old else {
                        nextOpens.incrementAndGet()
                        FakeSession(newServer.port)
                    }
                }
                try {
                    onMain { vm.connect() }
                    assertTrue("all three initial feature reads started", started.await(5, TimeUnit.SECONDS))
                    onMain {
                        if (editIdentity) assertTrue(vm.saveProfile(nextProfile).isEmpty())
                        else vm.select(nextProfile.id)
                        assertFeaturesCleared(vm)
                        vm.connect()
                    }
                    instrumentation.waitForIdleSync()
                    assertEquals("the old feature HTTP workers still own the forward", 0, nextOpens.get())
                    release.countDown()
                    await { hasFeatures(vm, "B", "DE") }
                    onMain {
                        assertTrue(old.closed)
                        assertEquals(nextProfile.id, vm.selectedId)
                        assertNull(vm.enginesError)
                        assertNull(vm.diagnosticsError)
                    }
                    assertTrue(requests(oldServer).all { it.bearer == a.agentToken })
                    assertTrue(requests(newServer).all { it.bearer == nextProfile.agentToken })
                } finally {
                    release.countDown()
                }
            }
        }
    }

    @Test
    fun deletingANodeDuringDiagnosticsKeepsTheLateWriteOutOfTheNextNode() {
        assertInterruptedDiagnosticsWriteIsDiscarded(removeProfile = true)
    }

    @Test
    fun reconnectingTheSameNodeDiscardsThePreviousGenerationsDiagnosticsWrite() {
        assertInterruptedDiagnosticsWriteIsDiscarded(removeProfile = false)
    }

    private fun assertInterruptedDiagnosticsWriteIsDiscarded(removeProfile: Boolean) {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        TestHttpServer { request ->
            if (request.route == "/v1/diagnostics" && request.method == "POST") {
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                featureReply(request, "A-late", "IR")
            } else featureReply(request, "A", "IR")
        }.use { oldServer ->
            TestHttpServer { request ->
                featureReply(request, if (request.method == "POST") "B-run" else "B", "DE")
            }.use { newServer ->
                val old = FakeSession(oldServer.port)
                val opens = AtomicInteger()
                val vm = model { _, _ ->
                    if (opens.getAndIncrement() == 0) old else FakeSession(newServer.port)
                }
                try {
                    onMain { vm.connect() }
                    await { hasFeatures(vm, "A", "IR") }
                    onMain { vm.runDiagnostics() }
                    assertTrue(started.await(5, TimeUnit.SECONDS))
                    onMain {
                        assertTrue(vm.diagnosticsBusy)
                        if (removeProfile) vm.deleteProfile(a.id) else vm.disconnect()
                        assertFeaturesCleared(vm)
                        assertTrue(vm.log.any { it.contains("diagnostics run") && it.contains("outcome is unknown") })
                        vm.connect()
                    }
                    instrumentation.waitForIdleSync()
                    assertEquals("reconnection waits for the outstanding diagnostics POST", 1, opens.get())
                    release.countDown()
                    await { hasFeatures(vm, "B", "DE") }
                    onMain {
                        assertTrue(old.closed)
                        assertFalse(vm.diagnosticsBusy)
                        assertNull(vm.diagnosticsError)
                        assertEquals(if (removeProfile) b.id else a.id, vm.selectedId)
                        vm.runDiagnostics()
                    }
                    await { vm.diagnostics?.engine == "B-run" && !vm.diagnosticsBusy }
                    val oldWrite = requests(oldServer).single { it.method == "POST" }
                    val newWrite = requests(newServer).single { it.method == "POST" }
                    assertEquals("/v1/diagnostics", oldWrite.route)
                    assertEquals("{}", oldWrite.body)
                    assertEquals(a.agentToken, oldWrite.bearer)
                    assertEquals(if (removeProfile) b.agentToken else a.agentToken, newWrite.bearer)
                } finally {
                    release.countDown()
                }
            }
        }
    }

    @Test
    fun aSameNodeCredentialEditKeepsCapturedTokensAndUsesTheNewTokenForLaterWork() {
        val started = CountDownLatch(3)
        val release = CountDownLatch(1)
        val hold = AtomicBoolean(false)
        val edited = a.copy(password = "new-ssh-password", agentToken = "new-agent-token-for-a")
        TestHttpServer { request ->
            val delayed = hold.get() && request.route in featureRoutes
            if (delayed) {
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
            }
            if (request.bearer == edited.agentToken) featureReply(request, "new-credential", "DE")
            else featureReply(request, if (delayed) "old-credential" else "initial", "IR")
        }.use { server ->
            val live = FakeSession(server.port)
            val vm = model { _, _ -> live }
            try {
                onMain { vm.connect() }
                await { hasFeatures(vm, "initial", "IR") }
                hold.set(true)
                onMain {
                    vm.refreshEngines()
                    vm.refreshDiagnostics()
                    vm.refreshGeo()
                }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                onMain {
                    assertTrue(vm.saveProfile(edited).isEmpty())
                    assertFalse("credentials do not replace the live node identity", live.closed)
                }
                assertTrue("already admitted requests retain their token", requests(server).all { it.bearer == a.agentToken })
                release.countDown()
                await { hasFeatures(vm, "old-credential", "IR") }
                hold.set(false)
                onMain {
                    vm.refreshEngines()
                    vm.refreshDiagnostics()
                    vm.refreshGeo()
                    vm.runDiagnostics()
                }
                await { hasFeatures(vm, "new-credential", "DE") && !vm.diagnosticsBusy }
                val newTraffic = requests(server).filter { it.bearer == edited.agentToken }
                assertEquals(4, newTraffic.size)
                assertEquals(featureRoutes, newTraffic.map { it.route }.toSet())
                assertEquals(1, newTraffic.count { it.method == "POST" })
            } finally {
                release.countDown()
            }
        }
    }

    @Test
    fun savingTheInstallerTokenPreservesSameNodeMetadataEditedDuringInstallation() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val token = "installer-token-for-node-a"
        val edited = a.copy(name = "Renamed A", password = "new-ssh-password", countryOverride = "DE", tags = listOf("edge", "primary"))
        TestHttpServer { featureReply(it, "A", "IR") }.use { server ->
            val live = FakeSession(server.port) { command ->
                when (command) {
                    AgentInstaller.installCommand("metadata") -> {
                        started.countDown()
                        assertTrue(release.await(10, TimeUnit.SECONDS))
                        ExecResult(0, "installation finished", "", false)
                    }
                    AgentInstaller.readTokenCommand() -> ExecResult(0, "$token\n", "", false)
                    AgentInstaller.probeCommand("metadata") -> ExecResult(0, "0\nactive\nloaded\nbaft-token=present\n", "", false)
                    else -> error("unexpected SSH command")
                }
            }
            val vm = model { _, _ -> live }
            try {
                onMain { vm.connect() }
                await { hasFeatures(vm, "A", "IR") }
                onMain { vm.setInstallInstance("metadata"); vm.requestInstall(); vm.confirmInstall() }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                onMain {
                    assertTrue(vm.saveProfile(edited).isEmpty())
                    assertFalse(live.closed)
                }
                release.countDown()
                await { vm.install.stage == InstallStage.INSTALLED }
                val expected = edited.copy(agentToken = token)
                onMain {
                    assertEquals(expected, vm.selected)
                    assertFalse(vm.log.any { it.contains(token) || it.contains(edited.password.orEmpty()) })
                }
                assertEquals(expected, ProfileRepository(application).load().single { it.id == a.id })
                assertEquals(b, ProfileRepository(application).load().single { it.id == b.id })
                assertEquals(token, requests(server).last { it.route == "/v1/status" }.bearer)
                assertEquals(
                    listOf(AgentInstaller.installCommand("metadata"), AgentInstaller.readTokenCommand(), AgentInstaller.probeCommand("metadata")),
                    live.commands.toList(),
                )
            } finally {
                release.countDown()
            }
        }
    }

    @Test
    fun currentNodeFeatureFailuresStayDistinctFromAMissingDiagnosticsReport() {
        val failure = AtomicReference<Reply?>(null)
        TestHttpServer { request ->
            if (request.route in featureRoutes) failure.get() ?: featureReply(request, "A", "IR")
            else featureReply(request, "A", "IR")
        }.use { server ->
            val vm = model { _, _ -> FakeSession(server.port) }
            onMain { vm.connect() }
            await { hasFeatures(vm, "A", "IR") }
            for ((status, reason) in listOf(
                401 to "unauthorized",
                403 to "forbidden",
                404 to "route not supported",
                409 to "setup pending: this instance has no configuration yet",
                503 to "diagnostics service unavailable",
            )) {
                failure.set(Reply(status, """{"error":"$reason"}"""))
                onMain { vm.refreshEngines(); vm.refreshDiagnostics(); vm.refreshGeo() }
                val message = "HTTP $status: ${if (status == 401) "the Agent refused the token" else reason}"
                await { vm.enginesError == message && vm.diagnosticsError == message && vm.geoError == message }
                onMain {
                    assertNull(vm.enginesCatalog)
                    assertNull(vm.diagnostics)
                    assertNull(vm.geo)
                    vm.runDiagnostics()
                }
                await { !vm.diagnosticsBusy && vm.diagnosticsError?.contains(message) == true }
                onMain {
                    assertEquals(status >= 500, vm.diagnosticsError.orEmpty().contains("unconfirmed"))
                    assertNull(vm.diagnostics)
                    assertFalse(vm.log.any { it.contains("diagnostics ran:") })
                }
            }
            failure.set(Reply(404, """{"error":"no diagnostics stored"}"""))
            onMain { vm.refreshDiagnostics() }
            await { vm.diagnosticsError == null && vm.log.any { it.contains("no diagnostics report stored") } }
            onMain {
                assertNull(vm.diagnostics)
                assertFalse(vm.diagnosticsBusy)
                vm.select(b.id)
                assertFeaturesCleared(vm)
            }
        }
    }

    @Test
    fun aLostDiagnosticsPostResponseIsUnconfirmedAndCannotKeepOldVerifiedEvidence() {
        lateinit var server: TestHttpServer
        server = TestHttpServer { request ->
            when {
                request.route == "/v1/diagnostics" && request.method == "POST" -> {
                    // The full POST was received, but neither it nor a transparent retry can get
                    // a reply. This is an uncertain host outcome, not a missing stored report.
                    server.close()
                    Reply(200, dropResponse = true)
                }
                request.route == "/v1/diagnostics" -> verifiedReport("A")
                else -> featureReply(request, "A", "IR")
            }
        }
        server.use {
            val vm = model { _, _ -> FakeSession(server.port) }
            onMain { vm.connect() }
            await { vm.agent.report?.agent == "A" && hasFeatures(vm, "A", "IR") }
            onMain {
                assertTrue(vm.diagnostics?.isVerified == true)
                assertTrue(vm.diagnosticsStored)
                vm.runDiagnostics()
            }
            await { !vm.diagnosticsBusy && vm.diagnosticsError?.contains("unconfirmed") == true }
            onMain {
                assertNull(vm.diagnostics)
                assertTrue(vm.diagnosticsError.orEmpty().contains("agent did not answer on the forward"))
                assertTrue(vm.log.any { it.contains("diagnostics outcome is unconfirmed") })
                assertFalse(vm.log.any { it.contains("diagnostics ran:") })
                vm.refreshEngines()
                vm.refreshGeo()
            }
            await { vm.enginesError != null && vm.geoError != null }
            onMain {
                assertTrue(vm.enginesError.orEmpty().contains("agent did not answer on the forward"))
                assertTrue(vm.geoError.orEmpty().contains("agent did not answer on the forward"))
                assertNull(vm.enginesCatalog)
                assertNull(vm.geo)
            }
            val post = requests(server).single { it.method == "POST" }
            assertEquals("/v1/diagnostics", post.route)
            assertEquals("{}", post.body)
            assertEquals(a.agentToken, post.bearer)
        }
    }

    @Test
    fun anOlderEngineReadCannotReplaceANewerCatalogOnTheSameConnection() {
        val first = AtomicBoolean(true)
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        TestHttpServer { request ->
            if (request.route == "/v1/engines" && first.getAndSet(false)) {
                started.countDown()
                assertTrue(release.await(10, TimeUnit.SECONDS))
                Reply(503, """{"error":"old failure"}""")
            } else featureReply(request, "A", "IR")
        }.use { server ->
            val vm = model { _, _ -> FakeSession(server.port) }
            try {
                onMain { vm.connect() }
                assertTrue(started.await(5, TimeUnit.SECONDS))
                onMain { vm.refreshEngines() }
                await { vm.enginesCatalog?.agentVersion == "A" }
                release.countDown()
                await { vm.log.any { it.contains("engine catalog read ignored:") } }
                onMain {
                    assertEquals("A", vm.enginesCatalog?.agentVersion)
                    assertNull(vm.enginesError)
                }
            } finally {
                release.countDown()
            }
        }
    }

    @Test
    fun anOlderVerifiedGetCannotReplaceANewerUnverifiedRunForTheSameConnection() {
        assertOlderDiagnosticsReadCannotReplaceRunOutcome(runFails = false)
    }

    @Test
    fun anOlderVerifiedGetCannotClearANewerRunFailureForTheSameConnection() {
        assertOlderDiagnosticsReadCannotReplaceRunOutcome(runFails = true)
    }

    private fun assertOlderDiagnosticsReadCannotReplaceRunOutcome(runFails: Boolean) {
        val readStarted = CountDownLatch(1)
        val releaseRead = CountDownLatch(1)
        val runStarted = CountDownLatch(1)
        val releaseRun = CountDownLatch(1)
        TestHttpServer { request ->
            when {
                request.route == "/v1/diagnostics" && request.method == "GET" -> {
                    readStarted.countDown()
                    assertTrue(releaseRead.await(10, TimeUnit.SECONDS))
                    verifiedReport("old")
                }
                request.route == "/v1/diagnostics" && request.method == "POST" -> {
                    runStarted.countDown()
                    assertTrue(releaseRun.await(10, TimeUnit.SECONDS))
                    if (runFails) Reply(503, """{"error":"diagnostics service unavailable"}""")
                    else Reply(200, """{"diagnostics_version":1,"engine":"new","at_unix":20,"verified_unix":10,"tiers":[{"id":"data_path","result":"unknown"}],"verified":false}""")
                }
                else -> featureReply(request, "A", "IR")
            }
        }.use { server ->
            val live = FakeSession(server.port)
            val vm = model { _, _ -> live }
            try {
                onMain { vm.connect() }
                assertTrue(readStarted.await(5, TimeUnit.SECONDS))
                onMain { vm.runDiagnostics() }
                assertTrue(runStarted.await(5, TimeUnit.SECONDS))
                onMain {
                    assertTrue(vm.diagnosticsBusy)
                    vm.refreshDiagnostics()
                    vm.refreshDiagnostics()
                }
                releaseRun.countDown()
                await {
                    !vm.diagnosticsBusy && (if (runFails) vm.diagnosticsError?.contains("unconfirmed") == true
                    else vm.diagnostics?.atUnix == 20L)
                }
                releaseRead.countDown()
                // Wait for the actual old HTTP result to reach the production ViewModel. An
                // immediate assertion after releasing the socket would miss a late overwrite.
                await { vm.log.any { it.contains("diagnostics read ignored:") } }
                onMain {
                    assertFalse(live.closed)
                    assertEquals(a.id, vm.selectedId)
                    assertEquals(ConnectionState.Phase.CONNECTED, vm.connection.phase)
                    assertFalse(vm.diagnosticsBusy)
                    if (runFails) {
                        assertNull(vm.diagnostics)
                        assertTrue(vm.diagnosticsError.orEmpty().contains("unconfirmed"))
                        assertTrue(vm.diagnosticsError.orEmpty().contains("HTTP 503"))
                    } else {
                        assertEquals(20L, vm.diagnostics?.atUnix)
                        assertEquals("new", vm.diagnostics?.engine)
                        assertFalse(vm.diagnostics?.isVerified == true)
                        assertFalse(vm.diagnosticsStored)
                        assertNull(vm.diagnosticsError)
                    }
                }
                val traffic = requests(server).filter { it.route == "/v1/diagnostics" }
                assertEquals("reads requested during the run are not sent", 1, traffic.count { it.method == "GET" })
                assertEquals(1, traffic.count { it.method == "POST" })
            } finally {
                releaseRead.countDown()
                releaseRun.countDown()
            }
        }
    }

    private val featureRoutes = setOf("/v1/engines", "/v1/diagnostics", "/v1/geo")

    private fun verifiedReport(node: String) = Reply(200, """{"diagnostics_version":1,"engine":"$node",
        "at_unix":10,"verified_unix":10,"highest_passed_tier":"data_path",
        "tiers":[{"id":"data_path","result":"pass"}],"verified":true}""")

    private fun featureReply(request: ReceivedRequest, node: String, country: String): Reply = when (request.route) {
        "/v1/status" -> Reply(200, """{"agent":"$node"}""")
        "/v1/engines" -> Reply(200, """{"contract_version":1,"agent_version":"$node","engines":[{"id":"tcp-tls","status":"stable"}]}""")
        "/v1/diagnostics" -> Reply(200, """{"diagnostics_version":1,"engine":"$node","at_unix":10,"tiers":[{"id":"agent","result":"unknown"}],"verified":false}""")
        "/v1/geo" -> Reply(200, """{"local":{"country":"$country","source":"fixture"},"attribution":"$node"}""")
        "/v1/health" -> Reply(200, """{"ok":true}""")
        "/v1/host/tunnels" -> Reply(200, """{"tunnels":[],"total":0}""")
        else -> Reply(404, """{"error":"not found"}""")
    }

    private fun hasFeatures(vm: OperatorViewModel, node: String, country: String): Boolean =
        vm.enginesCatalog?.agentVersion == node && vm.diagnostics?.engine == node &&
            vm.geo?.local?.code == country && vm.geo?.attribution == node

    private fun assertFeaturesCleared(vm: OperatorViewModel) {
        assertNull(vm.enginesCatalog)
        assertNull(vm.enginesError)
        assertNull(vm.diagnostics)
        assertNull(vm.diagnosticsError)
        assertFalse(vm.diagnosticsBusy)
        assertNull(vm.geo)
        assertNull(vm.geoError)
    }

    private fun model(open: (ServerProfile, (String) -> Unit) -> SshSession): OperatorViewModel {
        lateinit var model: OperatorViewModel
        onMain {
            val store = ViewModelStore()
            model = ViewModelProvider(store, object : ViewModelProvider.Factory {
                @Suppress("UNCHECKED_CAST")
                override fun <T : ViewModel> create(modelClass: Class<T>): T {
                    require(modelClass == OperatorViewModel::class.java)
                    return OperatorViewModel(application, object : SshClient {
                        override fun connect(profile: ServerProfile, log: (String) -> Unit): SshSession = open(profile, log)
                    }) as T
                }
            })[OperatorViewModel::class.java]
            models.add(ModelFixture(model, store, requireNotNull(model.viewModelScope.coroutineContext[Job])))
        }
        return model
    }

    private fun clearModelsAndAwait(fixtures: List<ModelFixture>) {
        onMain { fixtures.forEach { it.store.clear() } }
        // Cancellation is not completion: HTTP IO may still be returning to Main. Wait from the
        // instrumentation thread so those finalizers can run, before another test is admitted.
        val drained = runBlocking {
            withTimeoutOrNull(5_000) { fixtures.map { it.scope }.joinAll(); true } ?: false
        }
        assertTrue("cleared ViewModel scopes must finish before test teardown returns", drained)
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
