package io.baft.operator.core

data class FieldError(val field: String, val message: String)

/**
 * Validates a profile before it is saved or used. Every rule here is a security rule or a rule
 * that keeps the Agent reachable only through loopback.
 *
 * A missing host key pin is not an error: the first connection stops before authentication and
 * asks the operator to compare the fingerprint. From then on the pin is required.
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
        val key = profile.privateKeyPem.trim()
        if (key.isNotEmpty() && !PEM_HEADER.containsMatchIn(key)) {
            errors += FieldError("privateKeyPem", "the private key is not an OpenSSH or PEM key")
        }
        if (key.isEmpty() && profile.password.isNullOrEmpty()) {
            errors += FieldError("password", "a password or a private key is required")
        }
        if (profile.localForwardPort !in 0..65535) {
            errors += FieldError("localForwardPort", "local forward port must be 0-65535")
        }
        return errors
    }
}
