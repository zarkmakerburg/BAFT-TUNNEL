package io.baft.operator.ui

import io.baft.operator.core.AgentPresence
import io.baft.operator.core.AgentProbe

/** The install screen's states. Every one of them is shown to the operator as its own screen. */
enum class InstallStage {
    /** No live SSH session on the selected server. */
    DISCONNECTED,

    /** A read-only probe is running on the server. */
    CHECKING,

    /** The probe says nothing is installed. */
    NOT_INSTALLED,

    /** The probe says the Agent is installed but its service is not active. */
    STOPPED,

    /** The operator asked to install and is looking at the confirmation. */
    CONFIRMING,

    /** The installer is running over the session. */
    INSTALLING,

    /** The Agent runs and its API answered with the stored token. */
    INSTALLED,

    /** The Agent runs, but the app has no token that it accepts yet. */
    NEEDS_TOKEN,

    /** The last action failed; the reason says which one. */
    FAILED,
}

enum class StepState { PENDING, RUNNING, DONE, FAILED }

/** The four parts of an automatic install, in the order the app runs them. */
enum class InstallStep { DOWNLOAD, INSTALL, TOKEN, VERIFY }

/** Why the install screen is not in a good state, as a key the UI turns into a sentence. */
enum class InstallFailure {
    NO_SESSION,
    NOT_ROOT,
    BUSY,
    SSH_LOST,
    INSTALL_FAILED,
    SERVICE_INACTIVE,
    HEALTH_UNREACHABLE,
    TOKEN_REFUSED,
    API_UNREACHABLE,
}

/**
 * What the Install screen shows. It lives in the view model, so moving to another tab and back —
 * or coming back after a rotation — keeps the state, the steps and the output of a running install.
 */
data class InstallState(
    val stage: InstallStage = InstallStage.DISCONNECTED,
    val instance: String = "t1",
    val probe: AgentProbe? = null,
    val steps: Map<InstallStep, StepState> = emptyMap(),
    val failure: InstallFailure? = null,
    val output: List<String> = emptyList(),
) {
    val busy: Boolean get() = stage == InstallStage.CHECKING || stage == InstallStage.INSTALLING

    fun stepState(step: InstallStep): StepState = steps[step] ?: StepState.PENDING
}

/**
 * The transitions of [InstallState]. Pure functions, so the rules are testable without a device:
 * an install starts only after an explicit confirmation, only when nothing is installed and only
 * one at a time.
 */
object InstallFlow {

    val empty = InstallState()

    fun disconnected(instance: String = "t1"): InstallState =
        InstallState(stage = InstallStage.DISCONNECTED, instance = instance)

    fun checking(previous: InstallState): InstallState =
        if (previous.busy) previous
        else previous.copy(
            stage = InstallStage.CHECKING,
            failure = null,
            steps = emptyMap(),
            output = emptyList(),
        )

    /** The answer of the probe decides between "not installed", "stopped" and "already running". */
    fun checked(previous: InstallState, probe: AgentProbe): InstallState {
        if (previous.stage != InstallStage.CHECKING && previous.stage != InstallStage.DISCONNECTED) {
            return previous
        }
        return when (probe.presence) {
            AgentPresence.NOT_INSTALLED -> previous.copy(
                stage = InstallStage.NOT_INSTALLED, probe = probe, failure = null,
            )
            AgentPresence.INSTALLED_STOPPED -> previous.copy(
                stage = InstallStage.STOPPED, probe = probe, failure = null,
            )
            AgentPresence.RUNNING -> previous.copy(
                stage = InstallStage.NEEDS_TOKEN, probe = probe, failure = null,
            )
        }
    }

    /** Shows the confirmation. Refused while an install runs and when one is already running. */
    fun request(previous: InstallState): InstallState {
        if (previous.busy) return previous.copy(failure = InstallFailure.BUSY)
        if (previous.probe?.presence == AgentPresence.RUNNING) {
            return previous.copy(stage = InstallStage.NEEDS_TOKEN)
        }
        return previous.copy(stage = InstallStage.CONFIRMING, failure = null)
    }

    fun cancel(previous: InstallState): InstallState =
        if (previous.stage != InstallStage.CONFIRMING) previous
        else previous.copy(stage = InstallStage.NOT_INSTALLED)

    /** Starts the install. It is the only transition that runs anything, and it needs CONFIRMING. */
    fun confirmed(previous: InstallState): InstallState {
        if (previous.stage != InstallStage.CONFIRMING) return previous
        return previous.copy(
            stage = InstallStage.INSTALLING,
            failure = null,
            output = emptyList(),
            steps = mapOf(
                InstallStep.DOWNLOAD to StepState.RUNNING,
                InstallStep.INSTALL to StepState.PENDING,
                InstallStep.TOKEN to StepState.PENDING,
                InstallStep.VERIFY to StepState.PENDING,
            ),
        )
    }

    fun step(previous: InstallState, step: InstallStep, state: StepState): InstallState =
        previous.copy(steps = previous.steps + (step to state))

    fun output(previous: InstallState, lines: List<String>, limit: Int = 12): InstallState =
        previous.copy(output = (previous.output + lines).takeLast(limit))

    fun installed(previous: InstallState, probe: AgentProbe?): InstallState = previous.copy(
        stage = InstallStage.INSTALLED,
        probe = probe ?: previous.probe,
        failure = null,
        steps = InstallStep.entries.associateWith { StepState.DONE },
    )

    fun needsToken(previous: InstallState): InstallState =
        previous.copy(stage = InstallStage.NEEDS_TOKEN, failure = null)

    fun failed(previous: InstallState, failure: InstallFailure, lines: List<String> = emptyList()): InstallState {
        val steps = when (failure) {
            InstallFailure.INSTALL_FAILED, InstallFailure.SSH_LOST ->
                previous.steps.mapValues { (_, state) ->
                    if (state == StepState.RUNNING) StepState.FAILED else state
                }
            InstallFailure.SERVICE_INACTIVE, InstallFailure.HEALTH_UNREACHABLE,
            InstallFailure.API_UNREACHABLE, InstallFailure.TOKEN_REFUSED ->
                previous.steps.mapValues { (step, state) ->
                    when {
                        step == InstallStep.VERIFY -> StepState.FAILED
                        state == StepState.RUNNING -> StepState.FAILED
                        else -> state
                    }
                }
            else -> previous.steps
        }
        return previous.copy(
            stage = InstallStage.FAILED,
            failure = failure,
            steps = steps,
            output = (previous.output + lines).takeLast(12),
        )
    }

    /** "Try again" returns to the state the probe found, never straight to a running install. */
    fun retry(previous: InstallState): InstallState = when (val probe = previous.probe) {
        null -> previous.copy(stage = InstallStage.DISCONNECTED, failure = null)
        else -> when (probe.presence) {
            AgentPresence.NOT_INSTALLED -> previous.copy(stage = InstallStage.NOT_INSTALLED, failure = null)
            AgentPresence.INSTALLED_STOPPED -> previous.copy(stage = InstallStage.STOPPED, failure = null)
            AgentPresence.RUNNING -> previous.copy(stage = InstallStage.NEEDS_TOKEN, failure = null)
        }
    }
}
