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
import android.os.PowerManager
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.annotation.StringRes

/**
 * The foreground shell: the notification, the wake and wifi locks and the audio-device watch. Every
 * decision comes from the core; the service is only a Main-thread OS actuator.
 */
class SessionService : Service() {
    private var controllerOverride: SessionController? = null
    private val controller
        get() = controllerOverride ?: application.sessionController()

    private lateinit var audio: AudioManager
    private lateinit var wake: PowerManager.WakeLock
    // Wi-Fi power save delivers incoming audio in ~100 ms beacon bursts.
    private lateinit var wifiLocks: List<WifiManager.WifiLock>
    private var foreground = false
    private var destroying = false
    private var lastNotification: Notification? = null
    private var lastTypes: Int = 0
    private val mainHandler = Handler(Looper.getMainLooper())
    private var desktop = ""

    private val devices =
        object : AudioDeviceCallback() {
            override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) {
                audioDevicesChanged()
            }

            override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) {
                audioDevicesChanged()
            }
        }

    private fun audioDevicesChanged() {
        if (!foreground) return
        controller.onAudioDevicesChanged()
    }

    internal fun attachControllerForTest(controller: SessionController) {
        controllerOverride = controller
    }

    internal val foregroundActive: Boolean
        get() = foreground

    internal fun locksHeld(): Boolean =
        (::wake.isInitialized && wake.isHeld) ||
            (::wifiLocks.isInitialized && wifiLocks.any { it.isHeld })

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
        Log.d(TAG, "onStartCommand action=${intent?.action} startId=$startId")
        when (intent?.action) {
            START -> {
                val token = intent.getLongExtra(EXTRA_START_TOKEN, -1L)
                val settings =
                    intent.getBundleExtra("settings")?.let {
                        runCatching { settingsFrom(it) }.getOrNull()
                    }
                val wasForeground = foreground
                if (!controller.acceptsServiceStart(token)) {
                    if (wasForeground) {
                        satisfyExistingForegroundContract()
                        return START_NOT_STICKY
                    }
                    satisfyFreshStartContractSafely()
                    return START_NOT_STICKY
                }
                if (
                    settings == null ||
                        !(settings.mic || settings.playback) ||
                        (settings.mic && !hasRecordAudio())
                ) {
                    controller.onServiceStartedFailed(token, keepExisting = wasForeground)
                    if (wasForeground) {
                        satisfyExistingForegroundContract()
                        return START_NOT_STICKY
                    }
                    satisfyFreshStartContractSafely()
                    return START_NOT_STICKY
                }
                if (!promote(settings)) {
                    controller.onServiceStartedFailed(token, keepExisting = wasForeground)
                    if (wasForeground) {
                        satisfyExistingForegroundContract()
                        return START_NOT_STICKY
                    }
                    satisfyFreshStartContractSafely()
                    return START_NOT_STICKY
                }
                foreground = true
                holdLocks()
                controller.onServiceStarted(token, settings)
            }
            MUTE -> controller.onServiceMute()
            STOP -> {
                // The controller runs on a process scope, so this works even
                // after the Activity was swiped away.
                controller.stop()
            }
        }
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        destroying = true
        val wasActive = foreground
        if (wasActive) {
            controller.stop()
        }
        notificationManager()?.cancel(NOTIFICATION)
        unregisterAudioDeviceCallback()
        releaseLocks()
        foreground = false
        lastNotification = null
        controller.detachServiceIf(this)
        controllerOverride = null
        super.onDestroy()
    }

    private fun unregisterAudioDeviceCallback() {
        if (::audio.isInitialized) runCatching { audio.unregisterAudioDeviceCallback(devices) }
    }

    private fun hasRecordAudio(): Boolean =
        checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    @RequiresApi(29)
    private fun serviceTypes(s: Settings): Int =
        (if (s.mic && hasRecordAudio() && Build.VERSION.SDK_INT >= 30)
            ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        else 0) or (if (s.playback) ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK else 0)

    /** Brings the service to the foreground with the settings' types. */
    fun promote(s: Settings): Boolean {
        val types = if (Build.VERSION.SDK_INT >= 29) serviceTypes(s) else 0
        val microphone =
            when {
                s.mic && s.muted -> R.string.diagnostics_muted
                s.mic -> R.string.diagnostics_on
                else -> R.string.diagnostics_off
            }
        val n =
            notification(
                getString(R.string.notification_connecting),
                microphone,
                if (s.playback) R.string.diagnostics_on else R.string.diagnostics_off,
            )
        return try {
            // Android 14+ checks microphone while-in-use permissions here.
            if (Build.VERSION.SDK_INT >= 29 && types != 0) startForeground(NOTIFICATION, n, types)
            else startForeground(NOTIFICATION, n)
            lastNotification = n
            lastTypes = types
            true
        } catch (e: SecurityException) {
            Log.w(TAG, "startForeground denied types=$types", e)
            false
        }
    }

    /**
     * Re-posts the existing session notification so a rejected second START still satisfies the
     * contract.
     */
    private fun satisfyExistingForegroundContract() {
        val n =
            lastNotification
                ?: notification(
                    getString(R.string.notification_idle),
                    R.string.diagnostics_off,
                    R.string.diagnostics_off,
                )
        runCatching {
                if (Build.VERSION.SDK_INT >= 29 && lastTypes != 0)
                    startForeground(NOTIFICATION, n, lastTypes)
                else startForeground(NOTIFICATION, n)
            }
            .onFailure { Log.w(TAG, "existing foreground contract re-post failed", it) }
    }

    /**
     * startForegroundService set fgRequired: a fresh START that cannot promote still has to satisfy
     * the contract with a permission-safe notification. Only a satisfied contract may tear the
     * service down.
     */
    private fun satisfyFreshStartContractSafely() {
        val n =
            notification(
                getString(R.string.notification_idle),
                R.string.diagnostics_off,
                R.string.diagnostics_off,
            )
        val satisfied =
            try {
                if (Build.VERSION.SDK_INT >= 29)
                    startForeground(
                        NOTIFICATION,
                        n,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
                    )
                else startForeground(NOTIFICATION, n)
                true
            } catch (e: SecurityException) {
                Log.w(TAG, "fallback startForeground denied", e)
                false
            }
        if (!satisfied) {
            releaseLocks()
            foreground = false
            stopSelf()
            return
        }
        foreground = true
        teardownForeground()
    }

    /** Main-thread synchronous teardown: no delayed Runnables, no stuck Idle notification. */
    internal fun teardownForeground() {
        releaseLocks()
        if (!destroying) {
            removeForeground()
            notificationManager()?.cancel(NOTIFICATION)
            stopSelf()
        } else {
            foreground = false
        }
        lastNotification = null
    }

    private fun notificationManager(): NotificationManager? =
        getSystemService(NotificationManager::class.java)

    /** Held for exactly as long as audio flows; releaseLocks() ends it. */
    @SuppressLint("WakelockTimeout")
    fun holdLocks() {
        if (!wake.isHeld) wake.acquire()
        wifiLocks.forEach { if (!it.isHeld) it.acquire() }
    }

    fun releaseLocks() {
        if (::wake.isInitialized && wake.isHeld) wake.release()
        if (::wifiLocks.isInitialized) wifiLocks.forEach { if (it.isHeld) it.release() }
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
        micWanted: Boolean,
        muted: Boolean,
        listeningRunning: Boolean,
        desktop: String,
    ) {
        if (!foreground) return
        this.desktop = desktop
        val microphone =
            when {
                muted && (micWanted || microphoneRunning) -> R.string.diagnostics_muted
                microphoneRunning -> R.string.diagnostics_on
                else -> R.string.diagnostics_off
            }
        // The state leads the title; while the mic is wanted muted, Muted is the state.
        val word =
            if (muted && (micWanted || microphoneRunning) && !listeningRunning)
                getString(R.string.notification_muted)
            else getString(stateText(state))
        val notification =
            notification(
                word,
                microphone,
                if (listeningRunning) R.string.diagnostics_on else R.string.diagnostics_off,
            )
        notificationManager()?.notify(NOTIFICATION, notification)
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
                getString(
                    R.string.notification_text,
                    desktop,
                    getString(microphone),
                    getString(listen),
                )
            )
        if (desktop.isNotEmpty())
            body.setSpan(
                android.text.style.TypefaceSpan("monospace"),
                0,
                desktop.length,
                android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
            )
        val notification =
            builder
                .setSmallIcon(R.drawable.ic_stat_omamic)
                .setColor(0xFFB4BEFE.toInt())
                .setContentTitle(getString(R.string.notification_title, state))
                .setContentText(body)
                .setContentIntent(open)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .addAction(
                    Notification.Action.Builder(
                            android.graphics.drawable.Icon.createWithResource(
                                this@SessionService,
                                R.drawable.ic_x,
                            ),
                            getString(R.string.notification_stop),
                            action(STOP, 1),
                        )
                        .build()
                )
                .apply {
                    if (microphone == R.string.diagnostics_on)
                        addAction(
                            Notification.Action.Builder(
                                    android.graphics.drawable.Icon.createWithResource(
                                        this@SessionService,
                                        R.drawable.ic_mic,
                                    ),
                                    getString(R.string.notification_mute),
                                    action(MUTE, 2),
                                )
                                .build()
                        )
                    if (microphone == R.string.diagnostics_muted)
                        addAction(
                            Notification.Action.Builder(
                                    android.graphics.drawable.Icon.createWithResource(
                                        this@SessionService,
                                        R.drawable.ic_mic,
                                    ),
                                    getString(R.string.notification_unmute),
                                    action(MUTE, 2),
                                )
                                .build()
                        )
                }
                .build()
        lastNotification = notification
        return notification
    }

    companion object {
        internal const val START = "audio.omamic.dx.START"
        internal const val STOP = "audio.omamic.dx.STOP"
        internal const val EXTRA_START_TOKEN = "start_token"
        private const val MUTE = "audio.omamic.dx.MUTE"
        private const val CHANNEL = "session"
        private const val NOTIFICATION = 1
        private const val TAG = "OmamicSvc"
    }
}
