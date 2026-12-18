package io.github.tna76874.isotherm

/** The Rust server (libisotherm.so, crate isotherm-android). */
object Native {
    init {
        System.loadLibrary("isotherm")
    }

    /** Starts the server on 127.0.0.1:[port]; returns the port, 0 if already running, -1 on error. */
    external fun start(dataDir: String, port: Int): Int
    external fun stop()

    /** Hands over a usbdevfs file descriptor of the camera (the server duplicates it). */
    external fun attachUsb(fd: Int): Boolean
    external fun detachUsb()
}
