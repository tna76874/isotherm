package io.github.tna76874.isotherm

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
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
import android.webkit.JavascriptInterface
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.Toast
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
    private lateinit var web: WebView
    private lateinit var root: FrameLayout
    private var fullscreenView: View? = null
    private val main = Handler(Looper.getMainLooper())

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        if (Build.VERSION.SDK_INT >= 33 &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
        }
        startForegroundService(Intent(this, ServerService::class.java))

        root = FrameLayout(this)
        web = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#0f1114"))
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.mediaPlaybackRequiresUserGesture = false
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
            }
        }
        root.addView(web, ViewGroup.LayoutParams(-1, -1))
        setContentView(root)
        main.postDelayed({ load() }, 300)
    }

    private fun load() {
        web.loadUrl("http://127.0.0.1:${ServerService.port.takeIf { it > 0 } ?: ServerService.PORT}/")
    }

    private fun setFullscreen(on: Boolean) {
        WindowCompat.setDecorFitsSystemWindows(window, !on)
        val c = WindowInsetsControllerCompat(window, root)
        if (on) {
            c.hide(WindowInsetsCompat.Type.systemBars())
            c.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        } else {
            c.show(WindowInsetsCompat.Type.systemBars())
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Camera plugged in while the app is open.
        if (intent.action == UsbManager.ACTION_USB_DEVICE_ATTACHED) {
            startForegroundService(Intent(this, ServerService::class.java))
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        when {
            fullscreenView != null -> web.webChromeClient?.onHideCustomView()
            web.canGoBack() -> web.goBack()
            else -> moveTaskToBack(true) // keep running; quit from the notification
        }
    }

    /** Saving files from the web UI (blob downloads do not work in a WebView). */
    inner class Bridge {
        @JavascriptInterface
        fun saveFile(name: String, mime: String, base64: String) {
            thread {
                val result = runCatching {
                    store(name, mime) { out -> out.write(Base64.decode(base64, Base64.DEFAULT)) }
                }
                toast(result.fold({ "Gespeichert in Downloads: $name" }, { "Speichern fehlgeschlagen: ${it.message}" }))
            }
        }

        @JavascriptInterface
        fun download(url: String, name: String) {
            if (!url.startsWith("http://127.0.0.1:")) return
            toast("Lade $name …")
            thread {
                val result = runCatching {
                    val conn = URL(url).openConnection() as HttpURLConnection
                    conn.inputStream.use { input: InputStream ->
                        store(name, conn.contentType ?: "application/octet-stream") { out -> input.copyTo(out, 1 shl 16) }
                    }
                }
                toast(result.fold({ "Gespeichert in Downloads: $name" }, { "Download fehlgeschlagen: ${it.message}" }))
            }
        }
    }

    private fun store(name: String, mime: String, write: (java.io.OutputStream) -> Unit) {
        if (Build.VERSION.SDK_INT >= 29) {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, name)
                put(MediaStore.Downloads.MIME_TYPE, mime)
                put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Isotherm")
            }
            val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: error("MediaStore")
            contentResolver.openOutputStream(uri)!!.use(write)
        } else {
            val dir = File(getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), "Isotherm").apply { mkdirs() }
            File(dir, name).outputStream().use(write)
        }
    }

    private fun toast(text: String) = main.post { Toast.makeText(this, text, Toast.LENGTH_LONG).show() }
}
