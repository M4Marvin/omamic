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

class SessionService : Service() {
    private var controllerOverride: SessionController? = null
    private val controller
        get() = controllerOverride ?: application.sessionController()

    private lateinit var audio: AudioManager
    private lateinit var wake: PowerManager.WakeLock

    private lateinit var wifiLocks: List<WifiManager.WifiLock>
    private var foreground = false
    private var destroying = false
    private var lastNotification: Notification? = null
    private var lastTypes: Int = 0

    private data class NotificationKey(
        val state: ServiceState,
        val microphoneRunning: Boolean,
        val micWanted: Boolean,
        val muted: Boolean,
        val listeningRunning: Boolean,
        val desktop: String,
    )

    private var lastNotificationKey: NotificationKey? = null
    internal var postedNotifications: Int = 0
        private set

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
        lastNotificationKey = null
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

            if (Build.VERSION.SDK_INT >= 29 && types != 0) startForeground(NOTIFICATION, n, types)
            else startForeground(NOTIFICATION, n)
            lastNotification = n
            lastTypes = types
            lastNotificationKey = null
            true
        } catch (e: SecurityException) {
            Log.w(TAG, "startForeground denied types=$types", e)
            false
        }
    }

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
        lastNotificationKey = null
    }

    private fun notificationManager(): NotificationManager? =
        getSystemService(NotificationManager::class.java)

    @SuppressLint("WakelockTimeout")
    fun holdLocks() {
        if (!wake.isHeld) wake.acquire()
        wifiLocks.forEach { if (!it.isHeld) it.acquire() }
    }

    fun releaseLocks() {
        if (::wake.isInitialized && wake.isHeld) wake.release()
        if (::wifiLocks.isInitialized) wifiLocks.forEach { if (it.isHeld) it.release() }
    }

    @SuppressLint("ObsoleteSdkInt")
    fun removeForeground() {
        if (Build.VERSION.SDK_INT >= 24) stopForeground(STOP_FOREGROUND_REMOVE)
        else @Suppress("DEPRECATION") stopForeground(true)
        foreground = false
    }

    internal fun notify(
        state: ServiceState,
        microphoneRunning: Boolean,
        micWanted: Boolean,
        muted: Boolean,
        listeningRunning: Boolean,
        desktop: String,
    ) {
        if (!foreground) return
        // Meter and RTT telemetry arrive many times per second. Only real state
        // changes may post a notification update, or Android sheds the channel.
        val key =
            NotificationKey(
                state = state,
                microphoneRunning = microphoneRunning,
                micWanted = micWanted,
                muted = muted,
                listeningRunning = listeningRunning,
                desktop = desktop,
            )
        if (key == lastNotificationKey) return
        this.desktop = desktop
        val microphone =
            when {
                muted && (micWanted || microphoneRunning) -> R.string.diagnostics_muted
                microphoneRunning -> R.string.diagnostics_on
                else -> R.string.diagnostics_off
            }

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
        lastNotificationKey = key
        postedNotifications++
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
        val builder =
            if (Build.VERSION.SDK_INT >= 26) Notification.Builder(this, CHANNEL)
            else @Suppress("DEPRECATION") Notification.Builder(this)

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
                .setContentTitle(getString(R.string.notification_title, state))
                .setContentText(body)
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
