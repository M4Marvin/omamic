package audio.omamic

import android.content.Context
import android.content.res.Configuration
import androidx.test.core.app.ApplicationProvider
import audio.omamic.native.Code
import audio.omamic.native.Failure
import audio.omamic.native.PairOutcome
import java.util.Locale
import org.junit.Assert.assertEquals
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

    private fun allVariants(): List<Failure> =
        listOf(
            Failure.Cancelled(),
            Failure.ConnectTimeout(),
            Failure.ControlTimeout(),
            Failure.IdentityChanged(),
            Failure.ProtocolMismatch(),
            Failure.Revoked(),
            Failure.Moved(),
            Failure.InUse(owner = null, generation = 1uL),
            Failure.ComputerRefused(Code.ROUTE_CONFLICT),
            Failure.UnexpectedReply(),
            Failure.NoDesktopSelected(),
            Failure.AudioUnavailable(),
            Failure.AudioFault("mic"),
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
        )

    @Test
    fun everyFailureVariantHasASurfaceAndResolvableText() {
        val seen = mutableSetOf<Failure>()
        val english = inLanguage("en")
        val spanish = inLanguage("es")
        for (failure in allVariants()) {
            val surface = failureSurface(failure, 0, "beast")
            for (locale in listOf(english, spanish)) {
                val text = locale.getString(surface.text.id, *surface.text.args.toTypedArray())
                assertTrue(
                    "empty text for $failure in ${locale.resources.configuration.locales[0]}",
                    text.isNotBlank(),
                )
            }
            assertTrue("duplicate variant $failure", seen.add(failure))
        }
        assertEquals(25, seen.size)
    }

    @Test
    fun aRefusalDependsOnTheDirectionItBelongsTo() {
        val conflict = Failure.ComputerRefused(Code.ROUTE_CONFLICT)
        assertEquals(R.string.failure_no_virtual_microphone, failureText(conflict, 0).id)
        assertEquals(R.string.failure_capture_unavailable, failureText(conflict, 1).id)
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
    fun anInternalFailureHidesItsDetailFromTheScreen() {
        val failure = Failure.Internal("epoch exhausted")
        assertEquals(UiText(R.string.failure_internal), failureText(failure))
        assertNull(failureText(failure).args.firstOrNull())
        // The detail is not lost: the diagnostics report carries it.
        assertEquals("epoch exhausted", failureDetail(failure))
        assertNull(failureDetail(Failure.Cancelled()))
    }
}
