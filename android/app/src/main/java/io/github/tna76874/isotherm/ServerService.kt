package io.github.tna76874.isotherm

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.media.MediaRecorder
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.content.ContextCompat
import java.io.File

/**
 * Keeps the server and the camera connection alive, also with the screen off,
 * so a running recording is not interrupted.
 */
class ServerService : Service() {
    companion object {
        const val PORT = 8080
        const val VID = 0x0bda
        const val PID = 0x5830
        /** FLIR ONE: vendor interfaces, read by the server over the same descriptor. */
        const val FLIR_VID = 0x09cb
        const val FLIR_PID = 0x1996
        const val ACTION_QUIT = "io.github.tna76874.isotherm.QUIT"
        const val ACTION_USB_PERMISSION = "io.github.tna76874.isotherm.USB_PERMISSION"
        private const val CHANNEL = "server"
        private const val TAG = "isotherm"

        @Volatile
        var port: Int = 0
            private set

        /** Folder the running server stores measurements in. */
        @Volatile
        var storageDir: String? = null
            private set

        fun isCamera(d: UsbDevice?) = d != null &&
            ((d.vendorId == VID && d.productId == PID) || (d.vendorId == FLIR_VID && d.productId == FLIR_PID))

        /** The running service (same process as the activity), for the sound track. */
        @Volatile
        var instance: ServerService? = null
            private set
    }

    // --- all sensors of the phone during a measurement ----------------------------

    private var sensorLog: SensorLogger? = null

    /** Starts writing motion.csv / sensors.json into the session folder; "" or an error. */
    @Synchronized
    fun startSensors(sessionId: String): String {
        val base = storageDir ?: return "Kein Speicherort"
        val dir = File(base, "sessions/$sessionId")
        if (sessionId.contains('/') || !dir.isDirectory) return "Messung $sessionId nicht gefunden"
        return try {
            (sensorLog ?: SensorLogger(this).also { sensorLog = it }).start(dir)
            ""
        } catch (e: Exception) {
            "Sensoren: ${e.message ?: e.javaClass.simpleName}"
        }
    }

    @Synchronized
    fun stopSensors() {
        sensorLog?.stop()
    }

    // --- sound track of a measurement ----------------------------------------------
    // Recorded here rather than in the web view, so it goes on with the screen off.

    private var audio: MediaRecorder? = null
    private var audioSession = ""
    private var audioStart = 0L
    private var audioName = ""

    /**
     * Starts recording into the session folder as voice-<startMs>.ogg (or .aac
     * before Android 10): both are streams, so an abrupt end keeps what was
     * recorded. Returns "" or an error.
     */
    @Synchronized
    fun startAudio(sessionId: String, startMs: Long): String {
        if (audio != null) return ""
        if (!Permissions.granted(this, android.Manifest.permission.RECORD_AUDIO)) return "permission"
        val base = storageDir ?: return "Kein Speicherort"
        val dir = File(base, "sessions/$sessionId")
        if (sessionId.contains('/') || !dir.isDirectory) return "Messung $sessionId nicht gefunden"
        val ogg = Build.VERSION.SDK_INT >= 29
        val name = "voice-$startMs.${if (ogg) "ogg" else "aac"}"
        @Suppress("DEPRECATION")
        val r = if (Build.VERSION.SDK_INT >= 31) MediaRecorder(this) else MediaRecorder()
        return try {
            r.setAudioSource(MediaRecorder.AudioSource.MIC)
            if (ogg) {
                r.setOutputFormat(MediaRecorder.OutputFormat.OGG)
                r.setAudioEncoder(MediaRecorder.AudioEncoder.OPUS)
                r.setAudioEncodingBitRate(32_000)
            } else {
                r.setOutputFormat(MediaRecorder.OutputFormat.AAC_ADTS)
                r.setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
                r.setAudioEncodingBitRate(64_000)
            }
            r.setAudioChannels(1)
            r.setAudioSamplingRate(if (ogg) 48_000 else 44_100)
            r.setOutputFile(File(dir, name).absolutePath)
            r.prepare()
            foreground(microphone = true)
            r.start()
            audio = r
            audioSession = sessionId
            audioStart = startMs
            audioName = name
            Log.i(TAG, "sound track $name")
            ""
        } catch (e: Exception) {
            r.release()
            foreground(microphone = false)
            "Mikrofon: ${e.message ?: e.javaClass.simpleName}"
        }
    }

    /** Stops the sound track: {"session","file","start_ms","duration_ms"} or "" when none ran. */
    @Synchronized
    fun stopAudio(): String {
        val r = audio ?: return ""
        audio = null
        val duration = System.currentTimeMillis() - audioStart
        runCatching { r.stop() }.onFailure { Log.w(TAG, "stopping sound track: $it") }
        r.release()
        foreground(microphone = false)
        return org.json.JSONObject()
            .put("session", audioSession)
            .put("file", audioName)
            .put("start_ms", audioStart)
            .put("duration_ms", duration)
            .toString()
    }

    /** The running track as JSON (after the page was reloaded), or "". */
    @Synchronized
    fun audioState(): String =
        if (audio == null) "" else org.json.JSONObject()
            .put("session", audioSession)
            .put("file", audioName)
            .put("start_ms", audioStart)
            .toString()

    /** Foreground service; with the microphone type while recording sound (Android 11+). */
    private fun foreground(microphone: Boolean) {
        val n = notification()
        when {
            Build.VERSION.SDK_INT >= 34 -> startForeground(
                1, n,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE or
                    (if (microphone) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0),
            )
            Build.VERSION.SDK_INT >= 30 && microphone ->
                startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
            else -> startForeground(1, n)
        }
    }

    // --- network: the Nextcloud is synchronised over WLAN only, unless the user allows more ---

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) =
            Native.setMetered(!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
        // Until the next network is known.
        override fun onLost(network: Network) = Native.setMetered(true)
    }

    private fun watchNetwork() {
        // Mobile data until Android says otherwise: nothing is used up by mistake.
        Native.setMetered(true)
        runCatching { getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(networkCallback) }
            .onFailure { Log.w(TAG, "network state: $it") }
    }

    private var connection: UsbDeviceConnection? = null
    private var wakeLock: PowerManager.WakeLock? = null

    private val usbReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val device: UsbDevice? = if (Build.VERSION.SDK_INT >= 33) {
                intent.getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
            } else {
                @Suppress("DEPRECATION") intent.getParcelableExtra(UsbManager.EXTRA_DEVICE)
            }
            when (intent.action) {
                UsbManager.ACTION_USB_DEVICE_ATTACHED -> if (isCamera(device)) connect()
                UsbManager.ACTION_USB_DEVICE_DETACHED -> if (isCamera(device)) disconnect()
                ACTION_USB_PERMISSION -> if (intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)) connect()
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        instance = this
        val data = chooseDataDir()
        val p = Native.start(data.absolutePath, filesDir.absolutePath, PORT)
        port = if (p > 0) p else PORT
        storageDir = data.absolutePath
        Log.i(TAG, "server on port $port, data in $data")

        watchNetwork()
        val filter = IntentFilter().apply {
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
            addAction(ACTION_USB_PERMISSION)
        }
        ContextCompat.registerReceiver(this, usbReceiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        wakeLock = (getSystemService(POWER_SERVICE) as PowerManager)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "isotherm:server")
            .apply { acquire() }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_QUIT) {
            stopSelf()
            return START_NOT_STICKY
        }
        foreground(microphone = audio != null)
        connect()
        return START_STICKY
    }

    /**
     * Documents/Isotherm when the app may write there (moving what was recorded in the
     * app folder before), else the app folder.
     */
    private fun chooseDataDir(): File {
        val appDir = (getExternalFilesDir(null) ?: filesDir).resolve("data")
        if (Permissions.filesGranted(this)) {
            val shared = Permissions.publicDataDir()
            if (shared.isDirectory || shared.mkdirs()) {
                runCatching { migrate(appDir, shared) }.onFailure { Log.w(TAG, "moving data: $it") }
                return shared
            }
            Log.w(TAG, "cannot create $shared")
        }
        return appDir.apply { mkdirs() }
    }

    private fun migrate(from: File, to: File) {
        for (f in from.listFiles().orEmpty()) {
            val target = File(to, f.name)
            if (target.exists()) continue
            if (!f.renameTo(target)) {
                f.copyRecursively(target)
                f.deleteRecursively()
            }
        }
    }

    /** Opens the camera if it is plugged in, asking for access when needed. */
    fun connect() {
        if (connection != null) return
        val usb = getSystemService(USB_SERVICE) as UsbManager
        val device = usb.deviceList.values.firstOrNull { isCamera(it) } ?: return
        if (!usb.hasPermission(device)) {
            val intent = Intent(ACTION_USB_PERMISSION).setPackage(packageName)
            val flags = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
            usb.requestPermission(device, PendingIntent.getBroadcast(this, 0, intent, flags))
            return
        }
        val c = usb.openDevice(device) ?: return
        if (Native.attachUsb(c.fileDescriptor)) {
            connection = c
            Log.i(TAG, "camera connected")
        } else {
            c.close()
        }
    }

    private fun disconnect() {
        Native.detachUsb()
        connection?.close()
        connection = null
        Log.i(TAG, "camera disconnected")
    }

    private fun notification(): Notification {
        val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.channel_name), NotificationManager.IMPORTANCE_LOW)
        )
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        val quit = PendingIntent.getService(
            this, 1, Intent(this, ServerService::class.java).setAction(ACTION_QUIT), PendingIntent.FLAG_IMMUTABLE
        )
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(getString(R.string.app_name))
            .setContentText(getString(R.string.notification_text))
            .setContentIntent(open)
            .addAction(Notification.Action.Builder(null, getString(R.string.action_quit), quit).build())
            .setOngoing(true)
            .build()
    }

    override fun onDestroy() {
        stopAudio()
        stopSensors()
        instance = null
        unregisterReceiver(usbReceiver)
        runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(networkCallback) }
        disconnect()
        // Ends a running recording cleanly (session.json gets its end time).
        Native.stop()
        wakeLock?.release()
        super.onDestroy()
        // The native server cannot be restarted in the same process.
        android.os.Process.killProcess(android.os.Process.myPid())
    }
}
