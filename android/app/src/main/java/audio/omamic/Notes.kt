package audio.omamic

import audio.omamic.native.*

/**
 * Words for the notes the core reports. The core says what happened; this picks the strings, as
 * `Failures.kt` does for failures.
 */
internal fun noteText(note: Note): UiText =
    when (note.kind) {
        NoteKind.PAIRED_WITH ->
            note.detail?.let { UiText(R.string.paired_with, listOf(it)) }
                ?: UiText(R.string.paired_with)
        NoteKind.PAIRING_CANCELLED -> UiText(R.string.pairing_cancelled)
        NoteKind.PAIRING_FAILED -> UiText(R.string.pairing_failed, listOf(note.detail.orEmpty()))
        NoteKind.COMPUTER_FORGOTTEN -> UiText(R.string.computer_forgotten)
        NoteKind.COMPUTER_FORGET_FAILED ->
            UiText(R.string.computer_forget_failed, listOf(note.detail.orEmpty()))
        NoteKind.COMPUTER_SELECT_FAILED ->
            UiText(R.string.computer_select_failed, listOf(note.detail.orEmpty()))
        NoteKind.SERVICE_STOPPED -> UiText(R.string.message_service_stopped)
        NoteKind.DEVICE_DISCONNECTED -> UiText(R.string.message_device_disconnected)
        NoteKind.DIRECTIONS_STOPPED -> UiText(R.string.message_directions_stopped)
        NoteKind.PERMISSION_DENIED -> UiText(R.string.message_permission_denied)
        NoteKind.LOCAL_NETWORK_NEEDED -> UiText(R.string.message_local_network_needed)
        NoteKind.MESSAGE_PAIR_FIRST -> UiText(R.string.message_pair_first)
        NoteKind.DISCOVERY_UNAVAILABLE ->
            UiText(R.string.discovery_unavailable, listOf(note.detail.orEmpty()))
        NoteKind.DISCOVERY_FAILED ->
            UiText(R.string.discovery_failed, listOf(note.detail.orEmpty()))
        NoteKind.ADDRESS_TIMED_OUT -> UiText(R.string.address_timed_out)
        NoteKind.ADDRESS_FAILED -> UiText(R.string.address_failed, listOf(note.detail.orEmpty()))
        NoteKind.ADDRESS_UNAVAILABLE ->
            UiText(R.string.address_unavailable, listOf(note.detail.orEmpty()))
        NoteKind.ADDRESS_UNAVAILABLE_CODE ->
            UiText(R.string.address_unavailable_code, listOf(note.detail.orEmpty()))
        else -> UiText(R.string.failure_internal)
    }
