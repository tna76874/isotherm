//! JNI entry points for the Android app (`io.github.tna76874.isotherm.Native`).
//!
//! The app runs the same server as the desktop version on 127.0.0.1 and shows
//! it in a WebView. The camera is read over USB: the app asks the user for
//! access and hands the usbdevfs file descriptor to [`attachUsb`].

#![cfg(target_os = "android")]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Mutex;

use isotherm_server::capture::{usb_attach, usb_detach};
use isotherm_server::ui::Ui;
use isotherm_server::{bind, serve, Options, Source};
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use tokio::sync::oneshot;

static STOP: Mutex<Option<oneshot::Sender<()>>> = Mutex::new(None);

mod logcat {
    use std::ffi::CString;
    use std::io::{self, Write};

    #[link(name = "log")]
    extern "C" {
        fn __android_log_write(
            prio: i32,
            tag: *const std::ffi::c_char,
            text: *const std::ffi::c_char,
        ) -> i32;
    }

    pub struct Logcat;

    impl Write for Logcat {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let text = String::from_utf8_lossy(buf);
            let text = CString::new(text.trim_end().replace('\0', "")).unwrap_or_default();
            unsafe { __android_log_write(4, c"isotherm".as_ptr(), text.as_ptr()) };
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

fn string(env: &mut JNIEnv, s: &JString) -> Option<String> {
    env.get_string(s).ok().map(Into::into)
}

/// Starts the server; returns the port, or -1 on error. Calling it again
/// while it runs returns 0.
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_isotherm_Native_start(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    private_dir: JString,
    port: jint,
) -> jint {
    let _ = tracing_subscriber::fmt()
        .with_writer(|| isotherm_server::logbuf::Tee(logcat::Logcat))
        .with_ansi(false)
        .without_time()
        .with_env_filter("info")
        .try_init();
    let mut stop = STOP.lock().unwrap();
    if stop.is_some() {
        return 0;
    }
    let Some(data) = string(&mut env, &data_dir) else {
        return -1;
    };
    let private = string(&mut env, &private_dir).map(PathBuf::from);
    let addr = SocketAddr::from(([127, 0, 0, 1], port as u16));

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!("runtime: {e}");
            return -1;
        }
    };
    let listener = match rt.block_on(bind(addr)) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("{e}");
            return -1;
        }
    };
    let bound = listener
        .local_addr()
        .map(|a| a.port() as jint)
        .unwrap_or(-1);
    let (tx, rx) = oneshot::channel();
    *stop = Some(tx);
    std::thread::Builder::new()
        .name("isotherm-server".into())
        .spawn(move || {
            let opts = Options {
                source: Source::UsbFd,
                listen: addr,
                web: None,
                ui: Ui::App,
                data: PathBuf::from(data),
                private,
                save_dir: None,
            };
            if let Err(e) = rt.block_on(serve(opts, listener, async {
                let _ = rx.await;
            })) {
                tracing::error!("server stopped: {e}");
            }
            *STOP.lock().unwrap() = None;
        })
        .map(|_| bound)
        .unwrap_or(-1)
}

/// Stops the server (closing a running recording cleanly).
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_isotherm_Native_stop(_env: JNIEnv, _class: JClass) {
    if let Some(tx) = STOP.lock().unwrap().take() {
        let _ = tx.send(());
    }
}

/// Hands over the camera's file descriptor (from `UsbDeviceConnection.getFileDescriptor()`).
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_isotherm_Native_attachUsb(
    _env: JNIEnv,
    _class: JClass,
    fd: jint,
) -> jboolean {
    match usb_attach(fd) {
        Ok(()) => JNI_TRUE,
        Err(e) => {
            tracing::error!("attach USB: {e}");
            JNI_FALSE
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_isotherm_Native_detachUsb(
    _env: JNIEnv,
    _class: JClass,
) {
    usb_detach();
}

/// The network changed: does it cost data volume (mobile data)?
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_isotherm_Native_setMetered(
    _env: JNIEnv,
    _class: JClass,
    metered: jboolean,
) {
    isotherm_server::nextcloud::set_metered(metered != JNI_FALSE);
}
