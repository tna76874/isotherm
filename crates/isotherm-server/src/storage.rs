//! Space on the disk: how much is left, for how long that lasts, and ending a
//! measurement in time, so it is complete instead of cut off.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::capture::{now_ms, Shared};
use crate::session;

/// Kept free: the end of a measurement still writes frames.csv and the camera
/// index, and sound and sensors run on until the page notices.
const RESERVE: u64 = 500_000_000;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Storage {
    /// The running measurement can go on for this long (s).
    pub remaining_s: Option<u64>,
    /// The last measurement that had to be ended, until the next one starts.
    pub stopped: Option<Stopped>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Stopped {
    pub id: String,
    pub time_ms: u64,
    pub reason: String,
}

/// What has to stay free on a disk of `total` bytes (less on small ones).
pub fn reserve(total: u64) -> u64 {
    RESERVE.min(total / 20)
}

/// Free and total bytes on the file system holding `path`.
#[cfg(windows)]
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let dir = if path.exists() { path.to_path_buf() } else { std::path::PathBuf::from(".") };
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        GetDiskFreeSpaceExW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut free), Some(&mut total), None).ok()?;
    }
    Some((free, total))
}

/// Free and total bytes on the file system holding `path`.
#[cfg(unix)]
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let bs = st.f_frsize as u64;
    Some((st.f_bavail as u64 * bs, st.f_blocks as u64 * bs))
}

/// Looks after the running measurement until the server ends.
pub async fn watch(s: Shared) {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let s = s.clone();
        let _ = tokio::task::spawn_blocking(move || check(&s, disk_space(&s.data_dir))).await;
    }
}

fn check(s: &Shared, disk: Option<(u64, u64)>) {
    let running = s.pipeline.lock().unwrap().recorder.as_ref().map(|r| {
        let error = r.counters.lock().unwrap().error.clone();
        (r.meta.id.clone(), r.dir.clone(), r.meta.started_ms, error)
    });
    let Some((id, dir, started, error)) = running else {
        s.storage.lock().unwrap().remaining_s = None;
        return;
    };
    let left = disk.map(|(free, total)| free.saturating_sub(reserve(total)));
    let seconds = now_ms().saturating_sub(started) / 1000;
    let rate = session::dir_size(&dir) / seconds.max(1);
    s.storage.lock().unwrap().remaining_s = left.filter(|_| seconds >= 5 && rate > 0).map(|l| l / rate);

    let reason = match (error, left) {
        (Some(e), _) => format!("Die Messung wurde beendet, weil sich nichts mehr speichern ließ: {e}"),
        (_, Some(0)) => "Der Speicher ist fast voll. Die Messung wurde beendet und ist vollständig gespeichert.".into(),
        _ => return,
    };
    let rec = {
        let mut p = s.pipeline.lock().unwrap();
        // Not one that was started in the meantime.
        if p.recorder.as_ref().is_none_or(|r| r.meta.id != id) {
            return;
        }
        p.recorder.take()
    };
    tracing::warn!("ending session {id}: {reason}");
    if let Some(Err(e)) = rec.map(|r| r.stop(now_ms())) {
        tracing::error!("ending session {id}: {e}");
    }
    *s.storage.lock().unwrap() = Storage { remaining_s: None, stopped: Some(Stopped { id, time_ms: now_ms(), reason }) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use isotherm_core::synth;

    #[test]
    fn ends_a_measurement_before_the_disk_is_full() {
        let data = std::env::temp_dir().join(format!("isotherm-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let s = Shared::new(data.clone());
        let mut rec = session::Recorder::start(&data, "x", "", 1, Default::default(), (isotherm_core::WIDTH, isotherm_core::HEIGHT), now_ms() - 10_000, None).unwrap();
        for i in 0..50 {
            rec.push(&synth::frame(i as f32), i, now_ms());
        }
        let id = rec.meta.id.clone();
        s.pipeline.lock().unwrap().recorder = Some(rec);
        std::thread::sleep(Duration::from_millis(300));
        let gb = 1_000_000_000;
        check(&s, Some((100 * gb, 200 * gb)));
        assert!(s.storage.lock().unwrap().remaining_s.unwrap() > 1000);
        assert!(s.pipeline.lock().unwrap().recorder.is_some());
        check(&s, Some((gb / 4, 200 * gb)));
        assert!(s.pipeline.lock().unwrap().recorder.is_none());
        assert_eq!(s.storage.lock().unwrap().stopped.as_ref().unwrap().id, id);
        let meta = session::read_meta(&session::session_dir(&data, &id).unwrap()).unwrap();
        assert!(meta.ended_ms.is_some() && meta.frames == 50);
        std::fs::remove_dir_all(&data).unwrap();
    }
}
