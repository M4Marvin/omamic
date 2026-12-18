package audio.omamic

import audio.omamic.native.Code
import audio.omamic.native.Failure
import audio.omamic.native.PairOutcome

internal enum class FailureKind {

    HIDDEN,
    BANNER,
    TOAST,
    DIALOG,
    INLINE,
}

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

internal fun failureSurface(
    failure: Failure,
    direction: Int? = null,
    host: String? = null,
    platform: String? = null,
): FailureSurface {
    fun text(id: Int, vararg args: Any) = UiText(id, args.toList())
    fun hostArg(): Any = host?.takeIf { it.isNotBlank() } ?: UiText(R.string.failure_host_fallback)
    fun hostText(id: Int) = UiText(id, listOf(hostArg()))
    return when (failure) {
        is Failure.Cancelled -> FailureSurface(text(R.string.failure_cancelled), FailureKind.HIDDEN)
        is Failure.ConnectTimeout ->
            FailureSurface(
                hostText(R.string.failure_connect_timeout),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.ControlTimeout ->
            FailureSurface(
                hostText(R.string.failure_control_timeout),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.IdentityChanged ->
            FailureSurface(
                hostText(R.string.failure_identity_changed),
                FailureKind.DIALOG,
                FailureAction.REPAIR,
            )
        is Failure.ProtocolMismatch ->
            FailureSurface(
                text(R.string.failure_protocol_mismatch),
                FailureKind.DIALOG,
                FailureAction.DISMISS,
            )
        is Failure.Revoked ->
            FailureSurface(
                hostText(R.string.failure_revoked),
                FailureKind.DIALOG,
                FailureAction.UNPAIR,
            )
        is Failure.Moved ->
            FailureSurface(text(R.string.failure_moved), FailureKind.BANNER, FailureAction.RETRY)
        is Failure.InUse ->
            FailureSurface(
                if (failure.owner.isNullOrBlank()) hostText(R.string.failure_in_use)
                else text(R.string.failure_in_use_owner, hostArg(), failure.owner),
                FailureKind.BANNER,
                FailureAction.TAKE_OVER,
            )
        is Failure.ComputerRefused ->
            FailureSurface(
                computerRefused(failure.reason, direction, hostArg(), platform),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.UnexpectedReply ->
            FailureSurface(
                hostText(R.string.failure_unexpected_reply),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.NoDesktopSelected ->
            FailureSurface(text(R.string.failure_no_desktop_selected), FailureKind.INLINE)
        is Failure.AudioUnavailable ->
            FailureSurface(
                text(R.string.failure_audio_unavailable),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.AudioFault ->
            FailureSurface(
                text(
                    if (failure.stream == "mic") R.string.failure_audio_fault_mic
                    else R.string.failure_audio_fault_playback
                ),
                FailureKind.TOAST,
            )
        is Failure.PairingRejected ->
            FailureSurface(
                hostText(R.string.failure_pairing_declined),
                FailureKind.INLINE,
                FailureAction.TRY_AGAIN,
            )
        is Failure.PairingTimedOut ->
            FailureSurface(
                text(R.string.failure_pairing_timed_out),
                FailureKind.INLINE,
                FailureAction.RETRY,
            )
        is Failure.PairingFailed ->
            when (failure.outcome) {
                PairOutcome.BUSY ->
                    FailureSurface(
                        hostText(R.string.failure_pairing_unavailable),
                        FailureKind.INLINE,
                        FailureAction.TRY_AGAIN,
                    )
                PairOutcome.FULL ->
                    FailureSurface(
                        hostText(R.string.failure_pairing_full),
                        FailureKind.INLINE,
                        FailureAction.TRY_AGAIN,
                    )
                PairOutcome.CANCELLED ->
                    FailureSurface(
                        text(R.string.failure_pairing_failed),
                        FailureKind.INLINE,
                        FailureAction.TRY_AGAIN,
                    )
            }
        is Failure.DesktopUnavailable ->
            FailureSurface(
                hostText(R.string.failure_desktop_unavailable),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.DesktopStorageFailed ->
            FailureSurface(
                text(R.string.failure_desktop_storage_failed),
                FailureKind.BANNER,
                FailureAction.COPY_LOGS,
            )
        is Failure.LocalStorageFailed ->
            FailureSurface(
                text(R.string.failure_local_storage_failed),
                FailureKind.BANNER,
                FailureAction.RETRY,
            )
        is Failure.EpochExhausted ->
            FailureSurface(text(R.string.failure_epoch_exhausted), FailureKind.TOAST)
        is Failure.EngineClosed ->
            FailureSurface(
                text(R.string.failure_internal),
                FailureKind.BANNER,
                FailureAction.COPY_LOGS,
            )
        is Failure.EngineBusy -> FailureSurface(text(R.string.failure_internal), FailureKind.TOAST)
        is Failure.Internal ->
            FailureSurface(
                text(R.string.failure_internal),
                FailureKind.BANNER,
                FailureAction.COPY_LOGS,
            )
    }
}

internal fun failureText(
    failure: Failure,
    direction: Int? = null,
    host: String? = null,
    platform: String? = null,
): UiText = failureSurface(failure, direction, host, platform).text

internal fun failureDetail(failure: Failure): String? =
    (failure as? Failure.Internal)?.detail?.takeUnless { it.isBlank() }

private fun computerRefused(
    reason: Code,
    direction: Int?,
    hostArg: Any,
    platform: String?,
): UiText =
    when (reason) {
        Code.ROUTE_CONFLICT ->
            UiText(
                when {
                    direction != 0 -> R.string.failure_capture_unavailable
                    platform.equals("windows", ignoreCase = true) ->
                        R.string.failure_no_virtual_microphone
                    platform.equals("linux", ignoreCase = true) ->
                        R.string.failure_no_virtual_microphone_linux
                    else -> R.string.failure_mic_route_conflict
                }
            )
        Code.BUSY -> UiText(R.string.failure_computer_busy)
        Code.UNAUTHORIZED -> UiText(R.string.failure_revoked, listOf(hostArg))
        Code.REVISION_CONFLICT -> UiText(R.string.failure_outputs_changed)
        Code.UNSUPPORTED -> UiText(R.string.failure_computer_unsupported)
        Code.INVALID -> UiText(R.string.failure_computer_invalid)
    }
