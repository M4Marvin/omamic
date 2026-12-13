package audio.omamic

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import audio.omamic.native.Computer
import audio.omamic.native.Route
import audio.omamic.native.SavedComputer
import audio.omamic.native.Settings
import audio.omamic.native.VoiceEdit
import kotlinx.coroutines.flow.StateFlow

/**
 * A thin facade over the process-scoped [SessionController]: every public
 * name and signature is unchanged, so no Compose screen changes. The engine,
 * the state and the service links all live in the controller, which survives
 * Activity recreation and clears untouched.
 */
class SessionViewModel(application: Application) : AndroidViewModel(application) {
    private val controller = application.sessionController()

    internal val view: StateFlow<UiState> get() = controller.view

    fun onServiceStarted(settings: Settings) = controller.onServiceStarted(settings)
    fun onServiceStartedFailed(settings: Settings) = controller.onServiceStartedFailed(settings)
    fun onServiceMute() = controller.onServiceMute()
    fun onAudioDevicesChanged() = controller.onAudioDevicesChanged()
    fun visible(value: Boolean) = controller.visible(value)
    fun startDiscovery() = controller.startDiscovery()
    fun refreshDiscovery() = controller.refreshDiscovery()
    fun handlePairingUri(rawUri: String, fromCamera: Boolean = false) =
        controller.handlePairingUri(rawUri, fromCamera)

    fun pair(computer: Computer) = controller.pair(computer)
    internal fun pair(computer: Computer, trusted: Boolean, token: String?) =
        controller.pair(computer, trusted, token)

    fun confirmPair() = controller.confirmPair()
    fun cancelPair() = controller.cancelPair()
    fun select(computer: SavedComputer) = controller.select(computer)
    fun connect() = controller.connect()
    fun refreshRoutes() = controller.refreshRoutes()
    fun route(revision: ULong, route: Route) = controller.route(revision, route)
    fun setTrusted(value: Boolean) = controller.setTrusted(value)
    fun voiceEdit(edit: VoiceEdit) = controller.voiceEdit(edit)
    fun edit(settings: Settings) = controller.edit(settings)
    fun applyGains() = controller.applyGains()
    fun stop() = controller.stop()
    fun authorize(settings: Settings?) = controller.authorize(settings)
    fun forget() = controller.forget()
    fun refreshReadings() = controller.refreshReadings()
    fun microphoneLevel(): Float? = controller.microphoneLevel()

    override fun onCleared() {
        super.onCleared()
        // The engine and the state live in the controller; only the screen's
        // presence is lost here.
        controller.onUiDetached()
    }
}