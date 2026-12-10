package io.baft.operator.ui

import io.baft.operator.core.AgentProbe
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class InstallFlowTest {

    private val absent = AgentProbe(
        uid = 0, activeState = "inactive", tokenPresent = false, version = null, loadState = "not-found",
    )
    private val stopped = AgentProbe(
        uid = 0, activeState = "inactive", tokenPresent = true, version = null, loadState = "loaded",
    )
    private val active = AgentProbe(
        uid = 0, activeState = "active", tokenPresent = true, version = "baft-tunnel 0.6.1", loadState = "loaded",
    )

    @Test
    fun aProbeOfMissingAgentLeadsToNotInstalled() {
        val state = InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)
        assertEquals(InstallStage.NOT_INSTALLED, state.stage)
        assertEquals(absent, state.probe)
    }

    @Test
    fun aProbeOfAStoppedUnitLeadsToTheRepairState() {
        val state = InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), stopped)
        assertEquals(InstallStage.STOPPED, state.stage)
    }

    @Test
    fun aProbeOfARunningAgentIsNotAnInstallCandidate() {
        val state = InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), active)
        assertEquals(InstallStage.NEEDS_TOKEN, state.stage)
        assertEquals("an already installed Agent can never reach the confirm step", state, InstallFlow.request(state))
    }

    @Test
    fun anInstallStartsOnlyAfterAnExplicitConfirmation() {
        val ready = InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)
        val shown = InstallFlow.request(ready)
        assertEquals("asking for an install shows the confirmation, it runs nothing", InstallStage.CONFIRMING, shown.stage)
        assertTrue(shown.steps.isEmpty())

        val started = InstallFlow.confirmed(shown)
        assertEquals(InstallStage.INSTALLING, started.stage)
        assertEquals(StepState.RUNNING, started.stepState(InstallStep.DOWNLOAD))
    }

    @Test
    fun confirmingFromAnyOtherStageChangesNothing() {
        val ready = InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)
        assertEquals("a confirmation that was never shown does not install", ready, InstallFlow.confirmed(ready))
        val running = InstallFlow.confirmed(InstallFlow.request(ready))
        assertEquals("a second confirmation during an install does nothing", running, InstallFlow.confirmed(running))
    }

    @Test
    fun aSecondRequestWhileInstallingIsReportedAndChangesNothingElse() {
        val running = InstallFlow.confirmed(InstallFlow.request(InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)))
        val asked = InstallFlow.request(running)
        assertEquals(InstallStage.INSTALLING, asked.stage)
        assertEquals(InstallFailure.BUSY, asked.failure)
    }

    @Test
    fun cancellingTheConfirmationReturnsToNotInstalled() {
        val ready = InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)
        val shown = InstallFlow.request(ready)
        assertEquals(InstallStage.NOT_INSTALLED, InstallFlow.cancel(shown).stage)
        assertEquals("cancel does nothing once the install runs", InstallFlow.confirmed(shown), InstallFlow.cancel(InstallFlow.confirmed(shown)))
    }

    @Test
    fun anInstallThatSucceededMarksEveryStepDone() {
        val running = InstallFlow.confirmed(InstallFlow.request(InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)))
        val done = InstallFlow.installed(running, active)
        assertEquals(InstallStage.INSTALLED, done.stage)
        InstallStep.entries.forEach { assertEquals(StepState.DONE, done.stepState(it)) }
        assertNull(done.failure)
    }

    @Test
    fun aFailedInstallMarksTheRunningStepAndKeepsTheOutput() {
        val running = InstallFlow.confirmed(InstallFlow.request(InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)))
        val failed = InstallFlow.failed(running, InstallFailure.INSTALL_FAILED, listOf("verify failed"))
        assertEquals(InstallStage.FAILED, failed.stage)
        assertEquals(InstallFailure.INSTALL_FAILED, failed.failure)
        assertEquals(StepState.FAILED, failed.stepState(InstallStep.DOWNLOAD))
        assertEquals(listOf("verify failed"), failed.output)
        assertFalse(failed.busy)
    }

    @Test
    fun tryAgainReturnsToTheProbeResultAndNeverToARunningInstall() {
        val ready = InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent)
        val failed = InstallFlow.failed(InstallFlow.confirmed(InstallFlow.request(ready)), InstallFailure.SSH_LOST)
        assertEquals(InstallStage.NOT_INSTALLED, InstallFlow.retry(failed).stage)

        val unknown = InstallFlow.retry(InstallFlow.empty.copy(stage = InstallStage.FAILED))
        assertEquals("without a probe result, try again asks for a connection first", InstallStage.DISCONNECTED, unknown.stage)
    }

    @Test
    fun theOutputKeepsOnlyTheLastLines() {
        var state = InstallFlow.empty
        repeat(20) { state = InstallFlow.output(state, listOf("line $it"), limit = 5) }
        assertEquals(5, state.output.size)
        assertEquals("line 19", state.output.last())
    }

    @Test
    fun aCheckAndAnInstallAreTheOnlyBusyStages() {
        assertTrue(InstallFlow.checking(InstallFlow.disconnected()).busy)
        assertTrue(InstallFlow.confirmed(InstallFlow.request(InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent))).busy)
        assertFalse(InstallFlow.checked(InstallFlow.checking(InstallFlow.disconnected()), absent).busy)
    }
}
