//! Windows: reads the thermal camera through Media Foundation.
//!
//! The camera is a standard UVC webcam to Windows, so no extra driver is
//! needed. It offers YUY2 at 256×384: the upper half is the visible image, the
//! lower half carries the raw temperatures in the same bytes. The source reader
//! is set to exactly that native format, so Windows passes the bytes through
//! without converting (a conversion would destroy the temperature data).

use std::time::Duration;

use windows::core::{GUID, PWSTR};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

use isotherm_core::{ThermalFrame, UVC_HEIGHT, WIDTH};

use crate::capture::{Counter, Shared, Status};

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

struct Cam {
    name: String,
    link: String,
    reader: IMFSourceReader,
}

/// Finds and opens the camera: by name if [filter] is given, else the
/// 0bda:5830 device, else any camera offering YUY2 256×384.
fn open(filter: Option<&str>) -> Result<Cam, String> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1).map_err(|e| format!("MFCreateAttributes: {e}"))?;
        let attrs = attrs.ok_or("MFCreateAttributes")?;
        attrs
            .SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)
            .map_err(|e| e.to_string())?;
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut list, &mut count).map_err(|e| format!("list cameras: {e}"))?;
        let devices: Vec<IMFActivate> = (0..count as usize)
            .filter_map(|i| (*list.add(i)).take())
            .collect();
        if !list.is_null() {
            CoTaskMemFree(Some(list as *const _));
        }
        if devices.is_empty() {
            return Err("keine Kamera gefunden".into());
        }

        let mut seen = Vec::new();
        // Preferred order: the matching name / USB id first.
        let mut order: Vec<(usize, String, String)> = devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                (
                    i,
                    string(d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
                    string(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK),
                )
            })
            .collect();
        order.sort_by_key(|(_, name, link)| match filter {
            Some(f) => !name.to_lowercase().contains(&f.to_lowercase()),
            None => !link.to_lowercase().contains("vid_0bda&pid_5830"),
        });
        for (i, name, link) in order {
            if let Some(f) = filter {
                if !name.to_lowercase().contains(&f.to_lowercase()) {
                    seen.push(name);
                    continue;
                }
            }
            match open_device(&devices[i]) {
                Ok(reader) => return Ok(Cam { name, link, reader }),
                Err(e) => seen.push(format!("{name}: {e}")),
            }
        }
        Err(format!("keine passende Kamera (YUY2 {WIDTH}×{UVC_HEIGHT}): {}", seen.join("; ")))
    }
}

unsafe fn string(a: &IMFActivate, key: &GUID) -> String {
    let mut p = PWSTR::null();
    let mut len = 0u32;
    if a.GetAllocatedString(key, &mut p, &mut len).is_err() || p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

/// Opens the device and selects its native YUY2 256×384 format.
unsafe fn open_device(a: &IMFActivate) -> Result<IMFSourceReader, String> {
    let source: IMFMediaSource = a.ActivateObject().map_err(|e| format!("activate: {e}"))?;
    let reader = MFCreateSourceReaderFromMediaSource(&source, None).map_err(|e| format!("source reader: {e}"))?;
    let mut i = 0;
    while let Ok(mt) = reader.GetNativeMediaType(STREAM, i) {
        i += 1;
        let Ok(sub) = mt.GetGUID(&MF_MT_SUBTYPE) else { continue };
        let Ok(size) = mt.GetUINT64(&MF_MT_FRAME_SIZE) else { continue };
        let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
        if sub == MFVideoFormat_YUY2 && w == WIDTH && h == UVC_HEIGHT {
            reader
                .SetCurrentMediaType(STREAM, None, &mt)
                .map_err(|e| format!("set format: {e}"))?;
            return Ok(reader);
        }
    }
    Err(format!("kein YUY2 {WIDTH}×{UVC_HEIGHT} ({i} Formate)"))
}

/// One frame as raw YUY2 bytes, or None on a gap in the stream.
unsafe fn read(reader: &IMFSourceReader, buf: &mut Vec<u8>) -> Result<bool, String> {
    let mut flags = 0u32;
    let mut sample: Option<IMFSample> = None;
    reader
        .ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))
        .map_err(|e| format!("read: {e}"))?;
    if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
        return Err("stream error".into());
    }
    if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
        return Err("camera stopped".into());
    }
    let Some(sample) = sample else { return Ok(false) };
    let mb = sample.ConvertToContiguousBuffer().map_err(|e| format!("buffer: {e}"))?;
    let mut p: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    mb.Lock(&mut p, None, Some(&mut len)).map_err(|e| format!("lock: {e}"))?;
    buf.clear();
    buf.extend_from_slice(std::slice::from_raw_parts(p, len as usize));
    let _ = mb.Unlock();
    Ok(true)
}

/// Capture loop: opens the camera, streams, reconnects after errors.
pub fn run(filter: Option<String>, shared: &Shared) {
    unsafe {
        if let Err(e) = CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
            tracing::warn!("CoInitializeEx: {e}");
        }
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            shared.set_status(|s| s.error = Some(format!("Media Foundation: {e}")));
            return;
        }
    }
    let mut counter = Counter::new();
    let mut last_error = String::new();
    let mut buf = Vec::new();
    loop {
        let cam = match open(filter.as_deref()) {
            Ok(c) => c,
            Err(e) => {
                if e != last_error {
                    tracing::warn!("camera not available: {e}");
                    last_error = e.clone();
                }
                shared.set_status(|s| {
                    *s = Status {
                        frames: s.frames,
                        error: Some(e),
                        ..Default::default()
                    }
                });
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        last_error.clear();
        tracing::info!("streaming from {} ({})", cam.name, cam.link);
        shared.set_status(|s| {
            s.connected = true;
            s.device = Some(cam.link.clone());
            s.card = Some(cam.name.clone());
            s.bus = Some("Media Foundation".into());
            s.usb = crate::cameras::UsbInfo::from_windows_link(&cam.link);
            s.kind = Some(crate::cameras::Kind::Uvc256);
            s.error = None;
        });
        let err = loop {
            match unsafe { read(&cam.reader, &mut buf) } {
                Ok(true) => match ThermalFrame::from_uvc(&buf) {
                    Ok(frame) => {
                        counter.publish(shared, &frame);
                    }
                    Err(e) => tracing::debug!("skipping frame: {e}"),
                },
                Ok(false) => {}
                Err(e) => break e,
            }
        };
        tracing::warn!("camera stream ended: {err}");
        drop(cam);
        shared.set_status(|s| {
            *s = Status {
                frames: s.frames,
                error: Some(err),
                ..Default::default()
            }
        });
        std::thread::sleep(Duration::from_secs(1));
    }
}
