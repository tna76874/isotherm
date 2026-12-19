package io.github.tna76874.isotherm

import android.content.Context
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedWriter
import java.io.File

/**
 * Records every sensor the phone has into the session folder while a
 * measurement runs (in the service, so it goes on with the screen off):
 *
 *  - motion.csv   time_ms,sensor,v0,v1,v2,v3,v4,accuracy (one row per reading)
 *  - sensors.json what the phone has: name, vendor, range, resolution, units
 *
 * Same format as the web page writes on other devices (motion.svelte.ts);
 * the server turns it into frames.csv when the measurement ends.
 */
class SensorLogger(context: Context) : SensorEventListener {
    private val manager = context.getSystemService(Context.SENSOR_SERVICE) as SensorManager
    private var thread: HandlerThread? = null
    private var out: BufferedWriter? = null
    /** Wall clock (ms) minus sensor clock (elapsedRealtime, ms). */
    private var offset = 0.0
    private var lastFlush = 0L
    private val lastRow = HashMap<Int, Long>()

    private class Kind(val name: String, val unit: String, val axes: String, val periodUs: Int)

    private fun kind(s: Sensor): Kind = when (s.type) {
        Sensor.TYPE_ACCELEROMETER -> Kind("accelerometer", "m/s²", "x,y,z (device axes, includes gravity)", FAST)
        Sensor.TYPE_LINEAR_ACCELERATION -> Kind("linear_acceleration", "m/s²", "x,y,z (device axes, without gravity)", FAST)
        Sensor.TYPE_GRAVITY -> Kind("gravity", "m/s²", "x,y,z (device axes)", FAST)
        Sensor.TYPE_GYROSCOPE -> Kind("gyroscope", "rad/s", "x,y,z (device axes, counter-clockwise positive)", FAST)
        Sensor.TYPE_MAGNETIC_FIELD -> Kind("magnetometer", "µT", "x,y,z (device axes)", MEDIUM)
        Sensor.TYPE_ROTATION_VECTOR -> Kind("rotation_vector", "1", "x,y,z,w quaternion device→earth (x east, y north, z up), v4 heading accuracy rad", FAST)
        Sensor.TYPE_GAME_ROTATION_VECTOR -> Kind("game_rotation_vector", "1", "x,y,z,w quaternion, like rotation_vector without compass (heading drifts)", FAST)
        Sensor.TYPE_GEOMAGNETIC_ROTATION_VECTOR -> Kind("geomagnetic_rotation_vector", "1", "x,y,z,w quaternion, from compass and accelerometer only", MEDIUM)
        Sensor.TYPE_PRESSURE -> Kind("pressure", "hPa", "air pressure (relative height: about −0.12 hPa per metre up)", SLOW)
        Sensor.TYPE_LIGHT -> Kind("light", "lx", "ambient light at the front of the phone", SLOW)
        Sensor.TYPE_PROXIMITY -> Kind("proximity", "cm", "distance at the front (often only near/far)", SLOW)
        Sensor.TYPE_AMBIENT_TEMPERATURE -> Kind("ambient_temperature", "°C", "air temperature", SLOW)
        Sensor.TYPE_RELATIVE_HUMIDITY -> Kind("relative_humidity", "%", "relative humidity", SLOW)
        Sensor.TYPE_STEP_COUNTER -> Kind("step_counter", "steps", "steps since the phone started", SLOW)
        Sensor.TYPE_STEP_DETECTOR -> Kind("step_detector", "1", "one row per step", SLOW)
        Sensor.TYPE_SIGNIFICANT_MOTION -> Kind("significant_motion", "1", "phone started moving noticeably", SLOW)
        else -> Kind(
            s.stringType.substringAfterLast('.').ifEmpty { "type_${s.type}" }.replace(Regex("[^a-z0-9_]"), "_"),
            "", "values as the sensor gives them", MEDIUM,
        )
    }

    private val kinds = HashMap<Int, Kind>()

    @Synchronized
    fun start(dir: File) {
        stop()
        // One sensor per type: the phone's default one (not the wake-up copies).
        val sensors = manager.getSensorList(Sensor.TYPE_ALL)
            .map { it.type }.distinct()
            .mapNotNull { manager.getDefaultSensor(it) ?: manager.getSensorList(it).firstOrNull() }
            .filter { it.type != Sensor.TYPE_SIGNIFICANT_MOTION && it.reportingMode != Sensor.REPORTING_MODE_ONE_SHOT }
        offset = System.currentTimeMillis() - SystemClock.elapsedRealtimeNanos() / 1e6
        val file = File(dir, "motion.csv")
        val fresh = !file.exists() || file.length() == 0L
        // Appends: started again for the same measurement, nothing is lost.
        val w = java.io.FileWriter(file, true).buffered()
        if (fresh) w.write("time_ms,sensor,v0,v1,v2,v3,v4,accuracy\n")
        out = w
        lastRow.clear()
        writeInventory(dir, sensors)
        val t = HandlerThread("sensors").apply { start() }
        thread = t
        val handler = Handler(t.looper)
        for (s in sensors) {
            val k = kind(s)
            kinds[s.type] = k
            manager.registerListener(this, s, k.periodUs, 1_000_000, handler)
        }
        Log.i("isotherm", "sensor log: ${sensors.size} sensors → $file")
    }

    @Synchronized
    fun stop() {
        manager.unregisterListener(this)
        thread?.quitSafely()
        thread = null
        runCatching { out?.flush(); out?.close() }
        out = null
    }

    @Synchronized
    override fun onSensorChanged(e: SensorEvent) {
        val w = out ?: return
        val k = kinds[e.sensor.type] ?: return
        val ms = (offset + e.timestamp / 1e6).toLong()
        // Some phones deliver faster than asked: at most one row per period.
        val min = k.periodUs / 1000 / 2
        val prev = lastRow[e.sensor.type]
        if (prev != null && ms - prev < min && e.sensor.reportingMode == Sensor.REPORTING_MODE_CONTINUOUS) return
        lastRow[e.sensor.type] = ms
        val sb = StringBuilder(64).append(ms).append(',').append(k.name)
        for (i in 0 until 5) {
            sb.append(',')
            if (i < e.values.size) sb.append(fmt(e.values[i]))
        }
        sb.append(',').append(e.accuracy).append('\n')
        try {
            w.write(sb.toString())
            val now = SystemClock.elapsedRealtime()
            if (now - lastFlush > 1000) {
                w.flush()
                lastFlush = now
            }
        } catch (ex: Exception) {
            Log.w("isotherm", "sensor log: $ex")
            stop()
        }
    }

    override fun onAccuracyChanged(sensor: Sensor, accuracy: Int) {}

    private fun fmt(v: Float): String {
        val s = "%.5g".format(java.util.Locale.ROOT, v)
        return if ('e' in s) s else s.trimEnd('0').trimEnd('.')
    }

    private fun writeInventory(dir: File, sensors: List<Sensor>) {
        val list = JSONArray()
        for (s in sensors) {
            val k = kind(s)
            list.put(JSONObject().apply {
                put("sensor", k.name)
                put("unit", k.unit)
                put("values", k.axes)
                put("name", s.name)
                put("vendor", s.vendor)
                put("android_type", s.stringType)
                put("max_range", s.maximumRange.toDouble())
                put("resolution", s.resolution.toDouble())
                put("power_ma", s.power.toDouble())
                put("period_ms", k.periodUs / 1000)
            })
        }
        val j = JSONObject().apply {
            put("source", "android")
            put("device", "${Build.MANUFACTURER} ${Build.MODEL}")
            put("android", Build.VERSION.RELEASE)
            put("axes", "Device axes: x to the right, y to the top, z out of the screen (towards the viewer), with the phone held upright. The back camera looks along −z.")
            put("sensors", list)
        }
        File(dir, "sensors.json").writeText(j.toString(2))
    }

    companion object {
        /** Sampling periods (µs): motion 50 Hz, compass 20 Hz, the rest 5 Hz. */
        const val FAST = 20_000
        const val MEDIUM = 50_000
        const val SLOW = 200_000
    }
}
