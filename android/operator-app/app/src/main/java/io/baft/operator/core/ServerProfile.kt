package io.baft.operator.core

import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

/**
 * One managed server. The private key, the passphrase and the agent token are secrets: they live
 * only in the Keystore-sealed profile file, and [toString] never prints them.
 */
@Serializable
data class ServerProfile(
    val id: String,
    val name: String,
    val host: String,
    val sshPort: Int = 22,
    val user: String,
    @Serializable(with = HostKeyPinSerializer::class) val hostKeyPin: HostKeyPin,
    val privateKeyPem: String,
    val passphrase: String? = null,
    /** Bearer token of the server's local Agent API. */
    val agentToken: String,
    /** 0 asks the OS for a free loopback port. The forwarded target is always 127.0.0.1:18080. */
    val localForwardPort: Int = 0,
) {
    override fun toString(): String =
        "ServerProfile(id=$id, name=$name, host=$host, sshPort=$sshPort, user=$user, " +
            "hostKeyPin=${hostKeyPin.display}, localForwardPort=$localForwardPort, " +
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
