package audio.omamic

import audio.omamic.native.parsePairingUri
import audio.omamic.native.protocolVersion

internal data class ParsedPairingUri(
    val version: Int,
    val ip: String,
    val port: Int,
    val fingerprint: String,
    val name: String,
    val token: String?,
) {
    val endpoint: String
        get() = "$ip:$port"
}

/**
 * The Rust parser is the single source of truth for pairing URIs: this only maps its validated
 * result, so Kotlin cannot drift on tokens, duplicates or percent-decoding.
 */
internal object PairingUriParser {
    fun parse(raw: String): ParsedPairingUri? {
        val target = parsePairingUri(raw) ?: return null
        return ParsedPairingUri(
            version = protocolVersion().toInt(),
            ip = target.ip,
            port = target.port.toInt(),
            fingerprint = target.fingerprint,
            name = target.name,
            token = target.token,
        )
    }
}
