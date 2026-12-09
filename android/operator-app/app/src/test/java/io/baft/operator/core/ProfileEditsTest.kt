package io.baft.operator.core

import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ProfileEditsTest {

    private fun profile(id: String, name: String = "server-$id") = ServerProfile(
        id = id,
        name = name,
        host = "198.51.100.10",
        sshPort = 22,
        user = "root",
        hostKeyPin = HostKeyPin.Fingerprint("SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        privateKeyPem = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----",
        agentToken = "token",
        localForwardPort = 0,
    )

    @Test
    fun `upsert appends a new profile`() {
        val profiles = listOf(profile("a"))
        val next = ProfileEdits.upsert(profiles, profile("b"))
        assertEquals(listOf("a", "b"), next.map { it.id })
    }

    @Test
    fun `upsert replaces a profile with the same id in place`() {
        val profiles = listOf(profile("a"), profile("b"), profile("c"))
        val next = ProfileEdits.upsert(profiles, profile("b", name = "renamed"))
        assertEquals(listOf("a", "b", "c"), next.map { it.id })
        assertEquals("renamed", next[1].name)
    }

    @Test
    fun `remove keeps the other profiles in order`() {
        val profiles = listOf(profile("a"), profile("b"), profile("c"))
        assertEquals(listOf("a", "c"), ProfileEdits.remove(profiles, "b").map { it.id })
    }

    @Test
    fun `commit returns the new list when the write succeeds`() {
        val next = listOf(profile("a"))
        val committed = ProfileEdits.commit(next) { }
        assertEquals(next, committed)
    }

    @Test
    fun `commit returns null when the write fails so the caller keeps the old list`() {
        val next = listOf(profile("a"))
        val committed = ProfileEdits.commit(next) { throw IOException("no space") }
        assertNull(committed)

        var shown = listOf(profile("old"))
        val result = ProfileEdits.commit(next) { throw IOException("no space") }
        if (result != null) shown = result
        assertEquals(listOf("old"), shown.map { it.id })
    }
}
