package io.github.tna76874.isotherm

import android.app.Activity
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.util.TypedValue
import android.view.Gravity
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/** Start screen listing every permission with its state and a button to grant it. */
class PermissionsView(
    private val activity: Activity,
    private val onDone: () -> Unit,
) : ScrollView(activity) {
    private val list = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
    private val bg = Color.parseColor("#0f1114")
    private val card = Color.parseColor("#1a1d22")
    private val accent = Color.parseColor("#f08a24")
    private val ok = Color.parseColor("#4caf6a")
    private val muted = Color.parseColor("#9aa3ad")

    init {
        setBackgroundColor(bg)
        isFillViewport = true
        isClickable = true // keep touches away from the WebView below
        list.setPadding(dp(20), dp(28), dp(20), dp(28))
        addView(list)
        refresh()
    }

    private fun dp(v: Int) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v.toFloat(), resources.displayMetrics).toInt()

    private fun text(s: String, size: Float, color: Int = Color.WHITE, bold: Boolean = false) = TextView(activity).apply {
        text = s
        setTextColor(color)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
        if (bold) typeface = Typeface.DEFAULT_BOLD
    }

    private fun button(label: String, filled: Boolean, onClick: () -> Unit) = Button(activity).apply {
        text = label
        isAllCaps = false
        setTextColor(if (filled) Color.BLACK else accent)
        background = GradientDrawable().apply {
            cornerRadius = dp(8).toFloat()
            if (filled) setColor(accent) else setStroke(dp(1), accent)
        }
        setPadding(dp(16), 0, dp(16), 0)
        setOnClickListener { onClick() }
    }

    /** Rebuilds the list; called after every answer and when returning from the settings. */
    fun refresh() {
        list.removeAllViews()
        list.addView(text("Freigaben", 24f, bold = true))
        list.addView(text("Isotherm braucht diese Zugriffe. Alles lässt sich später über „Freigaben“ ändern.", 14f, muted).apply {
            setPadding(0, dp(6), 0, dp(16))
        })

        for (item in Permissions.items) {
            val state = Permissions.state(activity, item)
            val row = LinearLayout(activity).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(16), dp(14), dp(16), dp(14))
                background = GradientDrawable().apply { cornerRadius = dp(10).toFloat(); setColor(card) }
            }
            val head = LinearLayout(activity).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            head.addView(text(item.title, 17f, bold = true), LinearLayout.LayoutParams(0, -2, 1f))
            val (label, color) = when (state) {
                Permissions.State.GRANTED -> "✓ erteilt" to ok
                Permissions.State.MISSING -> "fehlt" to accent
                Permissions.State.NO_DEVICE -> "nicht angesteckt" to muted
            }
            head.addView(text(label, 14f, color, bold = true))
            row.addView(head)
            row.addView(text(item.text, 14f, muted).apply { setPadding(0, dp(4), 0, 0) })

            hint(item, state)?.let { row.addView(text(it, 13f, muted).apply { setPadding(0, dp(6), 0, 0) }) }

            if (state == Permissions.State.MISSING) {
                row.addView(
                    button("Freigeben", filled = false) { Permissions.request(activity, item) },
                    LinearLayout.LayoutParams(-2, dp(42)).apply { topMargin = dp(10) },
                )
            }
            list.addView(row, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(10) })
        }

        val buttons = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, 0)
        }
        buttons.addView(
            button("App-Einstellungen", filled = false) { Permissions.openAppSettings(activity) },
            LinearLayout.LayoutParams(0, dp(48), 1f).apply { marginEnd = dp(10) },
        )
        buttons.addView(button("Weiter", filled = true) { onDone() }, LinearLayout.LayoutParams(0, dp(48), 1f))
        list.addView(buttons)
    }

    private fun hint(item: Permissions.Item, state: Permissions.State): String? = when {
        item == Permissions.Item.USB && state == Permissions.State.NO_DEVICE -> {
            val other = Permissions.usbDevices(activity)
            "Kamera per USB-C anstecken. Bei manchen Handys muss dafür „OTG“ in den Einstellungen eingeschaltet sein." +
                if (other.isEmpty()) "\nGerade ist kein USB-Gerät erkannt." else "\nErkannt: ${other.joinToString()}"
        }
        item == Permissions.Item.USB && state == Permissions.State.MISSING ->
            "Im Dialog „Immer für dieses Gerät“ ankreuzen, dann fragt Android nicht erneut."
        item == Permissions.Item.FILES && state == Permissions.State.GRANTED &&
            ServerService.storageDir != null && ServerService.storageDir != Permissions.publicDataDir().absolutePath ->
            "Gilt ab dem nächsten Start der App (Benachrichtigung → Beenden, dann neu öffnen)."
        item == Permissions.Item.FILES && state == Permissions.State.MISSING ->
            "Ohne diese Freigabe bleiben die Messungen im App-Ordner (Android/data)."
        else -> null
    }
}
