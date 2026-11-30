package audio.omamic

import android.app.Application
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import audio.omamic.native.*
import audio.omamic.native.Effect
import audio.omamic.native.UsbEndpoint
import audio.omamic.native.defaultPort
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** What the platform does for the core. One effect group at a time. */
internal interface EffectSink {
    /** The foreground service, when it runs. */
    var service: SessionService?

    fun run(effect: Effect)
}

/** The platform side: storage, discovery, the service and the locks. */
internal class PlatformEffects(private val application: Application) : EffectSink {
    override var service: SessionService? = null

    private val identity by lazy { IdentityStore(application) }
    private val preferences by lazy { Preferences(application) }
    private val audio by lazy { application.getSystemService(AudioManager::class.java) }
    private val wifi by lazy { application.getSystemService(WifiManager::class.java) }
    private var multicast: WifiManager.MulticastLock? = null

    /** The NSD worker: discovery parses and publishes there, never on the
     *  main thread; an mDNS storm cannot touch the UI. */
    private val nsdThread = android.os.HandlerThread("omamic-nsd").apply { start() }
    private val nsdHandler = android.os.Handler(nsdThread.looper)

    /** The screens' discovery and the quiet reconnect lookup. */
    private val screensDiscovery =
        NearbyDiscovery(
            application,
            nsdHandler,
            failed = { reason ->
                Core.process(Event.DiscoveryFailed(detail = reason.resolve(application)))
            },
        ) { nearby ->
            // NSD publishes per update, which floods the core; stage the
            // latest list and let the ticker flush it.
            stagedNearby.set(nearby)
        }
    private val reconnectDiscovery =
        NearbyDiscovery(application, nsdHandler) { nearby ->
            val selected = Core.view.value?.selected ?: return@NearbyDiscovery
            nearby
                .firstOrNull { it.compatible && it.fingerprint == selected }
                ?.let {
                    Core.process(
                        Event.Discovered(fingerprint = it.fingerprint, endpoint = it.endpoint)
                    )
                }
        }

    /** The USB tether follow, on its own worker, as the service ran it. */
    private val usbChecks = Channel<Unit>(Channel.CONFLATED)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var watchUsbWhenIdle = false

    /** The latest discovery list, flushed to the core a few times a second. */
    private val stagedNearby =
        java.util.concurrent.atomic.AtomicReference<List<audio.omamic.NearbyComputer>?>(null)
    private val usbChanged =
        object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                checkUsb()
            }
        }

    init {
        scope.launch {
            while (isActive) {
                followUsb()
                usbChecks.receive()
                // The re-look is level-triggered from the core; a failing
                // resolve answers at once, so pace the loop.
                delay(1_000)
            }
        }
        scope.launch {
            while (isActive) {
                delay(250)
                val staged = stagedNearby.getAndSet(null) ?: continue
                Core.process(
                    Event.DiscoveryResults(
                        nearby = staged.map {
                            Computer(
                                name = it.name,
                                fingerprint = it.fingerprint,
                                endpoint = it.endpoint,
                                endpoints = it.endpoints,
                                version = it.version,
                            )
                        },
                    ),
                )
            }
        }
        val tethering =
            IntentFilter().apply {
                addAction(TETHER_STATE_CHANGED)
                addAction(USB_STATE)
            }
        // Other apps may send these too; a spoofed one only triggers a look.
        if (Build.VERSION.SDK_INT >= 33) {
            application.registerReceiver(usbChanged, tethering, Context.RECEIVER_EXPORTED)
        } else {
            application.registerReceiver(usbChanged, tethering)
        }
    }

    override fun run(effect: Effect) {
        when (effect) {
            is Effect.RequestPermissions ->
                PermissionGate.ask(
                    effect.microphone,
                    effect.notifications,
                    effect.localNetwork,
                    application,
                )
            is Effect.ServiceStart -> serviceStart(effect)
            is Effect.ServicePromote -> service?.promote(effect.settings)
            is Effect.ServiceNotify ->
                service?.notify(
                    effect.state,
                    effect.microphoneRunning,
                    effect.muted,
                    effect.listeningRunning,
                    desktop(),
                )
            is Effect.ServiceRemoveForeground -> service?.removeForeground()
            is Effect.ServiceStop ->
                runCatching {
                    application.startService(
                        Intent(application, SessionService::class.java)
                            .setAction(SessionService.STOP)
                    )
                }
            is Effect.HoldLocks -> service?.holdLocks()
            is Effect.ReleaseLocks -> service?.releaseLocks()
            is Effect.MulticastLock -> multicastLock(effect.acquire)
            is Effect.WritePrefs ->
                scope.launch {
                    preferences.write(
                        effect.source,
                        effect.playbackGain,
                        effect.reconnect,
                        effect.trusted,
                    )
                }
            is Effect.SaveIdentity -> identity.writeRaw(effect.stored)
            is Effect.LoadIdentity ->
                Core.process(Event.IdentityLoaded(stored = identity.readRaw()))
            is Effect.LoadPrefs ->
                scope.launch {
                    val stored = preferences.load()
                    Core.process(
                        Event.PrefsLoaded(
                            source = stored.source,
                            playbackGain = stored.playbackGain,
                            reconnect = stored.reconnect,
                            trusted = stored.trusted,
                        )
                    )
                }
            is Effect.Discover -> discover(effect)
            is Effect.CheckUsb -> checkUsb()
            is Effect.OpenTetherSettings -> UsbTether.open(application)
            is Effect.CopyText -> copy(effect.text)
            is Effect.OpenUri -> openUri(effect.uri)
            is Effect.Engine -> {}
        }
    }

    private fun serviceStart(effect: Effect.ServiceStart) {
        val settings = effect.settings ?: return
        try {
            val intent =
                Intent(application, SessionService::class.java)
                    .setAction(SessionService.START)
                    .putExtra("settings", settings.toBundle())
            if (Build.VERSION.SDK_INT >= 26) {
                application.startForegroundService(intent)
            } else {
                application.startService(intent)
            }
        } catch (e: Exception) {
            Core.process(Event.ServiceStarted(ok = false, settings = settings))
        }
    }

    /** The selected computer's address, for the notification's title. */
    private fun desktop(): String = Core.view.value?.desktop.orEmpty()

    private fun discover(effect: Effect.Discover) {
        if (effect.reconnect) {
            if (effect.start) reconnectDiscovery.start() else reconnectDiscovery.stop()
            return
        }
        watchUsbWhenIdle = effect.start
        if (!effect.start) {
            screensDiscovery.stop()
            return
        }
        if (PermissionGate.needsLocalNetwork(application)) {
            // Android 17 asks before an app may reach the local network; the ask
            // waits for the onboarding button, and the discovery starts when the
            // answer says yes.
            PermissionGate.deferLocalNetwork()
            return
        }
        checkUsb()
        runCatching { screensDiscovery.start() }
            .onFailure { error -> Core.process(Event.DiscoveryFailed(detail = error.reason())) }
    }

    /** Looks at USB tethering again after something it depends on changed. */
    internal fun checkUsb() {
        usbChecks.trySend(Unit)
    }

    /**
     * The mechanism of `followUsb`: enumerate the tether interfaces and ask the selected computer
     * for its address there; the core decides whether the session moves.
     */
    private fun followUsb() {
        val selected = Core.view.value
        val interfaces =
            runCatching { UsbRoutes.interfaces() }
                .getOrElse {
                    Core.process(Event.UsbChanged(subnets = null, endpoint = null))
                    return
                }
        val saved =
            selected?.let { view -> view.saved.firstOrNull { it.fingerprint == view.selected } }
        val found =
            saved?.let {
                UsbMdns.resolve(
                    it.fingerprint,
                    it.endpoint.substringAfterLast(':').toIntOrNull() ?: defaultPort().toInt(),
                    interfaces,
                )
            }
        Core.process(
            Event.UsbChanged(
                subnets =
                    interfaces.map {
                        Subnet(
                            address = it.subnet.address.toUInt(),
                            prefix = it.subnet.prefixLength.toUByte(),
                        )
                    },
                endpoint =
                    found?.let { address ->
                        saved?.let { UsbEndpoint(fingerprint = it.fingerprint, endpoint = address) }
                    },
            )
        )
    }

    /** The Wi-Fi multicast lock, held while the shell browses. */
    private fun multicastLock(acquire: Boolean) {
        val wifi = wifi ?: return
        if (acquire && multicast == null) {
            multicast =
                wifi.createMulticastLock("omamic:mdns").apply {
                    setReferenceCounted(false)
                    acquire()
                }
        } else if (!acquire && multicast != null) {
            multicast?.release()
            multicast = null
        }
    }

    private fun copy(text: String) {
        val clipboard = application.getSystemService(ClipboardManager::class.java)
        // The copied report goes to the maintainer in English, as before.
        clipboard?.setPrimaryClip(ClipData.newPlainText("diagnostics", text))
    }

    private fun openUri(uri: String) {
        runCatching {
            application.startActivity(
                Intent(Intent.ACTION_VIEW, Uri.parse(uri)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            )
        }
    }

    companion object {
        // Hidden in the SDK, but sent to every app.
        private const val TETHER_STATE_CHANGED = "android.net.conn.TETHER_STATE_CHANGED"
        private const val USB_STATE = "android.hardware.usb.action.USB_STATE"
    }
}
