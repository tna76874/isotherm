package io.github.tna76874.isotherm

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.IntentFilter
import android.content.Intent
import android.content.res.Configuration
import android.hardware.display.DisplayManager
import android.view.Surface
import android.net.Uri
import android.webkit.ValueCallback
import android.graphics.Color
import android.hardware.usb.UsbManager
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.util.Base64
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.webkit.GeolocationPermissions
import android.webkit.JavascriptInterface
import android.webkit.PermissionRequest
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.Toast
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import java.io.File
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread

/** Shows the Isotherm web UI served by [ServerService] on the device itself. */
class MainActivity : Activity() {
    private companion object {
        const val REQUEST_FILE = 4711
    }

    private lateinit var web: WebView
    private lateinit var root: FrameLayout
    private var fullscreenView: View? = null
    private var permissionsView: PermissionsView? = null
    private val main = Handler(Looper.getMainLooper())

    /** WebView requests waiting for an Android permission answer. */
    private var pendingMedia: PermissionRequest? = null
    private var pendingGeo: Pair<String, GeolocationPermissions.Callback>? = null

    /** File picker opened by an <input type="file"> (measurement import). */
    private var pendingFiles: ValueCallback<Array<Uri>>? = null

    /** USB access answered or camera plugged/unplugged: update the start screen. */
    private val usbReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            permissionsView?.refresh()
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        root = FrameLayout(this).apply { setBackgroundColor(Color.parseColor("#171a1f")) }
        web = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#0f1114"))
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.mediaPlaybackRequiresUserGesture = false
            settings.setGeolocationEnabled(true)
            addJavascriptInterface(Bridge(), "IsothermAndroid")
            webViewClient = object : WebViewClient() {
                override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                    // Server still starting: try again shortly.
                    if (request.isForMainFrame) main.postDelayed({ load() }, 500)
                }
            }
            webChromeClient = object : WebChromeClient() {
                override fun onShowCustomView(view: View, callback: CustomViewCallback) {
                    fullscreenView = view
                    root.addView(view, ViewGroup.LayoutParams(-1, -1))
                    setFullscreen(true)
                }

                override fun onHideCustomView() {
                    fullscreenView?.let { root.removeView(it) }
                    fullscreenView = null
                    setFullscreen(false)
                }

                // Phone camera (overlay) and microphone (voice notes) for the web UI
                // (getUserMedia); nothing else is ever granted.
                override fun onPermissionRequest(request: PermissionRequest) {
                    val wanted = mediaResources(request)
                    if (wanted.isEmpty()) {
                        request.deny()
                        return
                    }
                    val missing = wanted.mapNotNull { mediaItem(it) }.filter {
                        Permissions.state(this@MainActivity, it) != Permissions.State.GRANTED
                    }
                    if (missing.isEmpty()) {
                        request.grant(wanted.toTypedArray())
                    } else {
                        pendingMedia?.deny()
                        pendingMedia = request
                        Permissions.request(this@MainActivity, missing.first())
                    }
                }

                override fun onPermissionRequestCanceled(request: PermissionRequest) {
                    if (pendingMedia == request) pendingMedia = null
                }

                // <input type="file">: the system file picker. Any type, since a .tar
                // from the downloads often has no proper MIME type.
                override fun onShowFileChooser(
                    view: WebView,
                    callback: ValueCallback<Array<Uri>>,
                    params: FileChooserParams,
                ): Boolean {
                    pendingFiles?.onReceiveValue(null)
                    pendingFiles = callback
                    val pick = Intent(Intent.ACTION_OPEN_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        .setType("*/*")
                        .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, params.mode == FileChooserParams.MODE_OPEN_MULTIPLE)
                    return try {
                        @Suppress("DEPRECATION")
                        startActivityForResult(pick, REQUEST_FILE)
                        true
                    } catch (e: Exception) {
                        pendingFiles = null
                        callback.onReceiveValue(null)
                        toast("Keine Dateiauswahl verfügbar: ${e.message}")
                        false
                    }
                }

                // GPS for the web UI (navigator.geolocation).
                override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) {
                    if (Permissions.state(this@MainActivity, Permissions.Item.LOCATION) == Permissions.State.GRANTED) {
                        callback.invoke(origin, true, false)
                    } else {
                        pendingGeo?.let { (o, cb) -> cb.invoke(o, false, false) }
                        pendingGeo = origin to callback
                        Permissions.request(this@MainActivity, Permissions.Item.LOCATION)
                    }
                }
            }
        }
        root.addView(web, ViewGroup.LayoutParams(-1, -1))
        setContentView(root)
        fitSystemBars()

        val filter = IntentFilter().apply {
            addAction(ServerService.ACTION_USB_PERMISSION)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
        }
        ContextCompat.registerReceiver(this, usbReceiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        (getSystemService(DISPLAY_SERVICE) as DisplayManager).registerDisplayListener(displayListener, main)

        // First start: ask for everything before the server picks its data folder.
        if (Permissions.setupDone(this)) startServer() else showPermissions()
        main.postDelayed({ load() }, 300)
    }

    private fun startServer() {
        startForegroundService(Intent(this, ServerService::class.java))
    }

    private fun showPermissions() {
        permissionsView?.let { it.refresh(); return }
        val v = PermissionsView(this) {
            Permissions.setSetupDone(this)
            hidePermissions()
            startServer()
        }
        permissionsView = v
        root.addView(v, ViewGroup.LayoutParams(-1, -1))
    }

    private fun hidePermissions() {
        permissionsView?.let { root.removeView(it) }
        permissionsView = null
    }

    override fun onResume() {
        super.onResume()
        // Back from the system settings.
        permissionsView?.refresh()
    }

    override fun onDestroy() {
        unregisterReceiver(usbReceiver)
        (getSystemService(DISPLAY_SERVICE) as DisplayManager).unregisterDisplayListener(displayListener)
        super.onDestroy()
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQUEST_FILE) {
            // Several files come as clip data (parts of an export), one as data.
            val clip = data?.clipData
            val uris = if (clip != null) List(clip.itemCount) { clip.getItemAt(it).uri } else listOfNotNull(data?.data)
            pendingFiles?.onReceiveValue(if (resultCode == RESULT_OK && uris.isNotEmpty()) uris.toTypedArray() else null)
            pendingFiles = null
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        pendingMedia?.let { req ->
            val wanted = mediaResources(req)
            val ok = wanted.mapNotNull { mediaItem(it) }.all { Permissions.state(this, it) == Permissions.State.GRANTED }
            if (ok && wanted.isNotEmpty()) req.grant(wanted.toTypedArray()) else req.deny()
            pendingMedia = null
        }
        pendingGeo?.let { (origin, cb) ->
            cb.invoke(origin, Permissions.state(this, Permissions.Item.LOCATION) == Permissions.State.GRANTED, false)
            pendingGeo = null
        }
        permissionsView?.refresh()
    }

    /** The camera/microphone part of a WebView media request. */
    private fun mediaResources(r: PermissionRequest) = r.resources.filter {
        it == PermissionRequest.RESOURCE_VIDEO_CAPTURE || it == PermissionRequest.RESOURCE_AUDIO_CAPTURE
    }

    private fun mediaItem(resource: String) = when (resource) {
        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> Permissions.Item.CAMERA
        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> Permissions.Item.MICROPHONE
        else -> null
    }

    private fun load() {
        web.loadUrl("http://127.0.0.1:${ServerService.port.takeIf { it > 0 } ?: ServerService.PORT}/")
    }

    /**
     * Android 15 always draws apps under the status and navigation bar (edge to
     * edge); older versions do so with the same setting. The page is moved in by
     * the bars, a display cutout and the keyboard, so no button lies under them.
     * In full screen the bars are hidden and the image fills everything.
     */
    private fun fitSystemBars() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        @Suppress("DEPRECATION")
        if (Build.VERSION.SDK_INT < 35) {
            window.statusBarColor = Color.TRANSPARENT
            window.navigationBarColor = Color.TRANSPARENT
        }
        WindowInsetsControllerCompat(window, root).apply {
            // Light icons on the dark app.
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val types = WindowInsetsCompat.Type.systemBars() or
                WindowInsetsCompat.Type.displayCutout() or
                WindowInsetsCompat.Type.ime()
            val i = insets.getInsets(types)
            if (fullscreenView == null) v.setPadding(i.left, i.top, i.right, i.bottom) else v.setPadding(0, 0, 0, 0)
            WindowInsetsCompat.CONSUMED
        }
    }

    private fun setFullscreen(on: Boolean) {
        val c = WindowInsetsControllerCompat(window, root)
        if (on) {
            c.hide(WindowInsetsCompat.Type.systemBars())
            c.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        } else {
            c.show(WindowInsetsCompat.Type.systemBars())
        }
        ViewCompat.requestApplyInsets(root)
    }

    private fun rotationDegrees(): Int {
        @Suppress("DEPRECATION")
        val r = if (Build.VERSION.SDK_INT >= 30) display?.rotation else windowManager.defaultDisplay.rotation
        return when (r) {
            Surface.ROTATION_90 -> 90
            Surface.ROTATION_180 -> 180
            Surface.ROTATION_270 -> 270
            else -> 0
        }
    }

    private fun notifyRotation() {
        web.evaluateJavascript("window.dispatchEvent(new Event('isotherm-rotation'))", null)
    }

    // The app turns itself (configChanges), so the page learns of it from here:
    // the WebView's own screen.orientation does not always follow.
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        notifyRotation()
    }

    /** Also 180° turns, which change no configuration. */
    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayChanged(displayId: Int) = notifyRotation()
        override fun onDisplayAdded(displayId: Int) {}
        override fun onDisplayRemoved(displayId: Int) {}
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Camera plugged in while the app is open.
        if (intent.action == UsbManager.ACTION_USB_DEVICE_ATTACHED) {
            permissionsView?.refresh()
            if (Permissions.setupDone(this)) startServer()
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        when {
            permissionsView != null && Permissions.setupDone(this) -> hidePermissions()
            fullscreenView != null -> web.webChromeClient?.onHideCustomView()
            web.canGoBack() -> web.goBack()
            else -> moveTaskToBack(true) // keep running; quit from the notification
        }
    }

    /** Saving files from the web UI (blob downloads do not work in a WebView). */
    inner class Bridge {
        /** Opens the permission screen (e.g. from the "no camera" hint). */
        @JavascriptInterface
        fun openPermissions() {
            main.post { showPermissions() }
        }

        /** How the screen is turned, degrees like screen.orientation.angle (0, 90, 180, 270). */
        @JavascriptInterface
        fun screenRotation(): Int = rotationDegrees()

        /** Starts the measurement's sound track; "" or an error ("permission": asked for it). */
        @JavascriptInterface
        fun audioStart(sessionId: String, startMs: Long): String {
            val s = ServerService.instance ?: return "Dienst läuft nicht"
            val r = s.startAudio(sessionId, startMs)
            if (r == "permission") main.post { Permissions.request(this@MainActivity, Permissions.Item.MICROPHONE) }
            return r
        }

        /** Stops the sound track: JSON with file, start and length, or "". */
        @JavascriptInterface
        fun audioStop(): String = ServerService.instance?.stopAudio() ?: ""

        /** Records all phone sensors into the session folder; "" or an error. */
        @JavascriptInterface
        fun sensorsStart(sessionId: String): String = ServerService.instance?.startSensors(sessionId) ?: "Dienst läuft nicht"

        /** Ends the sensor recording (files complete). */
        @JavascriptInterface
        fun sensorsStop() {
            ServerService.instance?.stopSensors()
        }

        /** The running sound track as JSON, or "". */
        @JavascriptInterface
        fun audioState(): String = ServerService.instance?.audioState() ?: ""

        /** Permission states as JSON: {"usb":"granted|missing|no_device", "camera":…, …}. */
        @JavascriptInterface
        fun permissions(): String = Permissions.json(this@MainActivity)

        /** Copies an error report to the clipboard (the WebView clipboard API is unreliable). */
        @JavascriptInterface
        fun copyText(label: String, text: String) {
            main.post {
                val cm = getSystemService(CLIPBOARD_SERVICE) as ClipboardManager
                cm.setPrimaryClip(ClipData.newPlainText(label, text))
                // Android 13+ shows its own confirmation.
                if (Build.VERSION.SDK_INT < 33) Toast.makeText(this@MainActivity, "Kopiert", Toast.LENGTH_SHORT).show()
            }
        }

        @JavascriptInterface
        fun saveFile(name: String, mime: String, base64: String) {
            thread {
                val result = runCatching {
                    store(name, mime) { out -> out.write(Base64.decode(base64, Base64.DEFAULT)) }
                }
                toast(result.fold({ "Gespeichert in Downloads: $name" }, { "Speichern fehlgeschlagen: ${it.message}" }))
            }
        }

        /**
         * Downloads files of the built-in server one after another: [list] is a
         * JSON array of {url, name, bytes?}. Stops at the first that fails.
         * Returns "" or why it did not start; how far it is: [downloadState].
         */
        @JavascriptInterface
        fun download(list: String): String {
            val files = org.json.JSONArray(list).let { a -> List(a.length()) { a.getJSONObject(it) } }
                .map { Triple(it.getString("url"), it.getString("name"), it.optLong("bytes", -1)) }
            if (files.isEmpty() || files.any { !it.first.startsWith("http://127.0.0.1:") }) return "Ungültige Adresse"
            synchronized(saving) {
                if (saving.active) return "Es wird gerade schon gespeichert."
                saving.reset(files.sumOf { maxOf(it.third, 0L) })
            }
            toast(if (files.size == 1) "Lade ${files[0].second} …" else "Lade ${files.size} Teile …")
            thread {
                val result = runCatching {
                    for ((url, name, _) in files) {
                        synchronized(saving) { saving.current = name }
                        val conn = URL(url).openConnection() as HttpURLConnection
                        // A stalled server is noticed instead of waiting forever.
                        conn.connectTimeout = 15_000
                        conn.readTimeout = 60_000
                        if (conn.responseCode != 200) {
                            val text = conn.errorStream?.use { it.readBytes().decodeToString() } ?: ""
                            error(runCatching { org.json.JSONObject(text).getString("error") }.getOrDefault("HTTP ${conn.responseCode}"))
                        }
                        val size = conn.contentLengthLong
                        conn.inputStream.use { input: InputStream ->
                            store(name, conn.contentType ?: "application/octet-stream") { out ->
                                val buf = ByteArray(1 shl 16)
                                var n = 0L
                                while (true) {
                                    if (saving.cancel) error("abgebrochen")
                                    val r = input.read(buf)
                                    if (r < 0) break
                                    out.write(buf, 0, r)
                                    n += r
                                    synchronized(saving) { saving.done += r }
                                }
                                if (size >= 0 && n != size) error("abgebrochen")
                            }
                        }
                        synchronized(saving) { saving.files.add(name) }
                    }
                }
                synchronized(saving) {
                    saving.active = false
                    saving.error = result.exceptionOrNull()?.let { "${saving.current}: ${it.message}" }
                    saving.current = ""
                }
                val what = if (files.size == 1) files[0].second else "${files.size} Teile"
                toast(result.fold({ "Gespeichert in Downloads/Isotherm: $what" }, { "Download fehlgeschlagen: ${it.message}" }))
            }
            return ""
        }

        /** How far [download] is, as JSON (see save.ts, SaveProgress). */
        @JavascriptInterface
        fun downloadState(): String = synchronized(saving) {
            org.json.JSONObject()
                .put("active", saving.active)
                .put("done", saving.done)
                .put("total", saving.total)
                .put("current", saving.current)
                .put("files", org.json.JSONArray(saving.files))
                .put("error", saving.error ?: org.json.JSONObject.NULL)
                .put("dir", "Downloads/Isotherm")
                .toString()
        }

        @JavascriptInterface
        fun downloadCancel() {
            saving.cancel = true
        }

        /** Opens a web page in the browser (logging in to the Nextcloud). */
        @JavascriptInterface
        fun openUrl(url: String) {
            if (!url.startsWith("https://")) return
            main.post {
                runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
                    .onFailure { toast("Kein Browser gefunden") }
            }
        }
    }

    /** State of the download of the web UI; one at a time. */
    private class Saving {
        @Volatile var active = false
        @Volatile var cancel = false
        var done = 0L
        var total = 0L
        var current = ""
        val files = mutableListOf<String>()
        var error: String? = null

        fun reset(total: Long) {
            active = true
            cancel = false
            done = 0
            this.total = total
            current = ""
            files.clear()
            error = null
        }
    }

    private val saving = Saving()

    private fun store(name: String, mime: String, write: (java.io.OutputStream) -> Unit) {
        if (Build.VERSION.SDK_INT >= 29) {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, name)
                put(MediaStore.Downloads.MIME_TYPE, mime)
                put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Isotherm")
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: error("MediaStore")
            try {
                contentResolver.openOutputStream(uri)!!.use(write)
                contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
            } catch (e: Throwable) {
                // No half files that look finished.
                runCatching { contentResolver.delete(uri, null, null) }
                throw e
            }
        } else {
            val dir = File(getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), "Isotherm").apply { mkdirs() }
            val file = File(dir, name)
            try {
                file.outputStream().use(write)
            } catch (e: Throwable) {
                file.delete()
                throw e
            }
        }
    }

    private fun toast(text: String) = main.post { Toast.makeText(this, text, Toast.LENGTH_LONG).show() }
}
