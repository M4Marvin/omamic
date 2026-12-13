package audio.omamic

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import android.os.PowerManager
import androidx.annotation.RequiresApi
import androidx.annotation.StringRes
import audio.omamic.native.Settings
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * The foreground shell: the notification, the wake and wifi locks and the audio-device watch. Every
 * decision comes from the core; the engine lives there too.
 */
class SessionService : Service() {
    private val controller get() = application.sessionController()
    private lateinit var audio: AudioManager
    private lateinit var wake: PowerManager.WakeLock
    // Wi-Fi power save delivers incoming audio in ~100 ms beacon bursts.
    private lateinit var wifiLocks: List<WifiManager.WifiLock>
    private var foreground = false
    private val mainHandler = Handler(Looper.getMainLooper())
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var stopGeneration: Long = 0
    private var stopFallback: Runnable? = null
    private var foregroundTypes = 0
    private var desktop = ""

    private val devices =
        object : AudioDeviceCallback() {
            override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) {
                controller.onAudioDevicesChanged()
            }

            override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) {
                controller.onAudioDevicesChanged()
            }
        }

    override fun onCreate() {
        super.onCreate()
        audio = getSystemService(AudioManager::class.java)
        wake =
            getSystemService(PowerManager::class.java)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "omamic:duplex")
                .apply { setReferenceCounted(false) }
        val wifi = applicationContext.getSystemService(WifiManager::class.java)
        wifiLocks =
            buildList {
                    if (wifi == null) return@buildList
                    if (Build.VERSION.SDK_INT >= 29)
                        add(
                            wifi.createWifiLock(
                                WifiManager.WIFI_MODE_FULL_LOW_LATENCY,
                                "omamic:low-latency",
                            )
                        )
                    // No-op from Android 14; covers older releases and background use.
                    if (Build.VERSION.SDK_INT < 34)
                        @Suppress("DEPRECATION")
                        add(
                            wifi.createWifiLock(
                                WifiManager.WIFI_MODE_FULL_HIGH_PERF,
                                "omamic:high-perf",
                            )
                        )
                }
                .onEach { it.setReferenceCounted(false) }
        if (Build.VERSION.SDK_INT >= 26)
            getSystemService(NotificationManager::class.java)
                .createNotificationChannel(
                    NotificationChannel(
                        CHANNEL,
                        getString(R.string.notification_channel),
                        NotificationManager.IMPORTANCE_LOW,
                    )
                )
        audio.registerAudioDeviceCallback(devices, mainHandler)
        controller.attachService(this)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        Log.i(TAG, "onStartCommand action=${intent?.action} gen=$stopGeneration startId=$startId")
        when (intent?.action) {
            START -> {
                // A new start supersedes any pending stop fallback.
                stopGeneration++
                cancelStopFallback()
                try {
                    val settings =
                        settingsFrom(intent.getBundleExtra("settings") ?: error("Missing settings"))
                    // Only the visible screens issue START. No boot receiver,
                    // sticky restart, remote command, or notification can enable mic.
                    require(settings.mic || settings.playback)
                    if (settings.mic)
                        require(
                            checkSelfPermission(Manifest.permission.RECORD_AUDIO) ==
                                PackageManager.PERMISSION_GRANTED
                        )
                    promote(settings)
                    controller.onServiceStarted(settings)
                } catch (e: Exception) {
                    val settings =
                        intent.getBundleExtra("settings")?.let {
                            runCatching { settingsFrom(it) }.getOrNull()
                        }
                    controller.onServiceStartedFailed(settings ?: Settings())
                    // startForegroundService set fgRequired: stopSelf() alone
                    // crashes in bringDownServiceLocked. Satisfy the contract
                    // with a minimal fallback promotion first, then tear down.
                    if (!foreground) {
                        runCatching {
                            startForeground(
                                NOTIFICATION,
                                notification(
                                    getString(R.string.notification_idle),
                                    R.string.diagnostics_off,
                                    R.string.diagnostics_off,
                                ),
                            )
                        }
                        removeForeground()
                        stopSelf()
                    }
                }
            }
            MUTE -> controller.onServiceMute()
            STOP -> {
                // The controller runs on a process scope, so this works even
                // after the Activity was swiped away.
                controller.stop()
                notify(ServiceState.IDLE, false, false, false, desktop)
                // Remove any previously scheduled fallback first: a double
                // STOP must never orphan a runnable that fires early.
                stopFallback?.let { mainHandler.removeCallbacks(it) }
                stopFallback = null
                stopGeneration++
                val gen = stopGeneration
                stopFallback = Runnable {
                        Log.i(TAG, "stop fallback firing gen=$gen current=$stopGeneration")
                        if (stopGeneration != gen) return@Runnable
                        // A hung RPC must never leave a ghost microphone.
                        // Await the forced stop, and only tear down after it
                        // returns (serviceScope is Main.immediate, so the
                        // generation check below still runs on Main).
                        serviceScope.launch {
                            controller.forceStopEngineSuspend()
                            if (stopGeneration != gen) return@launch
                            Log.i(TAG, "stop fallback tearing down gen=$gen")
                            releaseLocks()
                            removeForeground()
                            stopSelf()
                        }
                    }.also { mainHandler.postDelayed(it, 2000) }
            }
        }
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        Log.i(TAG, "onDestroy gen=$stopGeneration")
        cancelStopFallback()
        serviceScope.cancel()
        audio.unregisterAudioDeviceCallback(devices)
        releaseLocks()
        controller.detachServiceIf(this)
        super.onDestroy()
    }

    private fun cancelStopFallback() {
        stopFallback?.let { mainHandler.removeCallbacks(it) }
        stopFallback = null
    }

    @RequiresApi(29)
    private fun serviceTypes(s: Settings): Int =
        (if (s.mic && Build.VERSION.SDK_INT >= 30) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        else 0) or (if (s.playback) ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK else 0)

    /** Brings the service to the foreground with the settings' types. */
    fun promote(s: Settings) {
        val types = if (Build.VERSION.SDK_INT >= 29) serviceTypes(s) else 0
        // Android 14+ checks microphone while-in-use permissions here.
        if (Build.VERSION.SDK_INT >= 29 && types != 0)
            startForeground(
                NOTIFICATION,
                notification(
                    getString(R.string.notification_connecting),
                    if (s.mic && !s.muted) R.string.diagnostics_on else R.string.diagnostics_off,
                    if (s.playback) R.string.diagnostics_on else R.string.diagnostics_off,
                ),
                types,
            )
        else
            startForeground(
                NOTIFICATION,
                notification(
                    getString(R.string.notification_connecting),
                    if (s.mic && !s.muted) R.string.diagnostics_on else R.string.diagnostics_off,
                    if (s.playback) R.string.diagnostics_on else R.string.diagnostics_off,
                ),
            )
        foreground = true
        foregroundTypes = types
    }

    /** Held for exactly as long as audio flows; releaseLocks() ends it. */
    @SuppressLint("WakelockTimeout")
    fun holdLocks() {
        if (!wake.isHeld) wake.acquire()
        wifiLocks.forEach { if (!it.isHeld) it.acquire() }
    }

    fun releaseLocks() {
        if (wake.isHeld) wake.release()
        wifiLocks.forEach { if (it.isHeld) it.release() }
    }

    /** Engine-confirmed teardown: never stopSelf() a service that never promoted. */
    internal fun stopIfForeground() {
        if (foreground) {
            removeForeground()
            stopSelf()
        }
    }

    @SuppressLint("ObsoleteSdkInt") // The foss flavor still runs on Android 6.
    fun removeForeground() {
        if (Build.VERSION.SDK_INT >= 24) stopForeground(STOP_FOREGROUND_REMOVE)
        else @Suppress("DEPRECATION") stopForeground(true)
        foreground = false
    }

    /** Rebuilds the ongoing notification from what the core decided. */
    internal fun notify(
        state: ServiceState,
        microphoneRunning: Boolean,
        muted: Boolean,
        listeningRunning: Boolean,
        desktop: String,
    ) {
        this.desktop = desktop
        val microphone =
            when {
                microphoneRunning -> R.string.diagnostics_on
                muted -> R.string.diagnostics_muted
                else -> R.string.diagnostics_off
            }
        // The state leads the title; while the mic runs muted, Muted is the state.
        val word =
            if (state == ServiceState.STREAMING && microphoneRunning && muted)
                getString(R.string.notification_muted)
            else getString(stateText(state))
        val notification =
            notification(
                word,
                microphone,
                if (listeningRunning) R.string.diagnostics_on else R.string.diagnostics_off,
            )
        getSystemService(NotificationManager::class.java)?.notify(NOTIFICATION, notification)
    }

    @StringRes
    private fun stateText(state: ServiceState): Int =
        when (state) {
            ServiceState.RECONNECTING -> R.string.notification_reconnecting
            ServiceState.STREAMING -> R.string.notification_streaming
            ServiceState.CONNECTED -> R.string.notification_connected
            ServiceState.IDLE -> R.string.notification_idle
        }

    private fun notification(
        state: String,
        @StringRes microphone: Int,
        @StringRes listen: Int,
    ): Notification {
        fun action(name: String, code: Int) =
            PendingIntent.getService(
                this,
                code,
                Intent(this, SessionService::class.java).setAction(name),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        val open =
            PendingIntent.getActivity(
                this,
                0,
                Intent(this, MainActivity::class.java),
                PendingIntent.FLAG_IMMUTABLE,
            )
        val builder =
            if (Build.VERSION.SDK_INT >= 26) Notification.Builder(this, CHANNEL)
            else @Suppress("DEPRECATION") Notification.Builder(this)
        // The address reads as the machine's voice: monospace.
        val body =
            android.text.SpannableString(
                getString(R.string.notification_text, desktop, getString(microphone), getString(listen))
            )
        if (desktop.isNotEmpty())
            body.setSpan(
                android.text.style.TypefaceSpan("monospace"),
                0,
                desktop.length,
                android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
            )
        return builder
            .setSmallIcon(R.drawable.ic_stat_omamic)
            .setColor(0xFFB4BEFE.toInt())
            .setContentTitle(getString(R.string.notification_title, state))
            .setContentText(body)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .addAction(
                Notification.Action.Builder(
                        android.graphics.drawable.Icon.createWithResource(this@SessionService, R.drawable.ic_x),
                        getString(R.string.notification_stop),
                        action(STOP, 1),
                    )
                    .build()
            )
            .apply {
                // Mute shows only while the microphone runs unmuted.
                if (microphone == R.string.diagnostics_on)
                    addAction(
                        Notification.Action.Builder(
                                android.graphics.drawable.Icon.createWithResource(this@SessionService, R.drawable.ic_mic),
                                getString(R.string.notification_mute),
                                action(MUTE, 2),
                            )
                            .build()
                    )
            }
            .build()
    }

    companion object {
        internal const val START = "audio.omamic.dx.START"
        internal const val STOP = "audio.omamic.dx.STOP"
        private const val MUTE = "audio.omamic.dx.MUTE"
        private const val CHANNEL = "session"
        private const val NOTIFICATION = 1
        private const val TAG = "OmamicSvc"
    }
}
