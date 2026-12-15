package audio.omamic

import org.junit.Assert.assertEquals
import org.junit.Test

class AudioSourceTest {
    @Test
    fun speaker_duplex_engages_echo_cancellation_without_call_routing() {
        assertEquals(6, effectiveSource(0, mic = true, playback = true, headphones = false))
    }

    @Test
    fun headphones_and_mic_only_keep_auto_for_unprocessed_capture() {
        assertEquals(0, effectiveSource(0, mic = true, playback = true, headphones = true))
        assertEquals(0, effectiveSource(0, mic = true, playback = false, headphones = false))
        assertEquals(0, effectiveSource(0, mic = false, playback = true, headphones = false))
    }

    @Test
    fun an_explicit_source_is_never_overridden() {
        assertEquals(9, effectiveSource(9, mic = true, playback = true, headphones = false))
        assertEquals(7, effectiveSource(7, mic = true, playback = true, headphones = false))
    }
}
