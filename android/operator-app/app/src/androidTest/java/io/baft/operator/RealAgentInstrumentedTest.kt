package io.baft.operator

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.agent.ManagementApiClient
import io.baft.operator.core.AuthRules
import io.baft.operator.core.Role
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.FixMethodOrder
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/**
 * The app's client against a real `baft-tunnel agent` process, reached on 127.0.0.1 inside the
 * emulator through `adb reverse`. The Agent is built from the same commit as the app; nothing here
 * is a scripted answer.
 *
 * The runner supplies `baftAgentPort` and `baftAgentToken`. Without them the class is skipped by
 * assumption and proves nothing; the `android-emulator` workflow always supplies both, and the run
 * fails instead of skipping when the agent did not start.
 *
 * The SSH forward that a real device opens is not part of this path: the emulator reaches the
 * Agent's loopback port directly.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class RealAgentInstrumentedTest {

    private val client = ManagementApiClient()
    private val operator = "baft-android-ci"
    private val viewer = "baft-android-ci-viewer"
    private val password = "Emulator-Lab-Pass-7"

    private fun port(): Int = InstrumentationRegistry.getArguments()
        .getString("baftAgentPort")?.toIntOrNull() ?: 0

    private fun agentToken(): String =
        InstrumentationRegistry.getArguments().getString("baftAgentToken").orEmpty()

    private var session: String? = null

    private fun requireAgent() {
        val chosen = port()
        assumeTrue("no baftAgentPort argument; the agent path did not run", chosen > 0)
        assumeTrue("no baftAgentToken argument; the agent path did not run", agentToken().isNotBlank())
    }

    @Test
    fun step01_theAgentRefusesAnEmptyCredential() = runBlocking {
        requireAgent()
        val health = client.whoAmI(port(), "")
        // whoami with an empty credential must be refused, and the port must still answer.
        assertEquals(401, health.status)
    }

    @Test
    fun step02_theRootTokenIsAnOwnerIdentity() = runBlocking {
        requireAgent()
        val who = client.whoAmI(port(), agentToken())
        assertEquals(200, who.status)
        val identity = requireNotNull(who.value)
        assertEquals("agent_token", identity.kind)
        assertEquals(Role.OWNER, identity.roleOrNull)
        assertTrue(identity.isToken)
    }

    @Test
    fun step03_anOwnerCreatesAccountsForEachRole() = runBlocking {
        requireAgent()
        val created = client.createAccount(port(), agentToken(), operator, Role.OPERATOR, password)
        assertTrue(
            "the account was created or already existed: ${created.status} ${created.message}",
            created.status == 201 || created.status == 200,
        )
        val viewerCreated = client.createAccount(port(), agentToken(), viewer, Role.VIEWER, password)
        assertTrue(
            "the viewer was created or already existed: ${viewerCreated.status} ${viewerCreated.message}",
            viewerCreated.status == 201 || viewerCreated.status == 200,
        )
        val list = client.operators(port(), agentToken())
        assertEquals(200, list.status)
        val names = list.value?.operators.orEmpty().map { it.operator }
        assertTrue("the new operator is listed", names.contains(operator))
        assertTrue("the new viewer is listed", names.contains(viewer))
    }

    @Test
    fun step04_aRealLoginIssuesARealSession() = runBlocking {
        requireAgent()
        val answer = client.login(port(), operator, password)
        assertEquals("login answers 200: ${answer.message}", 200, answer.status)
        assertTrue(AuthRules.accepted(answer.value, 200))
        val grant = requireNotNull(answer.value)
        assertEquals(Role.OPERATOR, grant.roleOrNull)
        assertEquals(operator, grant.operator)
        session = grant.session

        val who = client.whoAmI(port(), requireNotNull(session))
        assertEquals(200, who.status)
        assertEquals(operator, who.value?.operator)
        assertEquals(Role.OPERATOR, who.value?.roleOrNull)
        assertEquals("operator_session", who.value?.kind)
    }

    @Test
    fun step05_aWrongPasswordIsRefusedByTheRealAgent() = runBlocking {
        requireAgent()
        val refused = client.login(port(), operator, "definitely-not-the-password")
        assertEquals(401, refused.status)
        assertNull(refused.value)
        assertEquals(AuthRules.Failure.BAD_CREDENTIALS, AuthRules.failure(refused.status, refused.reason))
    }

    @Test
    fun step06_anOperatorReadsTheLedgerAndIsRefusedTheAccounts() = runBlocking {
        requireAgent()
        val token = requireNotNull(session) { "step04 must run first" }

        val ledger = client.operations(port(), token, io.baft.operator.core.OperationsFilter(limit = 5))
        assertEquals("an operator may read the ledger: ${ledger.message}", 200, ledger.status)
        assertTrue((ledger.value?.operations?.size ?: 0) >= 0)

        val accounts = client.operators(port(), token)
        assertEquals("accounts are the owner's alone", 403, accounts.status)
        assertEquals(AuthRules.Failure.FORBIDDEN, AuthRules.failure(accounts.status, accounts.reason))
        assertNotEquals(
            "a 403 is not a dead session",
            AuthRules.Failure.EXPIRED,
            AuthRules.failure(accounts.status, accounts.reason),
        )

        val fleet = client.fleet(port(), token)
        assertTrue(
            "fleet answers 200 or says it has no store: ${fleet.status}",
            fleet.status == 200 || fleet.status == 503,
        )
    }

    @Test
    fun step07_aViewerIsRefusedWhatAnOperatorMayDo() = runBlocking {
        requireAgent()
        val viewerLogin = client.login(port(), viewer, password)
        assertEquals(200, viewerLogin.status)
        val viewerToken = requireNotNull(viewerLogin.value?.session)

        val accounts = client.operators(port(), viewerToken)
        assertEquals(403, accounts.status)
        val ledger = client.operations(port(), viewerToken, io.baft.operator.core.OperationsFilter(limit = 5))
        assertEquals(200, ledger.status)

        val logout = client.logout(port(), viewerToken)
        assertEquals(200, logout.status)
        assertEquals("a logged out session is dead", 401, client.whoAmI(port(), viewerToken).status)
    }

    @Test
    fun step08_aRealRenewalRotatesTheSession() = runBlocking {
        requireAgent()
        val token = requireNotNull(session) { "step04 must run first" }
        val renewed = client.renew(port(), token)
        assertEquals("renewal answers 200: ${renewed.message}", 200, renewed.status)
        val next = requireNotNull(renewed.value?.session)
        assertNotEquals("the secret is rotated", token, next)
        assertEquals(200, client.whoAmI(port(), next).status)
        assertEquals("the old secret stops working", 401, client.whoAmI(port(), token).status)
        session = next
    }

    @Test
    fun step09_aLogoutEndsTheSession() = runBlocking {
        requireAgent()
        val token = requireNotNull(session) { "step08 must run first" }
        assertEquals(200, client.logout(port(), token).status)
        assertEquals(401, client.whoAmI(port(), token).status)
    }

    @Test
    fun step10_aRevokedAccountCannotSignInAgain() = runBlocking {
        requireAgent()
        val revoke = client.revoke(port(), agentToken(), operator)
        assertTrue("revocation answered: ${revoke.status}", revoke.status == 200 || revoke.status == 404)
        val again = client.login(port(), operator, password)
        assertEquals("a revoked account is refused", 401, again.status)
        assertNull(again.value)
    }
}
