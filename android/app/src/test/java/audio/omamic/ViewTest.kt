package audio.omamic

import audio.omamic.native.Direction
import audio.omamic.native.Failure
import audio.omamic.native.SessionState
import audio.omamic.native.Settings
import audio.omamic.native.Status

internal fun status(
    state: SessionState = SessionState.AUTHENTICATED,
    connectedEndpoint: String? = null,
    microphoneError: Failure? = null,
) =
    Status(
        state = state,
        reconnectAllowed = true,
        revoked = false,
        enrolled = true,
        desktop = "192.0.2.1:47165",
        connectedEndpoint = connectedEndpoint,
        desired = Settings(),
        microphone = Direction(running = false, error = microphoneError),
        listening = Direction(running = false, error = null),
        owner = null,
        ownershipGeneration = null,
        owned = true,
        desktopRoutes = null,
        error = null,
        audio = null,
        callbackFrames = null,
        rttMs = null,
        listeningStats = null,
        transportDrops = null,
    )

internal fun view(
    state: SessionState = SessionState.AUTHENTICATED,
    connectedEndpoint: String? = null,
    microphoneError: Failure? = null,
    microphoneRunning: Boolean = false,
) =
    UiStateInit()
        .copy(
            ready = true,
            status = status(state, connectedEndpoint, microphoneError = microphoneError),
            state = state,
            connected = state == SessionState.AUTHENTICATED || state == SessionState.STREAMING,
            endpoint = connectedEndpoint,
            microphoneError = microphoneError,
            microphoneRunning = microphoneRunning,
        )
