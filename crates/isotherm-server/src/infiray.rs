//! What an InfiRay/InfiSense thermal module (TOPDON TC001, InfiRay P2 Pro: USB
//! 0bda:5830) says about itself and its measuring settings: firmware, part
//! and serial number, gain (measuring range), and the parameters it may
//! correct temperatures with (emissivity, reflected and air temperature,
//! transmission, distance). Stored with each measurement (`camera.module` in
//! session.json), so it can be shown later what the camera was set to.
//!
//! **Only reading.** Isotherm never changes a setting of the camera: there is
//! no function here that sends a SET command.
//!
//! The protocol is not documented by the manufacturer. It was taken from the
//! manufacturer's own library: `libircmd.so` (x86_64) in
//! `libusbirsdk_1.3.7_23051019_standard.aar` of the InfiSense SDK in the
//! TOPDON repository "Thermal", read as disassembly (functions
//! `check_access_done`, `getPropTPDParams`, `…_get_1device_1info`,
//! `…_cur_1vtemp_1get`, `…_shutter_1vtemp_1get`,
//! `…_get_1prop_1auto_1shutter_1params`), the parameter numbers from the
//! enums of its `classes.jar`. It agrees with P2Pro-Viewer by LeoDJ (MIT,
//! `P2Pro/P2Pro_cmd.py`, from a USB trace). See docs/kameras.md.

use std::io;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

/// Vendor request, host to device, recipient interface (as the InfiRay app).
const OUT: u8 = 0x41;
/// Vendor request, device to host.
const IN: u8 = 0xc1;
const REQ_OUT: u8 = 0x45;
const REQ_IN: u8 = 0x44;
const VALUE: u16 = 0x78;

/// Register: status of the last command. As `check_access_done` of the SDK:
/// bit 0 busy; bits 0 and 1 clear: done; bit 1 with any of bits 2..7: error;
/// bit 1 alone: not yet.
const REG_STATUS: u16 = 0x200;
/// Registers for a "standard" command (8 bytes) and its answer.
const REG_CMD: u16 = 0x1d00;
const REG_DATA: u16 = 0x1d08;
/// Registers for a "long" command (2 × 8 bytes) and its answer.
const REG_LONG_CMD: u16 = 0x9d00;
const REG_LONG_RESULT: u16 = 0x1d10;

/// Command codes (GET; a SET would have 0x4000 added: never sent here).
const CMD_GET_DEVICE_INFO: u16 = 0x8405;
const CMD_PROP_TPD_PARAMS: u16 = 0x8514;
const CMD_PROP_AUTO_SHUTTER: u16 = 0x8214;
const CMD_CUR_VTEMP: u16 = 0x8b0d;
const CMD_SHUTTER_VTEMP: u16 = 0x840c;
/// All codes this module may send: none of them sets anything.
pub const READ_COMMANDS: [u16; 5] = [CMD_GET_DEVICE_INFO, CMD_PROP_TPD_PARAMS, CMD_PROP_AUTO_SHUTTER, CMD_CUR_VTEMP, CMD_SHUTTER_VTEMP];

/// What the device info commands return, with the length of the answer: the
/// table at 0x107f8 of `libircmd.so`, names from `CommonParams.DeviceInfoType`
/// (IR_INFO: "获取固件版本号", the firmware version). Type 8 (sensor id) has
/// length 0 there, so it cannot be read over USB.
pub const DEVICE_INFO: [(&str, u32, usize); 8] = [
    ("chip_id", 0, 8),
    ("fw_compile_date", 1, 8),
    ("dev_qualification", 2, 8),
    ("ir_info", 3, 26),
    ("project_info", 4, 4),
    ("fw_build_version", 5, 50),
    ("part_number", 6, 48),
    ("serial_number", 7, 16),
];

/// Automatic shutter (flat-field correction) settings worth keeping, numbers
/// from `CommonParams.PropAutoShutterParameter`, units from the SDK doc.
pub const SHUTTER: [(&str, u16, &str); 4] = [
    ("auto", 0, "0 aus, 1 an"),
    ("min_interval", 1, "s"),
    ("max_interval", 2, "s"),
    ("any_interval", 6, "s"),
];

/// The measuring parameters (`TPD_PROP_*`, SDK and P2Pro-Viewer agree on the
/// numbers).
pub const TPD: [(&str, u16); 6] = [
    ("distance", 0),
    ("reflected_temperature", 1),
    ("air_temperature", 2),
    ("emissivity", 3),
    ("transmission", 4),
    ("gain", 5),
];

/// The USB device: vendor control requests.
pub trait Link {
    fn send(&mut self, index: u16, data: &[u8]) -> io::Result<()>;
    fn recv(&mut self, index: u16, len: usize) -> io::Result<Vec<u8>>;
}

/// How long one command may take.
const TIMEOUT: Duration = Duration::from_millis(500);

fn wait_ready(l: &mut dyn Link) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let s = l.recv(REG_STATUS, 1)?;
        let b = *s.first().ok_or_else(|| io::Error::other("no status"))?;
        if b & 1 == 0 {
            if b & 2 == 0 {
                return Ok(());
            }
            if b & 0xfc != 0 {
                return Err(io::Error::other(format!("camera status {b:#04x}")));
            }
        }
        if start.elapsed() > TIMEOUT {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "camera stays busy"));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The 8 bytes of a standard read command: code (LE), parameter (LE), length (BE).
pub fn standard_read_cmd(cmd: u16, param: u32, len: u16) -> [u8; 8] {
    let mut d = [0u8; 8];
    d[0..2].copy_from_slice(&cmd.to_le_bytes());
    d[2..6].copy_from_slice(&param.to_le_bytes());
    d[6..8].copy_from_slice(&len.to_be_bytes());
    d
}

/// The two 8-byte halves of a long read command: code (LE), p1 (BE u16), p2
/// (BE u32); then p3 (BE u32), answer length (BE u32).
pub fn long_read_cmd(cmd: u16, p1: u16, len: u32) -> ([u8; 8], [u8; 8]) {
    let mut a = [0u8; 8];
    a[0..2].copy_from_slice(&cmd.to_le_bytes());
    a[2..4].copy_from_slice(&p1.to_be_bytes());
    let mut b = [0u8; 8];
    b[4..8].copy_from_slice(&len.to_be_bytes());
    (a, b)
}

pub fn device_info(l: &mut dyn Link, which: u32, len: usize) -> io::Result<Vec<u8>> {
    l.send(REG_CMD, &standard_read_cmd(CMD_GET_DEVICE_INFO, which, len as u16))?;
    wait_ready(l)?;
    l.recv(REG_DATA, len)
}

/// A 2-byte value of a standard read command, big-endian (as the SDK).
pub fn standard_u16(l: &mut dyn Link, cmd: u16) -> io::Result<u16> {
    l.send(REG_CMD, &standard_read_cmd(cmd, 0, 2))?;
    wait_ready(l)?;
    match l.recv(REG_DATA, 2)?[..] {
        [hi, lo] => Ok(u16::from_be_bytes([hi, lo])),
        _ => Err(io::Error::other("short answer")),
    }
}

pub fn tpd_param(l: &mut dyn Link, param: u16) -> io::Result<u16> {
    long_u16(l, CMD_PROP_TPD_PARAMS, param)
}

/// A 2-byte value of a long read command (property pages), big-endian.
pub fn long_u16(l: &mut dyn Link, cmd: u16, param: u16) -> io::Result<u16> {
    let (a, b) = long_read_cmd(cmd, param, 2);
    l.send(REG_LONG_CMD, &a)?;
    l.send(REG_DATA, &b)?;
    wait_ready(l)?;
    let r = l.recv(REG_LONG_RESULT, 2)?;
    match r[..] {
        [hi, lo] => Ok(u16::from_be_bytes([hi, lo])),
        _ => Err(io::Error::other("short answer")),
    }
}

/// Bytes as text when they are text (ending in NULs), always also as hex.
fn bytes_value(b: &[u8]) -> Value {
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let end = b.iter().rposition(|&x| x != 0).map_or(0, |i| i + 1);
    let text = &b[..end];
    if !text.is_empty() && text.iter().all(|&c| (0x20..0x7f).contains(&c)) {
        json!({ "text": String::from_utf8_lossy(text).trim(), "hex": hex })
    } else {
        json!({ "hex": hex })
    }
}

/// A parameter with its meaning. Units as in the SDK documentation
/// (`CommonParams.PropTPDParams`); P2Pro-Viewer gives 1/127 for emissivity
/// and transmission and 1/163.835 m for the distance – the raw value is kept.
fn tpd_value(name: &str, raw: u16) -> Value {
    let r = raw as f64;
    let round = |v: f64, d: i32| (v * 10f64.powi(d)).round() / 10f64.powi(d);
    match name {
        "gain" => json!({ "raw": raw, "value": match raw { 1 => "high", 0 => "low", _ => "?" },
            "meaning": "Verstärkung: high = kleiner Messbereich (bis 150 °C), low = großer Messbereich" }),
        "emissivity" | "transmission" => json!({ "raw": raw, "value": round(r / 128.0, 3), "unit": "1 (raw/128)" }),
        "reflected_temperature" | "air_temperature" => json!({ "raw": raw, "value": round(r - 273.15, 2), "unit": "°C (raw in K)" }),
        "distance" => json!({ "raw": raw, "value": round(r / 128.0, 2), "unit": "m (raw/128)" }),
        _ => json!({ "raw": raw }),
    }
}

/// Reads everything there is; what fails is listed under `errors`. Stops
/// after the first command when the camera does not answer at all.
pub fn read(l: &mut dyn Link) -> Value {
    let mut info = Map::new();
    let mut settings = Map::new();
    let mut errors = Vec::new();
    for (i, (name, which, len)) in DEVICE_INFO.iter().enumerate() {
        match device_info(l, *which, *len) {
            Ok(b) => {
                info.insert(name.to_string(), bytes_value(&b));
            }
            Err(e) => {
                errors.push(format!("{name}: {e}"));
                if i == 0 {
                    // Does not speak this protocol (or not now): no more waiting.
                    return finish(info, settings, errors);
                }
            }
        }
    }
    for (name, param) in TPD {
        match tpd_param(l, param) {
            Ok(v) => {
                settings.insert(name.to_string(), tpd_value(name, v));
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    let mut shutter = Map::new();
    for (name, param, unit) in SHUTTER {
        match long_u16(l, CMD_PROP_AUTO_SHUTTER, param) {
            Ok(v) => {
                shutter.insert(name.to_string(), json!({ "raw": v, "unit": unit }));
            }
            Err(e) => errors.push(format!("shutter.{name}: {e}")),
        }
    }
    settings.insert("shutter".into(), Value::Object(shutter));
    // Temperatures of the sensor (FPA) and the shutter: unit not documented,
    // raw values only.
    for (name, cmd) in [("sensor_vtemp", CMD_CUR_VTEMP), ("shutter_vtemp", CMD_SHUTTER_VTEMP)] {
        match standard_u16(l, cmd) {
            Ok(v) => {
                info.insert(name.to_string(), json!({ "raw": v, "unit": "undokumentiert" }));
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    finish(info, settings, errors)
}

fn finish(info: Map<String, Value>, settings: Map<String, Value>, errors: Vec<String>) -> Value {
    json!({
        "protocol": "InfiRay/InfiSense-Steuerbefehle, nur lesend (aus libircmd.so des Hersteller-SDK, übereinstimmend mit P2Pro-Viewer)",
        "read_at": crate::session::local_time(crate::capture::now_ms()),
        "info": info,
        "settings": settings,
        "note": "Die Parameter gelten je Verstärkung. Ab Firmware 3.05 korrigiert das Modul laut SDK nicht mehr selbst für Entfernung und Umgebung; dann sind sie nur gespeichert, nicht angewandt. Siehe docs/kameras.md.",
        "errors": errors,
    })
}

/// usbdevfs: a file descriptor of /dev/bus/usb/… (Linux, Android).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub struct Usbfs(pub std::os::fd::RawFd);

#[cfg(any(target_os = "linux", target_os = "android"))]
impl Usbfs {
    fn control(&mut self, request_type: u8, request: u8, index: u16, data: &mut [u8]) -> io::Result<usize> {
        let mut c = crate::uvc::CtrlTransfer {
            request_type,
            request,
            value: VALUE,
            index,
            length: data.len() as u16,
            timeout: 500,
            data: data.as_mut_ptr() as *mut _,
        };
        let n = unsafe { libc::ioctl(self.0, crate::uvc::USBDEVFS_CONTROL as _, &mut c as *mut crate::uvc::CtrlTransfer) };
        if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(n as usize)
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl Link for Usbfs {
    fn send(&mut self, index: u16, data: &[u8]) -> io::Result<()> {
        let mut d = data.to_vec();
        self.control(OUT, REQ_OUT, index, &mut d).map(|_| ())
    }
    fn recv(&mut self, index: u16, len: usize) -> io::Result<Vec<u8>> {
        let mut d = vec![0u8; len];
        let n = self.control(IN, REQ_IN, index, &mut d)?;
        d.truncate(n);
        Ok(d)
    }
}

/// Reads the module behind a usbdevfs descriptor, if it is one (0bda:5830).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn read_fd(fd: std::os::fd::RawFd, usb: Option<&crate::cameras::UsbInfo>) -> Option<Value> {
    let id = usb?.id();
    if id != (crate::cameras::TC001_VID, crate::cameras::TC001_PID) {
        return None;
    }
    let v = read(&mut Usbfs(fd));
    tracing::info!("camera module: {v}");
    Some(v)
}

/// Desktop Linux with V4L2: the same camera's node under /dev/bus/usb (needs
/// the udev rule of the installation).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn read_v4l2(usb: Option<&crate::cameras::UsbInfo>) -> Option<Value> {
    use std::os::fd::AsRawFd;
    let id = usb?.id();
    if id != (crate::cameras::TC001_VID, crate::cameras::TC001_PID) {
        return None;
    }
    let path = crate::uvc::find_device(id.0, id.1)?;
    match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
        Ok(f) => read_fd(f.as_raw_fd(), usb),
        Err(e) => Some(json!({ "errors": [format!("{}: {e} (udev-Regel installiert?)", path.display())] })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_encoded_as_p2pro_viewer_does() {
        // _standard_cmd_read(0x8405, 7, 16): pack("<H") + pack(">IH", byteswap(7), 16)
        assert_eq!(standard_read_cmd(0x8405, 7, 16), [0x05, 0x84, 7, 0, 0, 0, 0, 16]);
        // _long_cmd_read(0x8514, 3): pack("<H") + pack(">HI", 3, 0); pack(">II", 0, 2)
        let (a, b) = long_read_cmd(0x8514, 3, 2);
        assert_eq!(a, [0x14, 0x85, 0, 3, 0, 0, 0, 0]);
        assert_eq!(b, [0, 0, 0, 0, 0, 0, 0, 2]);
        // libircmd.so, …_cur_1vtemp_1get: WORD 0x8b0d, DWORD 0, WORD 0x0200 (bytes 00 02)
        assert_eq!(standard_read_cmd(0x8b0d, 0, 2), [0x0d, 0x8b, 0, 0, 0, 0, 0, 2]);
        // getPropTPDParams: second half is the QWORD 0x0200000000000000 (LE)
        assert_eq!(long_read_cmd(0x8514, 5, 2).1, 0x0200_0000_0000_0000u64.to_le_bytes());
    }

    /// A camera that answers like the module, and records what was sent.
    struct Fake {
        sent: Vec<(u16, Vec<u8>)>,
        busy: u8,
        last: Vec<u8>,
    }

    impl Link for Fake {
        fn send(&mut self, index: u16, data: &[u8]) -> io::Result<()> {
            self.sent.push((index, data.to_vec()));
            if index == REG_CMD || index == REG_LONG_CMD {
                self.last = data.to_vec();
                self.busy = 2;
            }
            Ok(())
        }
        fn recv(&mut self, index: u16, len: usize) -> io::Result<Vec<u8>> {
            match index {
                REG_STATUS => {
                    self.busy = self.busy.saturating_sub(1);
                    Ok(vec![if self.busy > 0 { 1 } else { 0 }])
                }
                REG_DATA => {
                    let cmd = u16::from_le_bytes([self.last[0], self.last[1]]);
                    let mut v = if cmd == CMD_CUR_VTEMP {
                        vec![0x12, 0x34]
                    } else if self.last[2] == 7 {
                        b"TC001SN12345".to_vec()
                    } else {
                        vec![0xab; len]
                    };
                    v.resize(len, 0);
                    Ok(v)
                }
                REG_LONG_RESULT => Ok(match (u16::from_le_bytes([self.last[0], self.last[1]]), self.last[3]) {
                    (CMD_PROP_TPD_PARAMS, 3) => 122u16, // emissivity 0.95
                    (CMD_PROP_TPD_PARAMS, 5) => 1,      // high gain
                    (CMD_PROP_TPD_PARAMS, 1 | 2) => 300, // 26.85 °C
                    (CMD_PROP_AUTO_SHUTTER, 1) => 30,
                    _ => 0,
                }
                .to_be_bytes()
                .to_vec()),
                _ => Err(io::Error::other("unexpected")),
            }
        }
    }

    #[test]
    fn reads_info_and_settings_and_never_sets() {
        let mut f = Fake { sent: vec![], busy: 0, last: vec![] };
        let v = read(&mut f);
        assert_eq!(v["info"]["serial_number"]["text"], "TC001SN12345");
        assert_eq!(v["info"]["chip_id"]["hex"], "abababababababab");
        assert_eq!(v["settings"]["gain"]["value"], "high");
        assert_eq!(v["settings"]["emissivity"]["value"], 0.953);
        assert_eq!(v["settings"]["air_temperature"]["value"], 26.85);
        assert_eq!(v["settings"]["shutter"]["min_interval"]["raw"], 30);
        assert_eq!(v["info"]["sensor_vtemp"]["raw"], 0x1234);
        assert!(v["errors"].as_array().unwrap().is_empty());
        // Only the read commands, never a SET (bit 0x4000).
        for (index, data) in &f.sent {
            if *index == REG_CMD || *index == REG_LONG_CMD {
                let code = u16::from_le_bytes([data[0], data[1]]);
                assert!(READ_COMMANDS.contains(&code), "{code:#06x}");
                assert_eq!(code & 0x4000, 0);
            }
        }
    }

    #[test]
    fn status_is_read_as_the_sdk_does() {
        struct St(Vec<u8>);
        impl Link for St {
            fn send(&mut self, _: u16, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn recv(&mut self, _: u16, _: usize) -> io::Result<Vec<u8>> {
                Ok(vec![self.0.remove(0)])
            }
        }
        // busy (also with other bits), then "bit 1 alone" waits, then done
        assert!(wait_ready(&mut St(vec![0x01, 0x05, 0x02, 0x00])).is_ok());
        // bit 1 with an error bit
        assert!(wait_ready(&mut St(vec![0x01, 0x06])).is_err());
    }

    #[test]
    fn gives_up_quickly_when_the_camera_does_not_answer() {
        struct Mute(usize);
        impl Link for Mute {
            fn send(&mut self, _: u16, _: &[u8]) -> io::Result<()> {
                self.0 += 1;
                Err(io::Error::other("pipe"))
            }
            fn recv(&mut self, _: u16, _: usize) -> io::Result<Vec<u8>> {
                Err(io::Error::other("pipe"))
            }
        }
        let mut m = Mute(0);
        let v = read(&mut m);
        assert_eq!(m.0, 1);
        assert_eq!(v["errors"].as_array().unwrap().len(), 1);
    }
}
