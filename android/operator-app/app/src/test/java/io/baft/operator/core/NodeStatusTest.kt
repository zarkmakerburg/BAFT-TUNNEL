package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Test

class NodeStatusTest {

    @Test
    fun `install in flight wins over everything`() {
        assertEquals(
            NodeState.INSTALLING,
            NodeStatus.derive(
                connected = true, connecting = false, failed = false, tokenRefused = false,
                reachable = true, setupMode = false, unreachable = false, installBusy = true,
                statusSeen = true, setupPending = false,
            ),
        )
    }

    @Test
    fun `token refused is auth failed even when ssh connected`() {
        assertEquals(
            NodeState.AUTH_FAILED,
            NodeStatus.derive(
                connected = true, connecting = false, failed = false, tokenRefused = true,
                reachable = false, setupMode = false, unreachable = false, installBusy = false,
                statusSeen = true, setupPending = false,
            ),
        )
    }

    @Test
    fun `ssh connected alone is not online`() {
        assertEquals(
            NodeState.SSH_CONNECTED,
            NodeStatus.derive(
                connected = true, connecting = false, failed = false, tokenRefused = false,
                reachable = false, setupMode = false, unreachable = false, installBusy = false,
                statusSeen = false, setupPending = false,
            ),
        )
    }

    @Test
    fun `reachable agent is online`() {
        assertEquals(
            NodeState.ONLINE,
            NodeStatus.derive(
                connected = true, connecting = false, failed = false, tokenRefused = false,
                reachable = true, setupMode = false, unreachable = false, installBusy = false,
                statusSeen = true, setupPending = false,
            ),
        )
    }

    @Test
    fun `setup mode is setup pending not online`() {
        assertEquals(
            NodeState.SETUP_PENDING,
            NodeStatus.derive(
                connected = true, connecting = false, failed = false, tokenRefused = false,
                reachable = false, setupMode = true, unreachable = false, installBusy = false,
                statusSeen = false, setupPending = false,
            ),
        )
    }

    @Test
    fun `unreachable is not online`() {
        assertEquals(
            NodeState.UNREACHABLE,
            NodeStatus.derive(
                connected = false, connecting = false, failed = true, tokenRefused = false,
                reachable = false, setupMode = false, unreachable = true, installBusy = false,
                statusSeen = false, setupPending = false,
            ),
        )
    }

    @Test
    fun `unknown when nothing observed`() {
        assertEquals(
            NodeState.UNKNOWN,
            NodeStatus.derive(
                connected = false, connecting = false, failed = false, tokenRefused = false,
                reachable = false, setupMode = false, unreachable = false, installBusy = false,
                statusSeen = false, setupPending = false,
            ),
        )
    }
}
