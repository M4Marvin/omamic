package audio.omamic

import android.content.Context
import android.os.Bundle
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import audio.omamic.native.isCaptureSource
import kotlinx.coroutines.flow.first

private val Context.preferences by preferencesDataStore("preferences")

internal fun Settings.toBundle(): Bundle =
    Bundle().apply {
        putBoolean("mic", mic)
        putBoolean("playback", playback)
        putBoolean("muted", muted)
        putFloat("playback_gain", playbackGain)
        putInt("input", input)
        putInt("source", source)
        putInt("output", output)
        putBoolean("raw_supported", rawSupported)
        takeover?.let { putLong("takeover", it.toLong()) }
    }

internal fun settingsFrom(bundle: Bundle): Settings =
    Settings(
        mic = bundle.getBoolean("mic"),
        playback = bundle.getBoolean("playback"),
        muted = bundle.getBoolean("muted"),
        playbackGain = bundle.getFloat("playback_gain", 1f),
        input = bundle.getInt("input"),
        source = bundle.getInt("source"),
        output = bundle.getInt("output"),
        rawSupported = bundle.getBoolean("raw_supported"),
        takeover =
            if (bundle.containsKey("takeover")) bundle.getLong("takeover").toULong() else null,
    )

internal class Preferences(private val context: Context) {
    private val source = intPreferencesKey("source")
    private val playbackGain = floatPreferencesKey("playback_gain")
    private val trusted = booleanPreferencesKey("trusted")

    suspend fun read(): Settings {
        val p = context.preferences.data.first()
        return Settings(
            playbackGain = p[playbackGain]?.takeIf(Float::isFinite)?.coerceIn(0f, 2f) ?: 1f,
            source = p[source]?.takeIf(::isCaptureSource) ?: 0,
        )
    }

    suspend fun writeSettings(source: Int?, newGain: Float?) {
        context.preferences.edit { p ->
            source?.let { p[this.source] = it }
            newGain?.let { p[playbackGain] = it }
        }
    }

    /** Pairing without the confirmation code; on for a trusted home network. */
    suspend fun trustedMode(): Boolean = context.preferences.data.first()[trusted] ?: false

    suspend fun writeTrusted(value: Boolean) {
        context.preferences.edit { p -> p[trusted] = value }
    }
}
