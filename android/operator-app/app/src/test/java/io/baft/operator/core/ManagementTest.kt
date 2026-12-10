package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ManagementTest {

    // A session is accepted only with 200, the Agent's prefix and a role the contract publishes.
    @Test
    fun `a sign in is accepted only when it is the published session`() {
        val grant = requireNotNull(ManagementJson.parseSession(
            """{"kind":"operator_session","session":"btops_abc","operator":"alice","role":"owner","expires_unix":2000}""",
        ))
        assertEquals(Role.OWNER, grant.roleOrNull)
        assertTrue(AuthRules.accepted(grant, 200))
        assertFalse("a created status is not a sign in", AuthRules.accepted(grant, 201))
        assertFalse(AuthRules.accepted(grant.copy(session = "tok_like_the_agent_token"), 200))
        assertFalse("an unknown role is not accepted", AuthRules.accepted(grant.copy(role = "root"), 200))
        assertFalse(AuthRules.accepted(null, 200))
    }

    @Test
    fun `a login body carries the operator and the password and nothing else`() {
        val body = ManagementRequests.login("alice", "s3cret")
        assertTrue(body.contains("\"operator\":\"alice\""))
        assertTrue(body.contains("\"password\":\"s3cret\""))
        assertFalse("the Agent decides the role of a new session", body.contains("role"))
        val account = ManagementRequests.newAccount("bob", Role.VIEWER, "pw")
        assertTrue(account.contains("\"role\":\"viewer\""))
        assertTrue(ManagementRequests.disabled("bob", true).contains("\"disabled\":true"))
        assertTrue(ManagementRequests.role("bob", Role.ADMINISTRATOR).contains("\"administrator\""))
    }

    @Test
    fun `a 401 reason is read and a 403 has none`() {
        assertEquals("session_expired", ManagementJson.parseReason("""{"error":"unauthorized","reason":"session_expired"}"""))
        assertEquals("session_revoked", ManagementJson.parseReason("""{"error":"unauthorized","reason":"session_revoked"}"""))
        assertEquals("account_disabled", ManagementJson.parseReason("""{"error":"unauthorized","reason":"account_disabled"}"""))
        assertNull(ManagementJson.parseReason("""{"error":"forbidden"}"""))
    }

    @Test
    fun `a refusal becomes one known failure and never a guess`() {
        assertEquals(AuthRules.Failure.BAD_CREDENTIALS, AuthRules.failure(401))
        assertEquals(AuthRules.Failure.EXPIRED, AuthRules.failure(401, "session_expired"))
        assertEquals(AuthRules.Failure.REVOKED, AuthRules.failure(401, "session_revoked"))
        assertEquals(AuthRules.Failure.FORBIDDEN, AuthRules.failure(403))
        assertEquals(AuthRules.Failure.LOCKED, AuthRules.failure(429))
        assertEquals(AuthRules.Failure.NO_STORE, AuthRules.failure(503))
        assertEquals(AuthRules.Failure.OTHER, AuthRules.failure(null))
        assertEquals(AuthRules.Failure.OTHER, AuthRules.failure(500))
    }

    @Test
    fun `expiry never turns a missing expiry into a valid session`() {
        assertEquals(AuthRules.Expiry.UNKNOWN, AuthRules.expiry(null, 100))
        assertEquals(AuthRules.Expiry.EXPIRED, AuthRules.expiry(100, 100))
        assertEquals(AuthRules.Expiry.RENEW_SOON, AuthRules.expiry(100 + 60, 100))
        assertEquals(AuthRules.Expiry.LIVE, AuthRules.expiry(100 + 7 * 3600, 100))
        assertTrue(AuthRules.needsRenewal(100 + 60, 100))
        assertFalse(AuthRules.needsRenewal(null, 100))
        assertFalse("an expired session is signed out, not renewed", AuthRules.needsRenewal(100, 100))
    }

    @Test
    fun `roles rank as viewer operator administrator owner`() {
        assertTrue(Role.OWNER.can(Role.VIEWER))
        assertTrue(Role.ADMINISTRATOR.can(Role.OPERATOR))
        assertFalse(Role.OPERATOR.can(Role.ADMINISTRATOR))
        assertFalse(Role.VIEWER.can(Role.OPERATOR))
        assertEquals(Role.OPERATOR, Role.parse("operator"))
        assertNull(Role.parse("superuser"))
        assertNull(Role.parse(null))
    }

    @Test
    fun `the ledger query sends only what the Agent accepts`() {
        assertEquals("limit=25", OperationsFilter().query())
        assertEquals(
            "limit=50&offset=25&kind=tunnel.edit&state=failed&target=hub-1&since=1700000000&until=1700003600",
            OperationsFilter(
                kind = "tunnel.edit",
                state = "failed",
                target = "hub-1",
                sinceUnix = 1_700_000_000,
                untilUnix = 1_700_003_600,
                limit = 50,
                offset = 25,
            ).query(),
        )
        assertEquals("limit=25", OperationsFilter(kind = "made.up", state = "weird", limit = 0).query())
        assertEquals("a target is encoded", "limit=25&target=a+b", OperationsFilter(target = "a b").query())
        assertEquals("limit=25", OperationsFilter(sinceUnix = -5).query())
    }

    @Test
    fun `an error body is not an empty ledger`() {
        assertNull(ManagementJson.parseOperations("""{"error":"unexpected"}"""))
        assertNull(ManagementJson.parseOperations("not json"))
        assertNull(ManagementJson.parseOperators("""{"count":0}"""))
        assertNull(ManagementJson.parseFleet("""{"error":"no store"}"""))
        val page = requireNotNull(ManagementJson.parseOperations(
            """{"operations":[{"id":"op-1","kind":"tunnel.edit","state":"failed","detail":"peer refused","result":{"error":"unreachable"}}],"total":1,"returned":1,"limit":25,"offset":0}""",
        ))
        assertEquals(1, page.operations.size)
        assertEquals("peer refused", page.operations[0].summary)
        assertTrue(page.operations[0].isFinal)
        assertNull(page.nextOffset)
    }

    @Test
    fun `an operation state maps to one visible kind`() {
        assertEquals(StateKind.OK, StateKind.of("succeeded"))
        assertEquals(StateKind.BAD, StateKind.of("failed"))
        assertEquals(StateKind.WARN, StateKind.of("interrupted"))
        assertEquals(StateKind.WARN, StateKind.of("cancelled"))
        assertEquals(StateKind.INFO, StateKind.of("running"))
        assertEquals(StateKind.UNKNOWN, StateKind.of("reticulating"))
        assertTrue(OperationRecord.isSuccess("succeeded"))
        assertFalse("interrupted is not success", OperationRecord.isSuccess("interrupted"))
        assertFalse(OperationRecord(state = "running").isFinal)
    }

    @Test
    fun `a summary falls back to the recorded result and never invents one`() {
        val record = OperationRecord(
            state = "succeeded",
            result = kotlinx.serialization.json.buildJsonObject { put("result", kotlinx.serialization.json.JsonPrimitive("applied")) },
        )
        assertEquals("applied", record.summary)
        assertNull(OperationRecord(state = "succeeded").summary)
        assertNull(OperationRecord(state = "succeeded", detail = "   ").summary)
    }

    @Test
    fun `a stale node does not report live measured fields`() {
        val fleet = requireNotNull(ManagementJson.parseFleet(
            """{"latest_tag":"v1.9.0","hub":{"configured":true,"listener":false,"restart_required":false},"nodes":[{"node_id":"n1","freshness":"live","version":"1.9.0","age_s":3,"instances":[{"name":"hub-a","integrity":"ok"}]},{"node_id":"n2","freshness":"stale","version":"1.8.0"}]}""",
            """{"offers":[{"id":"e1","state":"pending"},{"nope":true}]}""",
        ))
        assertTrue(fleet.nodes[0].live)
        assertFalse(fleet.nodes[1].live)
        assertEquals("hub-a", fleet.nodes[0].instances.single().name)
        assertEquals("an offer without an id is not an offer", 1, fleet.offers.size)
        assertEquals("v1.9.0", fleet.latestTag)
    }

    @Test
    fun `an account row keeps the Agent fields and no secret`() {
        val list = requireNotNull(ManagementJson.parseOperators(
            """{"operators":[{"operator":"alice","role":"owner","disabled":false,"active_sessions":2,"locked":false,"created_unix":100}],"count":1}""",
        ))
        val account = list.operators.single()
        assertEquals(Role.OWNER, account.roleOrNull)
        assertEquals(2, account.activeSessions)
        assertFalse(account.disabled)
    }

    @Test
    fun `a change answer keeps the Agent phrase and its revoked count`() {
        val answer = requireNotNull(ManagementJson.parseAnswer(
            """{"error":"the last owner cannot be demoted","revoked_sessions":3}""",
        ))
        assertEquals("the last owner cannot be demoted", answer.error)
        assertEquals(3, answer.revokedSessions)
    }

    @Test
    fun `a fleet node keeps unknown fields unknown`() {
        val fleet = requireNotNull(ManagementJson.parseFleet(
            """{"nodes":[{"node_id":"n1","freshness":"live"}],"latest_tag":"v1.9.0"}""",
        ))
        val node = fleet.nodes.single()
        assertEquals("n1", node.nodeId)
        assertNull(node.displayName)
        assertNull(node.country)
        assertNull(node.ip)
        assertTrue(node.installedEngines.isEmpty())
        assertNull(node.tunnelCount)
    }

    @Test
    fun `a fleet node parses forward compatible fields when present`() {
        val fleet = requireNotNull(ManagementJson.parseFleet(
            """{"nodes":[{"node_id":"n1","display_name":"edge","country":"IR","ip":"10.0.0.1","installed_engines":["tcp-tls"],"tunnel_count":2}],"latest_tag":"v1.9.0"}""",
        ))
        val node = fleet.nodes.single()
        assertEquals("edge", node.displayName)
        assertEquals("IR", node.country)
        assertEquals("10.0.0.1", node.ip)
        assertEquals(listOf("tcp-tls"), node.installedEngines)
        assertEquals(2, node.tunnelCount)
    }

    @Test
    fun `a node without an id is not a registered node`() {
        val fleet = requireNotNull(ManagementJson.parseFleet(
            """{"nodes":[{"node_id":""},{"node_id":"n1"}],"latest_tag":"v1.9.0"}""",
        ))
        assertEquals(1, fleet.nodes.size)
        assertEquals("n1", fleet.nodes.single().nodeId)
    }

    @Test
    fun `an identity is a session only when the Agent says so`() {
        val session = requireNotNull(ManagementJson.parseIdentity(
            """{"kind":"operator_session","operator":"alice","role":"operator","permissions":["operations.read"],"expires_unix":500}""",
        ))
        assertTrue(session.isSession)
        assertFalse(session.isToken)
        assertFalse(session.mayApprove)
        assertTrue(session.roleOrNull == Role.OPERATOR)
        assertNull(ManagementJson.parseIdentity("""{"error":"no store"}"""))
    }
}
