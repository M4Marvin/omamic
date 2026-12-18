package audio.omamic

import android.content.Context
import android.content.res.Configuration
import androidx.test.core.app.ApplicationProvider
import audio.omamic.native.Code
import audio.omamic.native.Failure
import audio.omamic.native.PairOutcome
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class FailureTextTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()

    private fun inLanguage(tag: String): Context =
        context.createConfigurationContext(
            Configuration(context.resources.configuration).apply {
                setLocale(Locale.forLanguageTag(tag))
            }
        )

    private fun allFailureCases(): List<Failure> =
        listOf(
            Failure.Cancelled(),
            Failure.ConnectTimeout(),
            Failure.ControlTimeout(),
            Failure.IdentityChanged(),
            Failure.ProtocolMismatch(),
            Failure.Revoked(),
            Failure.Moved(),
            Failure.InUse(owner = null, generation = 1uL),
            Failure.InUse(owner = "beast", generation = 4uL),
            Failure.ComputerRefused(Code.BUSY),
            Failure.ComputerRefused(Code.UNAUTHORIZED),
            Failure.ComputerRefused(Code.UNSUPPORTED),
            Failure.ComputerRefused(Code.INVALID),
            Failure.ComputerRefused(Code.REVISION_CONFLICT),
            Failure.ComputerRefused(Code.ROUTE_CONFLICT),
            Failure.UnexpectedReply(),
            Failure.NoDesktopSelected(),
            Failure.AudioUnavailable(),
            Failure.AudioFault("mic"),
            Failure.AudioFault("playback"),
            Failure.PairingRejected(),
            Failure.PairingTimedOut(),
            Failure.PairingFailed(PairOutcome.BUSY),
            Failure.PairingFailed(PairOutcome.FULL),
            Failure.PairingFailed(PairOutcome.CANCELLED),
            Failure.DesktopUnavailable(),
            Failure.DesktopStorageFailed(),
            Failure.LocalStorageFailed(),
            Failure.EpochExhausted(),
            Failure.EngineClosed(),
            Failure.EngineBusy(),
            Failure.Internal("epoch exhausted"),
            Failure.Internal(" "),
        )

    @Test
    fun everyFailurePayloadResolvesInBothLocales() {
        val english = inLanguage("en")
        val spanish = inLanguage("es")
        for (failure in allFailureCases()) {
            for (locale in listOf(english, spanish)) {
                for ((host, platform, direction) in contexts()) {
                    val text =
                        failureSurface(failure, direction, host, platform).text.resolve(locale)
                    assertTrue(
                        "empty text for $failure in ${locale.resources.configuration.locales[0]}",
                        text.isNotBlank(),
                    )
                    assertFalse("unresolved placeholder for $failure: $text", text.contains("%"))
                }
            }
        }
    }

    @Test
    fun aRefusalDependsOnTheDirectionAndPlatform() {
        val conflict = Failure.ComputerRefused(Code.ROUTE_CONFLICT)
        assertEquals(
            R.string.failure_no_virtual_microphone,
            failureText(conflict, 0, platform = "Windows").id,
        )
        assertEquals(
            R.string.failure_no_virtual_microphone_linux,
            failureText(conflict, 0, platform = "linux").id,
        )
        assertEquals(
            R.string.failure_mic_route_conflict,
            failureText(conflict, 0, platform = null).id,
        )
        assertEquals(
            R.string.failure_capture_unavailable,
            failureText(conflict, 1, platform = "Windows").id,
        )
        assertEquals(
            UiText(R.string.failure_computer_unsupported),
            failureText(Failure.ComputerRefused(Code.UNSUPPORTED)),
        )
    }

    @Test
    fun failuresNameTheirSurfaceAndTheirAction() {
        assertEquals(FailureKind.BANNER, failureSurface(Failure.ConnectTimeout()).kind)
        assertEquals(FailureAction.RETRY, failureSurface(Failure.ConnectTimeout()).action)
        assertEquals(FailureKind.TOAST, failureSurface(Failure.AudioFault("mic")).kind)
        assertEquals(FailureAction.NONE, failureSurface(Failure.AudioFault("mic")).action)
        assertEquals(FailureKind.DIALOG, failureSurface(Failure.Revoked()).kind)
        assertEquals(FailureAction.UNPAIR, failureSurface(Failure.Revoked()).action)
        assertEquals(FailureKind.HIDDEN, failureSurface(Failure.Cancelled()).kind)
        assertEquals(
            FailureAction.COPY_LOGS,
            failureSurface(Failure.Internal("epoch exhausted")).action,
        )
        assertEquals(
            FailureAction.TAKE_OVER,
            failureSurface(Failure.InUse(owner = "beast", generation = 4uL)).action,
        )
    }

    @Test
    fun theComputerNameTravelsIntoTheWords() {
        val text = failureSurface(Failure.ConnectTimeout(), host = "beast").text
        assertEquals("beast", text.args.single())
        assertTrue(text.resolve(inLanguage("en")).contains("beast"))
    }

    @Test
    fun missingHostUsesALocalizedFallback() {
        val english = inLanguage("en")
        val spanish = inLanguage("es")
        val text = failureSurface(Failure.ConnectTimeout()).text
        assertTrue(text.args.single() is UiText)
        assertTrue(text.resolve(english).contains("your computer"))
        assertTrue(text.resolve(spanish).contains("tu computadora"))
        assertFalse(text.resolve(english).contains("%"))
    }

    @Test
    fun inUseNamesTheOwnerWhenPresent() {
        val named = failureSurface(Failure.InUse("beast", 4uL), host = "PC").text
        val namedText = named.resolve(inLanguage("en"))
        assertTrue(namedText.contains("PC"))
        assertTrue(namedText.contains("beast"))
        assertFalse(namedText.contains("null"))

        val anonymous = failureSurface(Failure.InUse(null, 1uL), host = "PC").text
        val anonymousText = anonymous.resolve(inLanguage("en"))
        assertTrue(anonymousText.contains("PC"))
        assertFalse(anonymousText.contains("null"))
    }

    @Test
    fun audioFaultNamesTheBrokenDirection() {
        assertEquals(R.string.failure_audio_fault_mic, failureText(Failure.AudioFault("mic")).id)
        assertEquals(
            R.string.failure_audio_fault_playback,
            failureText(Failure.AudioFault("playback")).id,
        )
    }

    @Test
    fun anInternalFailureHidesItsDetailFromTheScreen() {
        val failure = Failure.Internal("epoch exhausted")
        assertEquals(UiText(R.string.failure_internal), failureText(failure))
        assertNull(failureText(failure).args.firstOrNull())

        assertEquals("epoch exhausted", failureDetail(failure))
        assertNull(failureDetail(Failure.Cancelled()))
    }

    private fun contexts(): List<Triple<String?, String?, Int?>> =
        listOf(Triple(null, null, 0), Triple("beast", "Linux", 1), Triple("beast", "Windows", 0))
}
