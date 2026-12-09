package io.baft.operator.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LocalForwardPlanTest {

    @Test
    fun `the default plan binds loopback and reaches the agent port`() {
        val result = LocalForwardPlan.plan(0)
        assertTrue(result is LocalForwardPlan.Result.Ok)
        val plan = (result as LocalForwardPlan.Result.Ok).plan
        assertEquals("127.0.0.1", plan.bindHost)
        assertEquals("127.0.0.1", plan.targetHost)
        assertEquals(18080, plan.targetPort)
        assertEquals(0, plan.bindPort)
    }

    @Test
    fun `a fixed local port is kept`() {
        val plan = (LocalForwardPlan.plan(18081) as LocalForwardPlan.Result.Ok).plan
        assertEquals(18081, plan.bindPort)
    }

    @Test
    fun `another target port is refused`() {
        val result = LocalForwardPlan.plan(0, 22)
        assertTrue(result is LocalForwardPlan.Result.Refused)
    }

    @Test
    fun `a local port outside the range is refused`() {
        assertTrue(LocalForwardPlan.plan(-1) is LocalForwardPlan.Result.Refused)
        assertTrue(LocalForwardPlan.plan(65536) is LocalForwardPlan.Result.Refused)
    }
}
