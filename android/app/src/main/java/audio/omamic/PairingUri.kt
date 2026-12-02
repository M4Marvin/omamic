package audio.omamic

import java.net.URLDecoder
import java.nio.charset.StandardCharsets

internal data class ParsedPairingUri(
    val version: Int,
    val ip: String,
    val port: Int,
    val fingerprint: String,
    val name: String,
) {
    val endpoint: String get() = "$ip:$port"
}

internal object PairingUriParser {
    fun parse(raw: String): ParsedPairingUri? {
        val trimmed = raw.trim()
        val sepIndex = trimmed.indexOf('#').let { if (it >= 0) it else trimmed.indexOf('?') }
        if (sepIndex < 0) return null

        val base = trimmed.substring(0, sepIndex).lowercase().trimEnd('/')
        if (base != "https://omamic.m4marvin.com/pair" && base != "omamic://pair") {
            return null
        }

        val params = trimmed.substring(sepIndex + 1)
        var version: Int? = null
        var ip: String? = null
        var port: Int? = null
        var fp: String? = null
        var name: String? = null

        for (pair in params.split('&')) {
            if (pair.isEmpty()) continue
            val eq = pair.indexOf('=')
            if (eq <= 0) return null
            val key = pair.substring(0, eq)
            val value = pair.substring(eq + 1)
            when (key) {
                "v" -> version = value.toIntOrNull() ?: return null
                "ip" -> ip = value
                "port" -> port = value.toIntOrNull() ?: return null
                "fp" -> fp = value.lowercase()
                "name" -> {
                    name = try {
                        URLDecoder.decode(value, StandardCharsets.UTF_8.name())
                    } catch (_: IllegalArgumentException) {
                        return null
                    }
                }
            }
        }

        val v = version ?: return null
        val host = ip ?: return null
        val p = port ?: return null
        val fingerprint = fp ?: return null
        val computerName = name ?: return null

        if (v != 1) return null
        if (!isValidIpv4(host)) return null
        if (p !in 1024..65535) return null
        if (fingerprint.length != 64 || !fingerprint.all { it in '0'..'9' || it in 'a'..'f' }) {
            return null
        }
        if (computerName.isEmpty() || computerName.length > 64 || computerName.any { it.isISOControl() }) {
            return null
        }

        return ParsedPairingUri(
            version = v,
            ip = host,
            port = p,
            fingerprint = fingerprint,
            name = computerName,
        )
    }

    private fun isValidIpv4(ip: String): Boolean {
        val parts = ip.split('.')
        if (parts.size != 4) return false
        val octets = IntArray(4)
        for (i in 0 until 4) {
            val part = parts[i]
            if (part.isEmpty() || part.length > 3 || !part.all { it in '0'..'9' }) return false
            val num = part.toIntOrNull() ?: return false
            if (num !in 0..255) return false
            octets[i] = num
        }
        // Reject unspecified (0.x.x.x), multicast (224-239), and broadcast (255.255.255.255).
        if (octets[0] == 0 || octets[0] >= 224) return false
        return true
    }
}
