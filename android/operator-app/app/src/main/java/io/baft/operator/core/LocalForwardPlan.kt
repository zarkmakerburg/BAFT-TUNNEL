package io.baft.operator.core

/**
 * The only forwarding the app may set up: a loopback listener that reaches the local Agent on
 * 127.0.0.1:18080 through the SSH session. There is no branch that binds a public interface or
 * forwards to another host, so a mistake cannot publish the Agent.
 */
object LocalForwardPlan {
    const val BIND_HOST = "127.0.0.1"
    const val TARGET_HOST = "127.0.0.1"
    const val AGENT_PORT = 18080

    data class Plan(
        val bindHost: String,
        val bindPort: Int,
        val targetHost: String,
        val targetPort: Int,
    )

    sealed interface Result {
        data class Ok(val plan: Plan) : Result
        data class Refused(val reason: String) : Result
    }

    fun plan(localPort: Int, targetPort: Int = AGENT_PORT): Result {
        if (localPort !in 0..65535) return Result.Refused("local port $localPort is outside 0-65535")
        if (targetPort != AGENT_PORT) {
            return Result.Refused("forwarding to port $targetPort is refused; the Agent is on $AGENT_PORT")
        }
        return Result.Ok(Plan(BIND_HOST, localPort, TARGET_HOST, targetPort))
    }
}
