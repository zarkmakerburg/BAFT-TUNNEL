package io.baft.operator.ui

import io.baft.operator.core.ServerProfile
import org.junit.Assert.assertTrue
import org.junit.Assert.assertFalse
import org.junit.Test

class OperatorSearchTest {
    @Test fun onlyPublicIdentityIsSearchable() {
        val node = ServerProfile("node-id", "آزمایش", "Edge.test", user = "operator",
            password = "secret", privateKeyPem = "pem", passphrase = "private", agentToken = "token")
        for (q in listOf("آز", " edge.TEST ", "Oper", " ")) assertTrue(node.matchesQuery(q))
        for (q in listOf("node-id", "secret", "pem", "private", "token")) assertFalse(node.matchesQuery(q))
    }
}
