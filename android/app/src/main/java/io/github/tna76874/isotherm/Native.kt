package io.github.tna76874.isotherm

/** The Rust server (libisotherm.so, crate isotherm-android). */
object Native {
    init {
        System.loadLibrary("isotherm")
    }

    /** Starts the server on 127.0.0.1:[port], with the Nextcloud login in [privateDir]; returns the port, 0 if already running, -1 on error. */
    external fun start(dataDir: String, privateDir: String, port: Int): Int
    external fun stop()

    /** Whether the network costs data volume: the Nextcloud waits for WLAN then. */
    external fun setMetered(metered: Boolean)

    /** Hands over a usbdevfs file descriptor of the camera (the server duplicates it). */
    external fun attachUsb(fd: Int): Boolean
    external fun detachUsb()
}
