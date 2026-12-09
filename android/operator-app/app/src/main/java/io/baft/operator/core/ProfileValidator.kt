package io.baft.operator.core

data class FieldError(val field: String, val message: String)

/**
 * Validates a profile before it is saved or used. Every rule here is a security rule or a rule
 * that keeps the Agent reachable only through loopback.
 */
object ProfileValidator {
    private val USER = Regex("^[a-z_][a-z0-9_.-]{0,31}$")
    private val HOST = Regex("^[A-Za-z0-9]([A-Za-z0-9.-]{0,252})[A-Za-z0-9]$|^[A-Za-z0-9]$")
    private val PEM_HEADER = Regex("^-----BEGIN ([A-Z0-9 ]+ )?PRIVATE KEY-----")

    fun validate(profile: ServerProfile): List<FieldError> {
        val errors = mutableListOf<FieldError>()
        if (profile.id.isBlank()) errors += FieldError("id", "profile id is required")
        if (profile.name.isBlank()) errors += FieldError("name", "name is required")
        if (profile.name.length > 64) errors += FieldError("name", "name is longer than 64 characters")
        if (!HOST.matches(profile.host.trim())) {
            errors += FieldError("host", "host must be a name or an address without spaces")
        }
        if (profile.sshPort !in 1..65535) errors += FieldError("sshPort", "SSH port must be 1-65535")
        if (!USER.matches(profile.user)) {
            errors += FieldError("user", "user must be a plain Linux account name")
        }
        if (!PEM_HEADER.containsMatchIn(profile.privateKeyPem.trim())) {
            errors += FieldError("privateKeyPem", "an OpenSSH or PEM private key is required")
        }
        if (profile.agentToken.isBlank()) {
            errors += FieldError("agentToken", "the Agent API token of this server is required")
        }
        if (profile.localForwardPort !in 0..65535) {
            errors += FieldError("localForwardPort", "local forward port must be 0-65535")
        }
        return errors
    }
}
