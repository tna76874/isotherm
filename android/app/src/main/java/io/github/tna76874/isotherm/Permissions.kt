package io.github.tna76874.isotherm

import android.Manifest
import android.app.Activity
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.hardware.usb.UsbManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import java.io.File

/** What the app may use, and how to ask for each of it. */
object Permissions {
    const val REQUEST_CODE = 42
    private const val PREFS = "permissions"

    enum class State { GRANTED, MISSING, NO_DEVICE }

    enum class Item(val title: String, val text: String) {
        USB(
            "USB-Wärmebildkamera",
            "Zugriff auf die angesteckte Wärmebildkamera.",
        ),
        CAMERA(
            "Kamera des Handys",
            "Für das Kamerabild, über das das Wärmebild gelegt wird.",
        ),
        MICROPHONE(
            "Mikrofon",
            "Für Sprachnotizen während einer Messung (Diktiergerät).",
        ),
        LOCATION(
            "Standort (GPS)",
            "Damit Messungen und Bilder einen Ort bekommen.",
        ),
        FILES(
            "Dateien",
            "Messungen in Dokumente/Isotherm speichern: im Dateimanager sichtbar und bleiben bei einer Deinstallation erhalten.",
        ),
        NOTIFICATIONS(
            "Benachrichtigungen",
            "Zeigt an, dass die Aufnahme im Hintergrund läuft, und bietet Beenden an.",
        ),
    }

    val items: List<Item>
        get() = Item.entries.filter { it != Item.NOTIFICATIONS || Build.VERSION.SDK_INT >= 33 }

    private fun runtime(item: Item): Array<String> = when (item) {
        Item.CAMERA -> arrayOf(Manifest.permission.CAMERA)
        Item.MICROPHONE -> arrayOf(Manifest.permission.RECORD_AUDIO)
        Item.LOCATION -> arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)
        Item.NOTIFICATIONS -> if (Build.VERSION.SDK_INT >= 33) arrayOf(Manifest.permission.POST_NOTIFICATIONS) else emptyArray()
        Item.FILES -> if (Build.VERSION.SDK_INT < 30) arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE) else emptyArray()
        Item.USB -> emptyArray()
    }

    fun granted(ctx: Context, p: String) = ctx.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED

    fun state(ctx: Context, item: Item): State = when (item) {
        Item.USB -> {
            val usb = ctx.getSystemService(Context.USB_SERVICE) as UsbManager
            val cam = usb.deviceList.values.firstOrNull { ServerService.isCamera(it) }
            when {
                cam == null -> State.NO_DEVICE
                usb.hasPermission(cam) -> State.GRANTED
                else -> State.MISSING
            }
        }
        Item.FILES -> if (filesGranted(ctx)) State.GRANTED else State.MISSING
        Item.LOCATION -> if (granted(ctx, Manifest.permission.ACCESS_FINE_LOCATION) ||
            granted(ctx, Manifest.permission.ACCESS_COARSE_LOCATION)
        ) State.GRANTED else State.MISSING
        else -> if (runtime(item).all { granted(ctx, it) }) State.GRANTED else State.MISSING
    }

    fun filesGranted(ctx: Context): Boolean =
        if (Build.VERSION.SDK_INT >= 30) Environment.isExternalStorageManager()
        else granted(ctx, Manifest.permission.WRITE_EXTERNAL_STORAGE)

    /** Shared folder for measurements, when the app may write there. */
    fun publicDataDir(): File =
        File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS), "Isotherm")

    /** USB devices that are plugged in, for the hint when the camera is not found. */
    fun usbDevices(ctx: Context): List<String> {
        val usb = ctx.getSystemService(Context.USB_SERVICE) as UsbManager
        return usb.deviceList.values.map {
            "%04x:%04x %s".format(it.vendorId, it.productId, it.productName ?: "").trim()
        }
    }

    /** Asks for [item]: a system dialog, or the settings page when Android will not show one any more. */
    fun request(activity: Activity, item: Item) {
        when (item) {
            Item.USB -> {
                val usb = activity.getSystemService(Context.USB_SERVICE) as UsbManager
                val device = usb.deviceList.values.firstOrNull { ServerService.isCamera(it) } ?: return
                val intent = Intent(ServerService.ACTION_USB_PERMISSION).setPackage(activity.packageName)
                val flags = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
                usb.requestPermission(device, PendingIntent.getBroadcast(activity, 0, intent, flags))
            }
            Item.FILES -> if (Build.VERSION.SDK_INT >= 30) {
                val pkg = Uri.parse("package:${activity.packageName}")
                try {
                    activity.startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, pkg))
                } catch (_: ActivityNotFoundException) {
                    activity.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
                }
            } else {
                askRuntime(activity, item)
            }
            else -> askRuntime(activity, item)
        }
    }

    private fun askRuntime(activity: Activity, item: Item) {
        val perms = runtime(item)
        if (perms.isEmpty()) return
        val prefs = activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val askedBefore = prefs.getBoolean("asked_${item.name}", false)
        // After "deny" (twice), Android answers requestPermissions without a dialog: the
        // only way left is the app's settings page.
        val blocked = askedBefore && perms.none { activity.shouldShowRequestPermissionRationale(it) }
        if (blocked) {
            openAppSettings(activity)
        } else {
            prefs.edit().putBoolean("asked_${item.name}", true).apply()
            activity.requestPermissions(perms, REQUEST_CODE)
        }
    }

    fun openAppSettings(activity: Activity) {
        activity.startActivity(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${activity.packageName}"))
        )
    }

    /** Whether the start screen was confirmed once; afterwards it only opens on request. */
    fun setupDone(ctx: Context) = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean("setup_done", false)

    fun setSetupDone(ctx: Context) =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean("setup_done", true).apply()

    /** States as JSON for the web UI. */
    fun json(ctx: Context): String = items.joinToString(",", "{", "}") {
        "\"${it.name.lowercase()}\":\"${state(ctx, it).name.lowercase()}\""
    }
}
