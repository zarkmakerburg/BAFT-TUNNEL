package io.baft.operator.core

import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

/**
 * One managed server.
 *
 * Sign-in uses a password, a private key, or both. The password and the private key material are
 * secrets: they live only in the Keystore-sealed profile file, and [toString] never prints them.
 * [hostKeyPin] is null until the operator verified the server key on the first connection.
 */
@Serializable
data class ServerProfile(
    val id: String,
    val name: String,
    val host: String,
    val sshPort: Int = 22,
    val user: String,
    @Serializable(with = HostKeyPinSerializer::class) val hostKeyPin: HostKeyPin? = null,
    /** Password sign-in. Null when the profile uses a private key only. */
    val password: String? = null,
    val privateKeyPem: String = "",
    val passphrase: String? = null,
    /** Bearer token of the server's local Agent API. Empty when it was not supplied. */
    val agentToken: String = "",
    /** 0 asks the OS for a free loopback port. The forwarded target is always 127.0.0.1:18080. */
    val localForwardPort: Int = 0,
) {
    val usesKey: Boolean get() = privateKeyPem.isNotBlank()

    val usesPassword: Boolean get() = !password.isNullOrBlank()

    override fun toString(): String =
        "ServerProfile(id=$id, name=$name, host=$host, sshPort=$sshPort, user=$user, " +
            "hostKeyPin=${hostKeyPin?.display ?: "<unpinned>"}, localForwardPort=$localForwardPort, " +
            "auth=${if (usesKey && usesPassword) "key+password" else if (usesKey) "key" else "password"}, " +
            "secrets=<redacted>)"
}

@Serializable
data class ProfileDocument(val version: Int = 1, val profiles: List<ServerProfile> = emptyList())

object ProfileCodec {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    fun encode(profiles: List<ServerProfile>): String =
        json.encodeToString(ProfileDocument(version = 1, profiles = profiles))

    fun decode(text: String): List<ServerProfile> =
        json.decodeFromString<ProfileDocument>(text).profiles
}
