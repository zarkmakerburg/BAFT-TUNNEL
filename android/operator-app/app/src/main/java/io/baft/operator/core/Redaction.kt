package io.baft.operator.core

/** Removes secrets from anything that is shown, logged or copied. */
object Redaction {
    private val KEY_MARKER = Regex("PRIVATE KEY")
    private val BEARER = Regex("(?i)\\bbearer\\s+\\S+")
    private val SECRET = Regex(
        "(?i)(passphrase|password|passwd|secret|token|authorization)\\s*[:=]\\s*\\S+",
    )

    fun line(input: String): String {
        if (KEY_MARKER.containsMatchIn(input)) return "[redacted: private key material]"
        val withoutBearer = BEARER.replace(input) { "Bearer ***" }
        return SECRET.replace(withoutBearer) { match -> match.groupValues[1] + "=***" }
    }

    fun lines(input: Iterable<String>): List<String> = input.map(::line)
}
