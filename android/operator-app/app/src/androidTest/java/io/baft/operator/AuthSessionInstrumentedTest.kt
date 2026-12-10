package io.baft.operator

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.baft.operator.agent.ManagementApiClient
import io.baft.operator.core.AuthRules
import io.baft.operator.core.HostKeyPin
import io.baft.operator.core.ServerProfile
import io.baft.operator.core.Role
import io.baft.operator.data.SessionStore
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Authentication on the emulator, over a real loopback socket: the app's own client sends the bytes,
 * the test server answers with the Agent's published documents and status codes, and the operator
 * session is sealed by the real Android Keystore.
 *
 * What this proves: the client's request shape, the status/`reason` reading, the rules in
 * [AuthRules], and that a session survives a restart without the password or the secret ever being
 * written in clear. What this does not prove: an SSH forward to a host. That hop is covered on a
 * real device and in the LAB, and no result here is claimed for it.
 */
@RunWith(AndroidJUnit4::class)
class AuthSessionInstrumentedTest {

    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext
    private val client = ManagementApiClient()
    private val profile = ServerProfile(
        id = "session-node-a", name = "Test node", host = "192.0.2.10", user = "root",
        hostKeyPin = HostKeyPin.Fingerprint("SHA256:testNodeA"),
    )
    private val store by lazy { SessionStore(context, profile) }

    private fun onlySessionFile(): File = File(context.filesDir, "session")
        .listFiles().orEmpty().single { it.extension == "session" }

    private val password = "Emulator-Pass-1"
    private val token = "btops_emulator_session_secret"

    @Before
    fun clearAnythingLeftByAnEarlierTest() {
        SessionStore.clearAll(context)
    }

    @After
    fun removeTheTestSession() {
        SessionStore.clearAll(context)
    }

    @Test
    fun aSuccessfulLoginIsAcceptedAndSealedWithTheKeystoreKey() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/auth/login" -> Reply(
                    200,
                    """{"kind":"operator_session","session":"$token","operator":"emulator",""" +
                        """"role":"owner","expires_unix":4102444800}""",
                )
                else -> Reply(404, """{"error":"not_found"}""")
            }
        }.use { server ->
            val answer = client.login(server.port, "emulator", password)
            assertEquals(200, answer.status)
            assertTrue("a 200 with a btops_ session and a known role is a sign in", answer.ok)
            assertTrue(AuthRules.accepted(answer.value, 200))
            assertEquals(Role.OWNER, answer.value?.roleOrNull)

            val login = server.requests.single()
            assertEquals("POST", login.method)
            assertEquals("/v1/auth/login", login.route)
            assertEquals("application/json", login.header("content-type"))
            assertNull("no sign in body carries a bearer token", login.bearer)
            assertTrue("the password is sent once", login.body.contains("\"password\":\"$password\""))
            assertFalse("the client never invents a role", login.body.contains("\"role\""))

            val grant = requireNotNull(answer.value)
            store.save(grant.session!!, "emulator", grant.roleOrNull, grant.expiresUnix)
            val saved = requireNotNull(store.load())
            assertEquals(token, saved.session)
            assertEquals("emulator", saved.operator)
            assertEquals(Role.OWNER, saved.role)

            val sealed = onlySessionFile().readBytes()
            val asText = String(sealed, Charsets.ISO_8859_1)
            assertFalse("the password is never stored", asText.contains(password))
            assertFalse("the session secret is never stored in clear", asText.contains(token))
        }
    }

    @Test
    fun aWrongPasswordIsRefusedAsBadCredentials() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/auth/login" -> Reply(
                    401,
                    """{"error":"unauthorized","reason":"bad_credentials"}""",
                )
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val answer = client.login(server.port, "emulator", password)
            assertEquals(401, answer.status)
            assertFalse(answer.ok)
            // The client reads the Agent's error document, so a grant object exists; what must be
            // absent is the session itself, and the Agent's own phrase must survive.
            assertNull("no session is offered for a refusal", answer.value?.session)
            assertEquals("unauthorized", answer.value?.error)
            assertEquals("bad_credentials", answer.reason)
            assertEquals(AuthRules.Failure.BAD_CREDENTIALS, AuthRules.failure(answer.status, answer.reason))
            assertNull("a refused sign in stores nothing", store.load())
        }
    }

    @Test
    fun aDisabledAccountIsRefusedAsDisabled() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/auth/login" -> Reply(
                    401,
                    """{"error":"unauthorized","reason":"account_disabled"}""",
                )
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val answer = client.login(server.port, "emulator", password)
            assertEquals(401, answer.status)
            assertEquals(AuthRules.Failure.DISABLED, AuthRules.failure(answer.status, answer.reason))
        }
    }

    @Test
    fun anExpiredSessionIsRefusedAsExpired() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/auth/whoami" -> Reply(
                    401,
                    """{"error":"unauthorized","reason":"session_expired"}""",
                )
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val answer = client.whoAmI(server.port, token)
            assertEquals(401, answer.status)
            assertNull(answer.value)
            assertEquals(AuthRules.Failure.EXPIRED, AuthRules.failure(answer.status, answer.reason))
            assertEquals("the token travels as a bearer credential", token, server.requests.single().bearer)
        }
    }

    @Test
    fun aRevokedSessionIsRefusedAsRevoked() = runBlocking {
        TestHttpServer { request ->
            when (request.route) {
                "/v1/auth/whoami" -> Reply(
                    401,
                    """{"error":"unauthorized","reason":"session_revoked"}""",
                )
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val answer = client.whoAmI(server.port, token)
            assertEquals(401, answer.status)
            assertEquals(AuthRules.Failure.REVOKED, AuthRules.failure(answer.status, answer.reason))
        }
    }

    @Test
    fun aLogoutEndsTheSessionAndTheSecretIsDropped() = runBlocking {
        var revoked = false
        TestHttpServer { request ->
            when (request.route) {
                "/v1/auth/login" -> Reply(
                    200,
                    """{"kind":"operator_session","session":"$token","operator":"emulator",""" +
                        """"role":"operator","expires_unix":4102444800}""",
                )
                "/v1/auth/logout" -> {
                    revoked = true
                    Reply(200, """{"ok":true}""")
                }
                "/v1/auth/whoami" -> if (revoked) {
                    Reply(401, """{"error":"unauthorized","reason":"session_revoked"}""")
                } else {
                    Reply(
                        200,
                        """{"kind":"operator_session","operator":"emulator","role":"operator"}""",
                    )
                }
                else -> Reply(404, "{}")
            }
        }.use { server ->
            val login = client.login(server.port, "emulator", password)
            store.save(token, "emulator", login.value?.roleOrNull, login.value?.expiresUnix)
            assertEquals(200, client.whoAmI(server.port, token).status)

            val logout = client.logout(server.port, token)
            assertEquals(200, logout.status)
            store.clear()

            assertNull(store.load())
            val after = client.whoAmI(server.port, token)
            assertEquals(401, after.status)
            assertEquals(AuthRules.Failure.REVOKED, AuthRules.failure(after.status, after.reason))
        }
    }

    @Test
    fun aRenewalRotatesTheSecretAndTheOldOneStopsWorking() = runBlocking {
        val renewed = "btops_emulator_renewed_secret"
        TestHttpServer { request ->
            when (request.route) {
                "/v1/auth/renew" -> if (request.bearer == token) {
                    Reply(
                        200,
                        """{"kind":"operator_session","session":"$renewed","operator":"emulator",""" +
                            """"role":"administrator","expires_unix":4102444800}""",
                    )
                } else {
                    Reply(401, """{"error":"unauthorized","reason":"session_revoked"}""")
                }
                "/v1/auth/whoami" -> if (request.bearer == renewed) {
                    Reply(
                        200,
                        """{"kind":"operator_session","operator":"emulator","role":"administrator"}""",
                    )
                } else {
                    Reply(401, """{"error":"unauthorized","reason":"session_expired"}""")
                }
                else -> Reply(404, "{}")
            }
        }.use { server ->
            store.save(token, "emulator", Role.VIEWER, 4102444800)
            val answer = client.renew(server.port, token)
            assertEquals(200, answer.status)
            val grant = requireNotNull(answer.value)
            assertNotEquals("a renewal must not return the same secret", token, grant.session)
            assertEquals(Role.ADMINISTRATOR, grant.roleOrNull)

            store.save(grant.session!!, "emulator", grant.roleOrNull, grant.expiresUnix)
            assertEquals(renewed, store.load()?.session)
            assertEquals(200, client.whoAmI(server.port, renewed).status)
            assertEquals("the rotated secret is dead", 401, client.whoAmI(server.port, token).status)
        }
    }

    @Test
    fun aSessionSurvivesARestartAndACorruptFileIsDropped() {
        store.save(token, "emulator", Role.OPERATOR, 4102444800)
        val restored = requireNotNull(store.load())
        assertEquals(token, restored.session)
        assertEquals(Role.OPERATOR, restored.role)

        val file = onlySessionFile()
        file.writeBytes(ByteArray(64) { 7 })
        assertNull("a secret that cannot be opened is not half-used", store.load())
        assertFalse(file.isFile)
    }

    @Test
    fun twoNodesKeepSeparateSessionsAcrossRestartAndLogout() {
        val other = profile.copy(id = "session-node-b", host = "198.51.100.20")
        val otherStore = SessionStore(context, other)
        store.save(token, "alice", Role.OWNER, 4102444800)
        assertNull("A's session must not appear at B", otherStore.load())

        otherStore.save("btops_node_b_secret", "bob", Role.VIEWER, 4102444800)
        assertEquals(token, SessionStore(context, profile).load()?.session)
        assertEquals("btops_node_b_secret", SessionStore(context, other).load()?.session)

        store.clear()
        assertNull(store.load())
        assertEquals("logging out A must not log out B", "btops_node_b_secret", otherStore.load()?.session)
    }

    @Test
    fun changingTheEndpointOrPinnedIdentityRequiresANewSession() {
        store.save(token, "alice", Role.OWNER, 4102444800)
        val replacements = listOf(
            profile.copy(id = "another-profile"),
            profile.copy(host = "198.51.100.20"),
            profile.copy(sshPort = 2222),
            profile.copy(user = "another-user"),
            profile.copy(hostKeyPin = HostKeyPin.Fingerprint("SHA256:replacement")),
            profile.copy(hostKeyPin = null),
        )
        replacements.forEach { changed ->
            assertNull("a changed node identity must not inherit the token", SessionStore(context, changed).load())
        }
        assertEquals("refusing B must preserve A's session", token, store.load()?.session)
    }

    @Test
    fun renamingOrRotatingCredentialsKeepsTheSameNodesSession() {
        store.save(token, "alice", Role.OWNER, 4102444800)
        val renamed = profile.copy(
            name = "نام جدید سرور", password = "new SSH password", agentToken = "new Agent token",
            localForwardPort = 19080,
        )
        assertEquals(token, SessionStore(context, renamed).load()?.session)
    }

    @Test
    fun copyingASealedSessionToAnotherNodesFileIsRefused() {
        store.save(token, "alice", Role.OWNER, 4102444800)
        val sourceFile = onlySessionFile()
        val otherStore = SessionStore(context, profile.copy(id = "session-node-b"))
        otherStore.save("btops_node_b_secret", "bob", Role.VIEWER, 4102444800)
        val targetFile = File(context.filesDir, "session").listFiles().orEmpty()
            .single { it.extension == "session" && it != sourceFile }
        sourceFile.copyTo(targetFile, overwrite = true)

        assertNull("the sealed scope must match even when the filename is replaced", otherStore.load())
        assertFalse("the mismatched file is dropped", targetFile.exists())
        assertEquals("A is unchanged", token, store.load()?.session)
    }

    @Test
    fun legacyUnboundSessionsAreNotAssignedToTheFirstSelectedNode() {
        // Simulate an existing v1 session encrypted with the real prior key. Its format contains no
        // endpoint, so neither a matching name nor the first selected node can establish ownership.
        val dir = File(context.filesDir, "session").apply { mkdirs() }
        val legacy = File(dir, "operator.session")
        val cipher = io.baft.operator.data.KeystoreCipher("baft-operator-session-v1")
        val oldDocument = listOf("v1", token, "alice", "owner", "4102444800").joinToString("\n")
        legacy.writeBytes(cipher.seal(oldDocument.toByteArray(Charsets.UTF_8)))
        val migrated = SessionStore(context, profile)
        assertNull(migrated.load())
        assertFalse("the unbound legacy credential is removed", legacy.exists())
    }
}
