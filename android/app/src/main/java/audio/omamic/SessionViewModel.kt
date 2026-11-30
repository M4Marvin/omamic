package audio.omamic

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import audio.omamic.native.Computer
import audio.omamic.native.Event
import audio.omamic.native.Route
import audio.omamic.native.SavedComputer
import audio.omamic.native.Settings
import audio.omamic.native.UiView
import audio.omamic.native.VoiceEdit
import kotlinx.coroutines.flow.StateFlow

/**
 * The screens' handle on the core: events in, one view out. Everything the screens know lives in
 * `UiView`; nothing is decided here.
 */
class SessionViewModel(application: Application) : AndroidViewModel(application) {
    init {
        // The screens' handle on the core: created once, shared with the service.
        Core.ensure(application)
    }

    /** The latest view, as the core published it. */
    internal val view: StateFlow<UiView?> = Core.view

    // Every event goes through `Core.process`, which runs the returned shell
    // effects on the shell executor; a raw `UiCore.process` here would drop
    // them, and the permission asks and service starts would never run.
    internal fun visible(value: Boolean) = Core.process(Event.Visible(value))

    internal fun startDiscovery() = Core.process(Event.StartDiscovery)

    internal fun refreshDiscovery() = Core.process(Event.RefreshDiscovery)

    internal fun pair(computer: Computer) = Core.process(Event.Pair(computer))

    internal fun confirmPair() = Core.process(Event.PairConfirm)

    internal fun cancelPair() = Core.process(Event.PairCancel)

    internal fun select(computer: SavedComputer) = Core.process(Event.Select(computer.fingerprint))

    internal fun forget() = Core.process(Event.Forget)

    internal fun connect() = Core.process(Event.Connect)

    internal fun refreshRoutes() = Core.process(Event.RefreshRoutes)

    internal fun route(revision: ULong, route: Route) = Core.process(Event.Route(revision, route))

    internal fun setTrusted(value: Boolean) = Core.process(Event.SetTrusted(value))

    internal fun voiceEdit(edit: VoiceEdit) = Core.process(Event.VoiceEdit(edit))

    /**
     * The audio toggles and the bare connect, through the core's permission gate, as
     * `MainActivity.authorize` did.
     */
    internal fun authorize(settings: Settings?) {
        val current = view.value?.settings ?: Settings()
        if (settings != null && !settings.mic && !settings.playback) {
            Core.process(Event.EditSettings(settings))
            Core.process(Event.ApplySettings)
            return
        }
        if (settings != null && settings.mic != current.mic) {
            Core.process(Event.Mic(settings.mic))
        }
        if (settings != null && settings.playback != current.playback) {
            Core.process(Event.Listen(settings.playback))
        }
        if (
            settings != null &&
                settings.mic == current.mic &&
                settings.playback == current.playback &&
                settings.muted != current.muted
        ) {
            // A muted-only change (the mute row): the directions did not
            // move, so the mute carries the whole intent.
            Core.process(Event.Mute(settings.muted))
        }
        if (settings == null) {
            Core.process(Event.Connect)
        }
    }

    /** The optimistic settings edit; the sliders call this while dragging. */
    /** Stops whatever the screens wanted, from the current view's settings. */
    internal fun stop() {
        val current = view.value?.settings ?: Settings()
        val stopped = current.copy(mic = false, playback = false, muted = false)
        Core.process(Event.EditSettings(stopped))
        Core.process(Event.ApplySettings)
    }

    internal fun edit(settings: Settings) = Core.process(Event.EditSettings(settings))

    /** Pushes the edited settings through, as releasing the volume did. */
    internal fun applyGains() = Core.process(Event.ApplySettings)
}
