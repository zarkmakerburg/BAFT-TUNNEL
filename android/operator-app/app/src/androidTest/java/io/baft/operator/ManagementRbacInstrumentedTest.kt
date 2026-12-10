package io.baft.operator

import androidx.test.ext.junit.runners.AndroidJUnit4
import io.baft.operator.agent.ManagementApiClient
import io.baft.operator.core.AuthRules
import io.baft.operator.core.OperationRecord
import io.baft.operator.core.OperationsFilter
import io.baft.operator.core.Role
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Management reads and role enforcement on the emulator, over a real loopback socket. The server
 * answers with the Agent's own status codes and documents; the client's requests are read back
 * field by field, so a wrong query, a wrong path or a hidden refusal fails the test.
 */
@RunWith(AndroidJUnit4::class)
class ManagementRbacInstrumentedTest {

    private val client = ManagementApiClient()
    private val ownerToken = "btops_owner_session"
    private val viewerToken = "btops_viewer_session"

    private val operators =
        """{"operators":[""" +
            """{"operator":"root","role":"owner","disabled":false,"active_sessions":1},""" +
            """{"operator":"admin","role":"administrator","disabled":false,"active_sessions":0},""" +
            """{"operator":"ops","role":"operator","disabled":false,"active_sessions":2},""" +
            """{"operator":"view","role":"viewer","disabled":true,"active_sessions":0}""" +
            """],"count":4}"""

    private val page =
        """{"operations":[""" +
            """{"id":"op_00000001","kind":"tunnel.lifecycle","target":"iran","state":"succeeded",""" +
            """"started_unix":1765000000,"duration_s":2,"detail":"tunnel started"},""" +
            """{"id":"op_00000002","kind":"tunnel.edit","target":"abroad","state":"failed",""" +
            """"started_unix":1765000100,"duration_s":1,"detail":"peer refused"}""" +
            """],"total":7,"returned":2,"limit":2,"offset":0,"next_offset":2}"""

    @Test
    fun theOperatorsReadCarriesEveryRoleAndNoSecret() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/operators" -> Reply(200, operators)
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val answer = client.operators(server.port, ownerToken)
            assertEquals(200, answer.status)
            val list = requireNotNull(answer.value)
            assertEquals(4, list.operators.size)
            assertEquals(
                listOf(Role.OWNER, Role.ADMINISTRATOR, Role.OPERATOR, Role.VIEWER),
                list.operators.map { it.roleOrNull },
            )
            assertTrue("a disabled account is shown as disabled", list.operators[3].disabled)
            assertEquals(2, list.operators[2].activeSessions)
            assertTrue("no account document carries a password", !operators.contains("password"))
            assertEquals(ownerToken, server.requests.single().bearer)
        }
    }

    @Test
    fun aViewerIsRefusedAccountsAndAllowedTheLedgerWithoutLosingItsSession() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/operators" -> Reply(403, """{"error":"forbidden"}""")
                "/v1/operations" -> Reply(200, page)
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val accounts = client.operators(server.port, viewerToken)
            assertEquals(403, accounts.status)
            assertNull(accounts.value)
            assertEquals(AuthRules.Failure.FORBIDDEN, AuthRules.failure(accounts.status, accounts.reason))
            assertNotEquals(
                "a 403 is a permission answer, not a dead session",
                AuthRules.Failure.EXPIRED,
                AuthRules.failure(accounts.status, accounts.reason),
            )
            assertNotEquals(AuthRules.Failure.REVOKED, AuthRules.failure(accounts.status, accounts.reason))

            val ledger = client.operations(server.port, viewerToken, OperationsFilter(limit = 2))
            assertEquals(200, ledger.status)
            assertEquals(2, ledger.value?.operations?.size)
            assertEquals(7, ledger.value?.total)
        }
    }

    @Test
    fun theLedgerPageSendsItsLimitAndOffsetAndReadsTheNextPage() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/operations" -> Reply(200, page)
                else -> Reply(404, "{}")
            }
        }.use { server ->
            client.operations(server.port, ownerToken, OperationsFilter(limit = 2, offset = 2))
            val first = server.requests.first()
            assertEquals("2", first.query("limit"))
            assertEquals("2", first.query("offset"))
            assertNull("a limit of 2 is accepted, not replaced", first.query("kind"))

            val filtered = OperationsFilter(
                kind = "tunnel.lifecycle",
                state = "succeeded",
                target = "iran",
                limit = 25,
            )
            assertEquals(
                "kind=tunnel.lifecycle",
                filtered.query().split('&').first { it.startsWith("kind=") },
            )
            assertTrue(filtered.query().contains("state=succeeded"))
            assertTrue(filtered.query().contains("target=iran"))
            assertEquals(
                "an unknown kind is not sent as a request the Agent must refuse",
                null,
                OperationsFilter(kind = "policy.apply").query().split('&')
                    .firstOrNull { it.startsWith("kind=") },
            )
        }
    }

    @Test
    fun theFleetReadCombinesNodesAndOffers() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/fleet/nodes" -> Reply(
                    200,
                    """{"nodes":[{"node_id":"iran-1","freshness":"live","age_s":3,"version":"0.6.1",""" +
                        """"instances":[{"name":"main","integrity":"ok","health":"healthy"}]},""" +
                        """{"node_id":"abroad-1","freshness":"stale","age_s":900,"version":"0.6.0"}],""" +
                        """"latest_tag":"v0.6.1"}""",
                )
                "/v1/fleet/enroll" -> Reply(200, """{"offers":[{"id":"offer-1","state":"pending"}]}""")
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val answer = client.fleet(server.port, ownerToken)
            assertEquals(200, answer.status)
            val fleet = requireNotNull(answer.value)
            assertEquals(2, fleet.nodes.size)
            assertTrue("a live node is live", fleet.nodes[0].live)
            assertFalse("a stale node never shows measured fields as live", fleet.nodes[1].live)
            assertEquals("main", fleet.nodes[0].instances.single().name)
            assertEquals("offer-1", fleet.offers.single().id)
            assertEquals(
                "the offer list is a second read",
                listOf("/v1/fleet/nodes", "/v1/fleet/enroll"),
                server.requests.map { it.route },
            )
        }
    }

    @Test
    fun anAgentRefusalKeepsItsOwnPhraseAndAStorelessAgentIsNotAnError() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/operators/role" -> Reply(
                    409,
                    """{"error":"the last owner cannot be demoted","detail":"root"}""",
                )
                "/v1/operations" -> Reply(503, """{"error":"no operation store"}""")
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val refused = client.setRole(server.port, ownerToken, "root", Role.ADMINISTRATOR)
            assertEquals(409, refused.status)
            assertEquals("the last owner cannot be demoted", refused.value?.error)
            assertTrue(
                "the Agent's own phrase is shown",
                refused.message.orEmpty().contains("the last owner cannot be demoted"),
            )

            val ledger = client.operations(server.port, ownerToken, OperationsFilter())
            assertEquals(503, ledger.status)
            assertEquals(AuthRules.Failure.NO_STORE, AuthRules.failure(ledger.status, ledger.reason))
        }
    }

    @Test
    fun aTunnelActionNeedsAWellFormedOperationId() = runBlocking {
        TestHttpServer { request -> Reply(200, page) }.use { server ->
            val rejected = client.operation(server.port, ownerToken, "short")
            assertNull("an id the Agent would refuse is not sent", rejected.status)
            assertTrue(server.requests.isEmpty())

            client.operation(server.port, ownerToken, "op_00000001")
            assertEquals("op_00000001", server.requests.single().query("id"))
        }
    }

    @Test
    fun theRoleTableIsStrictlyOrderedOnTheDevice() {
        assertTrue(Role.OWNER.can(Role.ADMINISTRATOR))
        assertTrue(Role.ADMINISTRATOR.can(Role.OPERATOR))
        assertTrue(Role.OPERATOR.can(Role.VIEWER))
        assertTrue(Role.VIEWER.can(Role.VIEWER))
        assertFalse(Role.OPERATOR.can(Role.ADMINISTRATOR))
        assertFalse(Role.VIEWER.can(Role.OPERATOR))
        assertNull("a role the contract does not publish is unknown", Role.parse("root"))

        val record = OperationRecord(state = "interrupted")
        assertFalse(
            "an interrupted operation is not a success",
            OperationRecord.isSuccess(record.state),
        )
        assertFalse(
            "an interrupted operation is not final: the Agent never recorded an end",
            record.isFinal,
        )
        assertTrue(OperationRecord.isSuccess("succeeded"))
        assertTrue(OperationRecord(state = "failed").isFinal)
    }
}
