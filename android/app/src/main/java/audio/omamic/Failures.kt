package audio.omamic

import audio.omamic.native.Code
import audio.omamic.native.Failure

/**
 * How a failure earns its place on the screen. The engine reports what happened; this decides
 * where it shows and what the person can do about it. Raw engine detail never reaches the UI.
 */
internal enum class FailureKind {
    /** Nothing to show: dismissed quietly. */
    HIDDEN,
    /** A banner above the content, with the action next to the words. */
    BANNER,
    /** A short auto-dismissing note; the engine is already recovering. */
    TOAST,
    /** A dialog that wants a decision before work can continue. */
    DIALOG,
    /** Inline where the control lives: the state itself says it. */
    INLINE,
}

/** The action a failure offers, dispatched by the shell. */
internal enum class FailureAction {
    NONE,
    RETRY,
    RETRY_NOW,
    UNPAIR,
    REPAIR,
    TAKE_OVER,
    DISMISS,
    SWITCH,
    COPY_LOGS,
    TRY_AGAIN,
}

internal data class FailureSurface(
    val text: UiText,
    val kind: FailureKind = FailureKind.BANNER,
    val action: FailureAction = FailureAction.NONE,
)

/**
 * Words and a place for the failures the native engine reports. `direction` is 0 for the
 * microphone and 1 for listening when the failure belongs to one of them; `host` is the
 * computer's name, so the words can name it.
 */
internal fun failureSurface(failure: Failure, direction: Int? = null, host: String? = null): FailureSurface {
    fun text(id: Int, vararg args: Any) = UiText(id, args.toList())
    fun hostText(id: Int) = UiText(id, listOfNotNull(host))
    return when (failure) {
        is Failure.Cancelled -> FailureSurface(text(R.string.failure_cancelled), FailureKind.HIDDEN)
        is Failure.ConnectTimeout ->
            FailureSurface(hostText(R.string.failure_connect_timeout), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.ControlTimeout ->
            FailureSurface(hostText(R.string.failure_control_timeout), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.AudioDiscontinuity ->
            FailureSurface(text(R.string.failure_audio_discontinuity), FailureKind.TOAST)
        is Failure.ConnectionLost ->
            FailureSurface(hostText(R.string.failure_connection_lost), FailureKind.BANNER, FailureAction.RETRY_NOW)
        is Failure.Revoked ->
            FailureSurface(hostText(R.string.failure_revoked), FailureKind.DIALOG, FailureAction.UNPAIR)
        is Failure.Moved ->
            FailureSurface(text(R.string.failure_moved), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.Refused ->
            FailureSurface(hostText(R.string.failure_refused), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.ComputerRefused ->
            FailureSurface(
                computerRefused(failure.reason, direction, host),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.UnexpectedReply ->
            FailureSurface(hostText(R.string.failure_unexpected_reply), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.ProtocolMismatch ->
            FailureSurface(text(R.string.failure_protocol_mismatch), FailureKind.DIALOG, FailureAction.DISMISS)
        is Failure.IdentityChanged ->
            FailureSurface(hostText(R.string.failure_identity_changed), FailureKind.DIALOG, FailureAction.REPAIR)
        is Failure.InUse ->
            FailureSurface(hostText(R.string.failure_in_use), FailureKind.BANNER, FailureAction.TAKE_OVER)
        is Failure.OutputsChanged ->
            FailureSurface(text(R.string.failure_outputs_changed), FailureKind.TOAST, FailureAction.SWITCH)
        is Failure.NotConnected ->
            FailureSurface(text(R.string.failure_not_connected), FailureKind.INLINE)
        is Failure.AudioUnavailable ->
            FailureSurface(text(R.string.failure_audio_unavailable), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.AudioDeviceDisconnected ->
            FailureSurface(text(R.string.failure_audio_device_disconnected), FailureKind.TOAST)
        is Failure.RouteDisconnected ->
            FailureSurface(text(R.string.failure_route_disconnected), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.PairingUnavailable ->
            FailureSurface(hostText(R.string.failure_pairing_unavailable), FailureKind.INLINE)
        is Failure.PairingDeclined ->
            FailureSurface(hostText(R.string.failure_pairing_declined), FailureKind.INLINE, FailureAction.TRY_AGAIN)
        is Failure.PairingFull ->
            FailureSurface(hostText(R.string.failure_pairing_full), FailureKind.INLINE)
        is Failure.PromptUnavailable ->
            FailureSurface(text(R.string.failure_prompt_unavailable), FailureKind.INLINE, FailureAction.RETRY)
        is Failure.EngineClosed ->
            FailureSurface(text(R.string.failure_internal), FailureKind.BANNER, FailureAction.COPY_LOGS)
        is Failure.EngineBusy ->
            FailureSurface(text(R.string.failure_internal), FailureKind.TOAST)
        is Failure.Internal ->
            // The detail stays out of the UI; it lives in the diagnostics report.
            FailureSurface(text(R.string.failure_internal), FailureKind.BANNER, FailureAction.COPY_LOGS)
    }
}

/** Kept for read-only call sites that only need the words (tests, diagnostics). */
internal fun failureText(failure: Failure, direction: Int? = null, host: String? = null): UiText =
    failureSurface(failure, direction, host).text

/**
 * The engine detail a report should carry: `Internal`'s payload and nothing else — the UI never
 * shows it, the clipboard report does.
 */
internal fun failureDetail(failure: Failure): String? =
    (failure as? Failure.Internal)?.detail?.takeUnless { it.isBlank() }

private fun computerRefused(reason: Code, direction: Int?, host: String?): UiText =
    when (reason) {
        Code.ROUTE_CONFLICT ->
            UiText(
                if (direction == 0) R.string.failure_no_virtual_microphone
                else R.string.failure_capture_unavailable
            )
        Code.BUSY -> UiText(R.string.failure_computer_busy)
        Code.UNAUTHORIZED -> UiText(R.string.failure_revoked, listOfNotNull(host))
        Code.REVISION_CONFLICT -> UiText(R.string.failure_outputs_changed)
        Code.UNSUPPORTED -> UiText(R.string.failure_computer_unsupported)
        Code.INVALID -> UiText(R.string.failure_computer_invalid)
    }
