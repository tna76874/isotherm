//! Minimal UVC (USB Video Class) streaming over Linux usbdevfs, without the
//! kernel's uvcvideo driver and without libusb.
//!
//! This is how the camera is read on Android: the app gets a usbdevfs file
//! descriptor from the system after the user allowed access, and hands it to
//! us. On desktop Linux the same path can be used with `--usb` (it detaches
//! uvcvideo from the streaming interface while running).
//!
//! Supported: uncompressed (YUY2) 256x384 frames over isochronous or bulk
//! endpoints, which is what the thermal cameras deliver.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

// --- ioctl numbers (asm-generic layout: Linux on x86, ARM, AArch64) ------------

const fn ioc(dir: u32, nr: u32, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((size as u32) << 16) | ((b'U' as u32) << 8) | nr) as libc::c_ulong
}
pub(crate) const NONE: u32 = 0;
pub(crate) const WRITE: u32 = 1;
pub(crate) const READ: u32 = 2;

#[repr(C)]
pub(crate) struct CtrlTransfer {
    pub(crate) request_type: u8,
    pub(crate) request: u8,
    pub(crate) value: u16,
    pub(crate) index: u16,
    pub(crate) length: u16,
    pub(crate) timeout: u32,
    pub(crate) data: *mut libc::c_void,
}

#[repr(C)]
struct SetInterface {
    pub(crate) interface: u32,
    pub(crate) altsetting: u32,
}

#[repr(C)]
pub(crate) struct UsbIoctl {
    pub(crate) ifno: libc::c_int,
    pub(crate) ioctl_code: libc::c_int,
    pub(crate) data: *mut libc::c_void,
}

#[repr(C)]
pub(crate) struct Urb {
    pub(crate) kind: u8,
    pub(crate) endpoint: u8,
    pub(crate) status: libc::c_int,
    pub(crate) flags: libc::c_uint,
    pub(crate) buffer: *mut libc::c_void,
    pub(crate) buffer_length: libc::c_int,
    pub(crate) actual_length: libc::c_int,
    pub(crate) start_frame: libc::c_int,
    pub(crate) number_of_packets: libc::c_int,
    pub(crate) error_count: libc::c_int,
    pub(crate) signr: libc::c_uint,
    pub(crate) usercontext: *mut libc::c_void,
    // followed by `number_of_packets` IsoPacket entries
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IsoPacket {
    length: libc::c_uint,
    actual_length: libc::c_uint,
    status: libc::c_uint,
}

pub(crate) const USBDEVFS_CONTROL: libc::c_ulong = ioc(READ | WRITE, 0, std::mem::size_of::<CtrlTransfer>());
pub(crate) const USBDEVFS_SETINTERFACE: libc::c_ulong = ioc(READ, 4, std::mem::size_of::<SetInterface>());
pub(crate) const USBDEVFS_SUBMITURB: libc::c_ulong = ioc(READ, 10, std::mem::size_of::<Urb>());
pub(crate) const USBDEVFS_DISCARDURB: libc::c_ulong = ioc(NONE, 11, 0);
pub(crate) const USBDEVFS_REAPURBNDELAY: libc::c_ulong =
    ioc(WRITE, 13, std::mem::size_of::<*mut libc::c_void>());
pub(crate) const USBDEVFS_CLAIMINTERFACE: libc::c_ulong = ioc(READ, 15, std::mem::size_of::<libc::c_uint>());
pub(crate) const USBDEVFS_RELEASEINTERFACE: libc::c_ulong = ioc(READ, 16, std::mem::size_of::<libc::c_uint>());
pub(crate) const USBDEVFS_IOCTL: libc::c_ulong = ioc(READ | WRITE, 18, std::mem::size_of::<UsbIoctl>());
pub(crate) const USBDEVFS_DISCONNECT: libc::c_ulong = ioc(NONE, 22, 0);
pub(crate) const USBDEVFS_CONNECT: libc::c_ulong = ioc(NONE, 23, 0);

const URB_TYPE_ISO: u8 = 0;
pub(crate) const URB_TYPE_BULK: u8 = 3;
const URB_ISO_ASAP: u32 = 0x02;

pub(crate) fn check(r: libc::c_int) -> io::Result<libc::c_int> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r)
    }
}

// --- descriptors ------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    pub address: u8,
    /// 1 = isochronous, 2 = bulk.
    pub kind: u8,
    /// Bytes per (micro)frame, including high-bandwidth multiplier.
    pub packet_size: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AltSetting {
    pub alt: u8,
    pub endpoint: Option<Endpoint>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StreamFormat {
    pub interface: u8,
    pub format_index: u8,
    pub frame_index: u8,
    pub width: u16,
    pub height: u16,
    pub default_interval: u32,
    pub alts: Vec<AltSetting>,
    pub uvc_version: u16,
}

const CC_VIDEO: u8 = 0x0e;
const SC_VIDEOCONTROL: u8 = 1;
const SC_VIDEOSTREAMING: u8 = 2;
const CS_INTERFACE: u8 = 0x24;
const VC_HEADER: u8 = 0x01;
const VS_FORMAT_UNCOMPRESSED: u8 = 0x04;
const VS_FRAME_UNCOMPRESSED: u8 = 0x05;
const YUY2: [u8; 4] = *b"YUY2";

/// Finds the streaming interface and the uncompressed format/frame of the
/// requested size in raw configuration descriptors (as read from usbdevfs).
pub fn find_format(desc: &[u8], width: u16, height: u16) -> Option<StreamFormat> {
    let mut i = 0;
    let mut cur_iface: Option<(u8, u8, u8, u8)> = None; // (number, alt, class, subclass)
    let mut uvc_version = 0x0100;
    let mut found: Option<StreamFormat> = None;
    let mut fmt_yuy2: Option<(u8, u8)> = None; // (interface, format index)
    let mut alts: Vec<(u8, AltSetting)> = Vec::new();
    while i + 2 <= desc.len() {
        let len = desc[i] as usize;
        if len < 2 || i + len > desc.len() {
            break;
        }
        let d = &desc[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                cur_iface = Some((d[2], d[3], d[5], d[6]));
                if d[5] == CC_VIDEO && d[6] == SC_VIDEOSTREAMING {
                    alts.push((
                        d[2],
                        AltSetting {
                            alt: d[3],
                            endpoint: None,
                        },
                    ));
                }
            }
            5 if len >= 7 => {
                if let (Some((n, _, CC_VIDEO, SC_VIDEOSTREAMING)), Some(last)) =
                    (cur_iface, alts.last_mut())
                {
                    if last.0 == n && d[2] & 0x80 != 0 {
                        let mps = u16::from_le_bytes([d[4], d[5]]) as u32;
                        let size = (mps & 0x7ff) * (1 + ((mps >> 11) & 3));
                        last.1.endpoint = Some(Endpoint {
                            address: d[2],
                            kind: d[3] & 3,
                            packet_size: size,
                        });
                    }
                }
            }
            CS_INTERFACE if len >= 3 => match cur_iface {
                Some((_, _, CC_VIDEO, SC_VIDEOCONTROL)) if d[2] == VC_HEADER && len >= 5 => {
                    uvc_version = u16::from_le_bytes([d[3], d[4]]);
                }
                Some((n, _, CC_VIDEO, SC_VIDEOSTREAMING)) => {
                    if d[2] == VS_FORMAT_UNCOMPRESSED && len >= 27 {
                        fmt_yuy2 = (d[5..9] == YUY2).then_some((n, d[3]));
                    } else if d[2] == VS_FRAME_UNCOMPRESSED && len >= 26 && found.is_none() {
                        if let Some((iface, fi)) = fmt_yuy2 {
                            let w = u16::from_le_bytes([d[5], d[6]]);
                            let h = u16::from_le_bytes([d[7], d[8]]);
                            if (w, h) == (width, height) {
                                found = Some(StreamFormat {
                                    interface: iface,
                                    format_index: fi,
                                    frame_index: d[3],
                                    width: w,
                                    height: h,
                                    default_interval: u32::from_le_bytes([
                                        d[21], d[22], d[23], d[24],
                                    ]),
                                    alts: Vec::new(),
                                    uvc_version: 0,
                                });
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        i += len;
    }
    let mut f = found?;
    f.alts = alts
        .into_iter()
        .filter(|(n, _)| *n == f.interface)
        .map(|(_, a)| a)
        .collect();
    f.uvc_version = uvc_version;
    Some(f)
}

// --- payload assembly ---------------------------------------------------------

/// Collects UVC payloads into complete frames.
pub struct Assembler {
    frame_size: usize,
    buf: Vec<u8>,
    fid: Option<u8>,
    broken: bool,
    /// Incomplete or damaged frames thrown away.
    pub dropped: u64,
    /// Size of the last thrown-away frame (to spot a wrong frame size).
    pub last_dropped_len: usize,
}

impl Assembler {
    pub fn new(frame_size: usize) -> Self {
        Self {
            frame_size,
            buf: Vec::with_capacity(frame_size),
            fid: None,
            broken: false,
            dropped: 0,
            last_dropped_len: 0,
        }
    }

    /// Feeds one payload (header + data); calls `emit` for each complete frame.
    pub fn push(&mut self, p: &[u8], mut emit: impl FnMut(&[u8])) {
        if p.len() < 2 {
            return;
        }
        let hlen = p[0] as usize;
        if hlen < 2 || hlen > p.len() {
            return;
        }
        let info = p[1];
        let fid = info & 1;
        let eof = info & 2 != 0;
        let err = info & 0x40 != 0;
        if self.fid.is_some_and(|f| f != fid) {
            // New frame started without an EOF on the previous one.
            self.finish(&mut emit);
        }
        self.fid = Some(fid);
        if err {
            self.broken = true;
        }
        let data = &p[hlen..];
        if self.buf.len() + data.len() <= self.frame_size {
            self.buf.extend_from_slice(data);
        } else {
            self.broken = true;
        }
        if eof {
            self.finish(&mut emit);
            self.fid = None;
        }
    }

    fn finish(&mut self, emit: &mut impl FnMut(&[u8])) {
        if !self.broken && self.buf.len() == self.frame_size {
            emit(&self.buf);
        } else if !self.buf.is_empty() || self.broken {
            self.dropped += 1;
            self.last_dropped_len = self.buf.len();
        }
        self.buf.clear();
        self.broken = false;
    }
}

// --- device -------------------------------------------------------------------

/// Isochronous transfers: (count, packets each), from large to small; all keep
/// 256 packets (32 ms at high speed) in flight, except the last resort.
const ISO_PLANS: [(usize, usize); 5] = [(8, 32), (16, 16), (32, 8), (64, 4), (64, 2)];
/// Index into ISO_PLANS that worked last (kept across reconnects).
static ISO_PLAN: AtomicUsize = AtomicUsize::new(0);

pub struct Camera {
    fd: OwnedFd,
    format: StreamFormat,
    endpoint: Endpoint,
    alt: u8,
    max_payload: usize,
    detached: bool,
}

/// Reads all descriptors from a usbdevfs file descriptor.
fn ctx(step: &str, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{step}: {e}"))
}

pub(crate) fn read_descriptors(fd: RawFd) -> io::Result<Vec<u8>> {
    unsafe { libc::lseek(fd, 0, libc::SEEK_SET) };
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut _, buf.len()) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
    Ok(out)
}

impl Camera {
    /// Opens the camera on a usbdevfs descriptor and starts streaming frames
    /// of `width` x `height` YUYV.
    pub fn open(fd: OwnedFd, width: u16, height: u16) -> io::Result<Self> {
        let raw = fd.as_raw_fd();
        let desc = read_descriptors(raw).map_err(|e| ctx("read descriptors", e))?;
        let format = find_format(&desc, width, height).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "camera offers no uncompressed {width}x{height} format ({} descriptor bytes)",
                    desc.len()
                ),
            )
        })?;
        tracing::info!(
            "UVC {:x}.{:02x}: interface {}, format {}, frame {}, {} alt settings",
            format.uvc_version >> 8,
            format.uvc_version & 0xff,
            format.interface,
            format.format_index,
            format.frame_index,
            format.alts.len()
        );
        let mut cam = Camera {
            fd,
            endpoint: Endpoint {
                address: 0,
                kind: 0,
                packet_size: 0,
            },
            format,
            alt: 0,
            max_payload: 0,
            detached: false,
        };
        cam.claim().map_err(|e| ctx("claim interface", e))?;
        let (frame_size, max_payload) = cam.negotiate().map_err(|e| ctx("UVC probe/commit", e))?;
        if frame_size != 0 && frame_size as usize != width as usize * height as usize * 2 {
            tracing::warn!("camera reports frame size {frame_size}");
        }
        cam.max_payload = max_payload as usize;
        cam.select_alt(max_payload)
            .map_err(|e| ctx("set alternate setting", e))?;
        Ok(cam)
    }

    /// Short description for status messages, e.g. "ISO 0x81 alt 6, 3072 B".
    pub fn describe(&self) -> String {
        format!(
            "{} {:#04x} alt {}, {} B",
            if self.endpoint.kind == 1 {
                "ISO"
            } else {
                "BULK"
            },
            self.endpoint.address,
            self.alt,
            self.endpoint.packet_size
        )
    }

    fn ioctl(&self, req: libc::c_ulong, arg: *mut libc::c_void) -> io::Result<libc::c_int> {
        check(unsafe { libc::ioctl(self.fd.as_raw_fd(), req as _, arg) })
    }

    fn claim(&mut self) -> io::Result<()> {
        let mut ifno = self.format.interface as libc::c_uint;
        if let Err(e) = self.ioctl(USBDEVFS_CLAIMINTERFACE, &mut ifno as *mut _ as *mut _) {
            // A kernel driver (uvcvideo on desktop Linux) holds it: detach it.
            if e.raw_os_error() != Some(libc::EBUSY) {
                return Err(e);
            }
            let mut cmd = UsbIoctl {
                ifno: ifno as _,
                ioctl_code: USBDEVFS_DISCONNECT as _,
                data: std::ptr::null_mut(),
            };
            self.ioctl(USBDEVFS_IOCTL, &mut cmd as *mut _ as *mut _)?;
            self.detached = true;
            self.ioctl(USBDEVFS_CLAIMINTERFACE, &mut ifno as *mut _ as *mut _)?;
        }
        Ok(())
    }

    fn control(
        &self,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        data: &mut [u8],
    ) -> io::Result<usize> {
        let mut c = CtrlTransfer {
            request_type,
            request,
            value,
            index,
            length: data.len() as u16,
            timeout: 1000,
            data: data.as_mut_ptr() as *mut _,
        };
        self.ioctl(USBDEVFS_CONTROL, &mut c as *mut _ as *mut _)
            .map(|n| n as usize)
    }

    /// Probe/commit negotiation; returns (max frame size, max payload size).
    fn negotiate(&self) -> io::Result<(u32, u32)> {
        let len = if self.format.uvc_version >= 0x0110 {
            34
        } else {
            26
        };
        let mut probe = vec![0u8; len];
        probe[0..2].copy_from_slice(&1u16.to_le_bytes()); // bmHint: keep frame interval
        probe[2] = self.format.format_index;
        probe[3] = self.format.frame_index;
        probe[4..8].copy_from_slice(&self.format.default_interval.to_le_bytes());
        let iface = self.format.interface as u16;
        const SET_CUR: u8 = 0x01;
        const GET_CUR: u8 = 0x81;
        const PROBE: u16 = 0x0100;
        const COMMIT: u16 = 0x0200;
        self.control(0x21, SET_CUR, PROBE, iface, &mut probe)?;
        let mut got = vec![0u8; len];
        let n = self.control(0xa1, GET_CUR, PROBE, iface, &mut got)?;
        if n >= 26 {
            probe.copy_from_slice(&got);
        }
        self.control(0x21, SET_CUR, COMMIT, iface, &mut probe)?;
        let frame = u32::from_le_bytes(probe[18..22].try_into().unwrap());
        let payload = u32::from_le_bytes(probe[22..26].try_into().unwrap());
        tracing::info!("UVC negotiated: frame {frame} B, payload {payload} B");
        Ok((frame, payload))
    }

    /// Picks the smallest alternate setting whose packets carry a payload, or
    /// the bulk endpoint of alternate setting 0.
    fn select_alt(&mut self, max_payload: u32) -> io::Result<()> {
        let mut iso: Vec<&AltSetting> = self
            .format
            .alts
            .iter()
            .filter(|a| a.endpoint.as_ref().is_some_and(|e| e.kind == 1))
            .collect();
        iso.sort_by_key(|a| a.endpoint.as_ref().unwrap().packet_size);
        let alt = iso
            .iter()
            .find(|a| a.endpoint.as_ref().unwrap().packet_size >= max_payload)
            .or(iso.last())
            .copied()
            .or_else(|| {
                self.format
                    .alts
                    .iter()
                    .find(|a| a.endpoint.as_ref().is_some_and(|e| e.kind == 2))
            })
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "no streaming endpoint"))?
            .clone();
        self.endpoint = alt.endpoint.clone().unwrap();
        self.alt = alt.alt;
        let mut si = SetInterface {
            interface: self.format.interface as u32,
            altsetting: alt.alt as u32,
        };
        self.ioctl(USBDEVFS_SETINTERFACE, &mut si as *mut _ as *mut _)?;
        tracing::info!(
            "streaming from endpoint {:#04x} ({}), alt {}, {} B per packet",
            self.endpoint.address,
            if self.endpoint.kind == 1 {
                "isochronous"
            } else {
                "bulk"
            },
            alt.alt,
            self.endpoint.packet_size
        );
        Ok(())
    }

    /// Streams frames to `on_frame` until it returns false or no data arrives
    /// for `timeout`.
    ///
    /// Each isochronous transfer needs one contiguous kernel buffer. On phones
    /// memory is often too fragmented for large ones (ENOMEM on submit), so
    /// this steps down to smaller transfers, with more of them in flight to keep
    /// the same throughput, and remembers what worked.
    pub fn stream(
        &mut self,
        timeout: Duration,
        mut on_frame: impl FnMut(&[u8]) -> bool,
    ) -> io::Result<()> {
        if self.endpoint.kind != 1 {
            return self.stream_with(8, 0, timeout, &mut on_frame);
        }
        let first = ISO_PLAN.load(Ordering::Relaxed).min(ISO_PLANS.len() - 1);
        for (i, &(urbs, packets)) in ISO_PLANS.iter().enumerate().skip(first) {
            match self.stream_with(urbs, packets, timeout, &mut on_frame) {
                Err(e) if e.kind() == io::ErrorKind::OutOfMemory && i + 1 < ISO_PLANS.len() => {
                    let (u, p) = ISO_PLANS[i + 1];
                    tracing::warn!("{e}; retrying with {u} transfers of {p} packets");
                    ISO_PLAN.store(i + 1, Ordering::Relaxed);
                }
                r => return r,
            }
        }
        unreachable!()
    }

    fn stream_with(
        &mut self,
        urb_count: usize,
        per_urb: usize,
        timeout: Duration,
        on_frame: &mut dyn FnMut(&[u8]) -> bool,
    ) -> io::Result<()> {
        let frame_size = self.format.width as usize * self.format.height as usize * 2;
        let mut asm = Assembler::new(frame_size);
        let iso = self.endpoint.kind == 1;
        let pkt = self.endpoint.packet_size as usize;
        let buf_len = if iso {
            pkt * per_urb
        } else {
            self.max_payload.max(pkt).max(16 * 1024)
        };
        let n_pk = if iso { per_urb } else { 0 };
        let words =
            (std::mem::size_of::<Urb>() + n_pk * std::mem::size_of::<IsoPacket>()).div_ceil(8);

        // URB headers and their data buffers stay at fixed addresses while submitted.
        let mut urbs: Vec<Vec<u64>> = (0..urb_count).map(|_| vec![0u64; words]).collect();
        let mut bufs: Vec<Vec<u8>> = (0..urb_count).map(|_| vec![0u8; buf_len]).collect();

        let prepare = |u: &mut Vec<u64>, b: &mut Vec<u8>| {
            u.iter_mut().for_each(|w| *w = 0);
            let urb = u.as_mut_ptr() as *mut Urb;
            unsafe {
                (*urb).kind = if iso { URB_TYPE_ISO } else { URB_TYPE_BULK };
                (*urb).endpoint = self.endpoint.address;
                (*urb).buffer = b.as_mut_ptr() as *mut _;
                (*urb).buffer_length = b.len() as _;
                if iso {
                    (*urb).flags = URB_ISO_ASAP;
                    (*urb).number_of_packets = n_pk as _;
                    let pk = (urb as *mut u8).add(std::mem::size_of::<Urb>()) as *mut IsoPacket;
                    for k in 0..n_pk {
                        *pk.add(k) = IsoPacket {
                            length: pkt as _,
                            actual_length: 0,
                            status: 0,
                        };
                    }
                }
            }
            urb
        };

        let mut submitted = 0;
        let mut start = Ok(());
        for k in 0..urb_count {
            let urb = prepare(&mut urbs[k], &mut bufs[k]);
            if let Err(e) = self.ioctl(USBDEVFS_SUBMITURB, urb as *mut _) {
                let step = format!(
                    "submit transfer {}/{urb_count} ({}, {per_urb} packets)",
                    k + 1,
                    self.describe()
                );
                start = Err(if e.raw_os_error() == Some(libc::ENOMEM) {
                    // Recognisable for the retry in `stream`.
                    io::Error::new(io::ErrorKind::OutOfMemory, format!("{step}: {e}"))
                } else {
                    ctx(&step, e)
                });
                break;
            }
            submitted += 1;
        }
        // For the status message when nothing arrives.
        let (mut packets, mut bytes, mut bad) = (0u64, 0u64, 0u64);

        let mut last_frame = Instant::now();
        let result = if let Err(e) = start {
            Err(e)
        } else {
            loop {
                let mut pfd = libc::pollfd {
                    fd: self.fd.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                let r = unsafe { libc::poll(&mut pfd, 1, 100) };
                if r < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    break Err(e);
                }
                if pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                    break Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "camera disconnected",
                    ));
                }
                if last_frame.elapsed() > timeout {
                    break Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "no frames via {}: {packets} packets, {bytes} bytes, {bad} errors, {} frames dropped (last {} of {frame_size} B)",
                        self.describe(),
                        asm.dropped,
                        asm.last_dropped_len
                    ),
                ));
                }
                let mut stop = false;
                let mut failed = None;
                // Reap everything that completed.
                loop {
                    let mut done: *mut Urb = std::ptr::null_mut();
                    match self.ioctl(USBDEVFS_REAPURBNDELAY, &mut done as *mut _ as *mut _) {
                        Ok(_) => {}
                        Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => break,
                        Err(e) => {
                            failed = Some(e);
                            break;
                        }
                    }
                    let Some(k) = urbs.iter().position(|u| u.as_ptr() as *mut Urb == done) else {
                        continue;
                    };
                    submitted -= 1;
                    let urb = done;
                    let status = unsafe { (*urb).status };
                    if status == -libc::ENODEV || status == -libc::ESHUTDOWN {
                        failed = Some(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "camera disconnected",
                        ));
                        break;
                    }
                    let mut emit = |f: &[u8]| {
                        last_frame = Instant::now();
                        if !on_frame(f) {
                            stop = true;
                        }
                    };
                    if iso {
                        let pk = unsafe {
                            (urb as *mut u8).add(std::mem::size_of::<Urb>()) as *const IsoPacket
                        };
                        for p in 0..n_pk {
                            let d = unsafe { *pk.add(p) };
                            if d.status != 0 {
                                bad += 1;
                                continue;
                            }
                            if d.actual_length == 0 {
                                continue;
                            }
                            packets += 1;
                            bytes += d.actual_length as u64;
                            let off = p * pkt;
                            asm.push(&bufs[k][off..off + d.actual_length as usize], &mut emit);
                        }
                    } else if status == 0 {
                        let n = unsafe { (*urb).actual_length } as usize;
                        packets += 1;
                        bytes += n as u64;
                        asm.push(&bufs[k][..n], &mut emit);
                    }
                    if !stop {
                        let urb = prepare(&mut urbs[k], &mut bufs[k]);
                        if let Err(e) = self.ioctl(USBDEVFS_SUBMITURB, urb as *mut _) {
                            failed = Some(e);
                            break;
                        }
                        submitted += 1;
                    }
                }
                if let Some(e) = failed {
                    break Err(e);
                }
                if stop {
                    break Ok(());
                }
            }
        };

        // Cancel and collect what is still in flight before the buffers go away.
        for u in &mut urbs {
            let _ = self.ioctl(USBDEVFS_DISCARDURB, u.as_mut_ptr() as *mut _);
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while submitted > 0 && Instant::now() < deadline {
            let mut done: *mut Urb = std::ptr::null_mut();
            match self.ioctl(USBDEVFS_REAPURBNDELAY, &mut done as *mut _ as *mut _) {
                Ok(_) => submitted -= 1,
                Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(_) => break,
            }
        }
        if submitted > 0 {
            // The kernel may still write into the buffers: never free them.
            std::mem::forget(urbs);
            std::mem::forget(bufs);
        }
        result
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        let mut si = SetInterface {
            interface: self.format.interface as u32,
            altsetting: 0,
        };
        let _ = self.ioctl(USBDEVFS_SETINTERFACE, &mut si as *mut _ as *mut _);
        let mut ifno = self.format.interface as libc::c_uint;
        let _ = self.ioctl(USBDEVFS_RELEASEINTERFACE, &mut ifno as *mut _ as *mut _);
        if self.detached {
            let mut cmd = UsbIoctl {
                ifno: ifno as _,
                ioctl_code: USBDEVFS_CONNECT as _,
                data: std::ptr::null_mut(),
            };
            let _ = self.ioctl(USBDEVFS_IOCTL, &mut cmd as *mut _ as *mut _);
        }
    }
}

/// The USB identity of the device behind a usbdevfs descriptor: the device
/// descriptor and its strings (manufacturer, product, serial number), read
/// with standard GET_DESCRIPTOR requests. Before the camera is opened.
pub fn usb_info(fd: RawFd) -> Option<crate::cameras::UsbInfo> {
    let d = read_descriptors(fd).ok()?;
    let mut info = crate::cameras::UsbInfo::from_device_descriptor(d.get(..18)?, "usb")?;
    let string = |index: u8| -> Option<String> {
        if index == 0 {
            return None;
        }
        let mut buf = [0u8; 255];
        let mut c = CtrlTransfer {
            request_type: 0x80,
            request: 6, // GET_DESCRIPTOR
            value: (3 << 8) | index as u16,
            index: 0x0409, // English (US), what nearly every device has
            length: buf.len() as u16,
            timeout: 500,
            data: buf.as_mut_ptr() as *mut _,
        };
        let n = unsafe { libc::ioctl(fd, USBDEVFS_CONTROL as _, &mut c as *mut CtrlTransfer) };
        if n < 2 {
            return None;
        }
        let len = (buf[0] as usize).min(n as usize);
        let units: Vec<u16> = buf[2..len].as_chunks::<2>().0.iter().map(|p| u16::from_le_bytes(*p)).collect();
        let s = String::from_utf16_lossy(&units).trim().to_string();
        (!s.is_empty()).then_some(s)
    };
    info.manufacturer = string(d[14]);
    info.product = string(d[15]);
    info.serial = string(d[16]);
    Some(info)
}

/// The USB identity of a video device (/dev/videoN) from sysfs: the kernel's
/// copy of the descriptors of the USB device it belongs to.
pub fn usb_info_sysfs(video: &std::path::Path) -> Option<crate::cameras::UsbInfo> {
    let name = video.file_name()?.to_str()?;
    let mut dir = std::fs::canonicalize(format!("/sys/class/video4linux/{name}/device")).ok()?;
    let read = |dir: &std::path::Path, f: &str| std::fs::read_to_string(dir.join(f)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    // The interface's folder; the device with idVendor is above it.
    for _ in 0..4 {
        if let (Some(v), Some(p)) = (read(&dir, "idVendor"), read(&dir, "idProduct")) {
            return Some(crate::cameras::UsbInfo {
                vendor_id: v,
                product_id: p,
                release: read(&dir, "bcdDevice").and_then(|b| u16::from_str_radix(&b, 16).ok()).map(crate::cameras::bcd),
                manufacturer: read(&dir, "manufacturer"),
                product: read(&dir, "product"),
                serial: read(&dir, "serial"),
                source: "sysfs".into(),
            });
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

/// Finds the thermal camera (USB id 0bda:5830) on desktop Linux and returns
/// its usbdevfs node, e.g. /dev/bus/usb/001/007.
pub fn find_device(vid: u16, pid: u16) -> Option<std::path::PathBuf> {
    for e in std::fs::read_dir("/sys/bus/usb/devices").ok()?.flatten() {
        let p = e.path();
        let read = |f: &str| {
            std::fs::read_to_string(p.join(f))
                .ok()
                .map(|s| s.trim().to_string())
        };
        let (Some(v), Some(d)) = (read("idVendor"), read("idProduct")) else {
            continue;
        };
        if u16::from_str_radix(&v, 16).ok() == Some(vid)
            && u16::from_str_radix(&d, 16).ok() == Some(pid)
        {
            let bus: u32 = read("busnum")?.parse().ok()?;
            let dev: u32 = read("devnum")?.parse().ok()?;
            return Some(format!("/dev/bus/usb/{bus:03}/{dev:03}").into());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Configuration with a VideoControl interface, a VideoStreaming
    /// interface offering YUY2 256x384, and two isochronous alt settings.
    fn descriptors() -> Vec<u8> {
        let mut d = vec![];
        d.extend([9, 2, 0, 0, 2, 1, 0, 0x80, 250]); // config
        d.extend([9, 4, 0, 0, 1, CC_VIDEO, SC_VIDEOCONTROL, 0, 0]);
        d.extend([
            13,
            CS_INTERFACE,
            VC_HEADER,
            0x10,
            0x01,
            0,
            0,
            0,
            0,
            0,
            0,
            1,
            1,
        ]);
        d.extend([9, 4, 1, 0, 0, CC_VIDEO, SC_VIDEOSTREAMING, 0, 0]);
        let mut fmt = vec![27, CS_INTERFACE, VS_FORMAT_UNCOMPRESSED, 1, 1];
        fmt.extend(b"YUY2");
        fmt.extend([0; 12]);
        fmt.extend([16, 1, 0, 0, 0, 0]);
        d.extend(fmt);
        let mut fr = vec![30, CS_INTERFACE, VS_FRAME_UNCOMPRESSED, 1, 0];
        fr.extend(256u16.to_le_bytes());
        fr.extend(384u16.to_le_bytes());
        fr.extend([0; 12]); // bit rates, max frame buffer
        fr.extend(400000u32.to_le_bytes()); // default interval (25 fps)
        fr.extend([1]);
        fr.extend(400000u32.to_le_bytes());
        d.extend(fr);
        d.extend([9, 4, 1, 1, 1, CC_VIDEO, SC_VIDEOSTREAMING, 0, 0]);
        d.extend([7, 5, 0x81, 5, 0x00, 0x02, 1]); // 512 B iso
        d.extend([9, 4, 1, 2, 1, CC_VIDEO, SC_VIDEOSTREAMING, 0, 0]);
        d.extend([7, 5, 0x81, 5, 0x00, 0x14, 1]); // 1024 B x 3 (high bandwidth)
        d
    }

    #[test]
    fn finds_format_and_alts() {
        let f = find_format(&descriptors(), 256, 384).unwrap();
        assert_eq!((f.interface, f.format_index, f.frame_index), (1, 1, 1));
        assert_eq!(f.default_interval, 400000);
        assert_eq!(f.uvc_version, 0x0110);
        assert_eq!(f.alts.len(), 3);
        assert_eq!(f.alts[2].endpoint.as_ref().unwrap().packet_size, 3072);
        assert!(find_format(&descriptors(), 640, 480).is_none());
    }

    #[test]
    fn assembles_frames_by_eof_and_fid() {
        let mut a = Assembler::new(6);
        let mut frames = vec![];
        a.push(&[2, 0x00, 1, 2, 3], |f| frames.push(f.to_vec()));
        a.push(&[2, 0x02, 4, 5, 6], |f| frames.push(f.to_vec()));
        assert_eq!(frames, vec![vec![1, 2, 3, 4, 5, 6]]);
        // Short frame, ended by a FID toggle, is dropped; the next one counts.
        a.push(&[2, 0x01, 9, 9], |f| frames.push(f.to_vec()));
        a.push(&[2, 0x00, 7, 7, 7], |f| frames.push(f.to_vec()));
        a.push(&[2, 0x02, 7, 7, 7], |f| frames.push(f.to_vec()));
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1], vec![7; 6]);
        // Error bit drops the frame.
        a.push(&[2, 0x41, 1, 1, 1], |f| frames.push(f.to_vec()));
        a.push(&[2, 0x03, 1, 1, 1], |f| frames.push(f.to_vec()));
        assert_eq!(frames.len(), 2);
    }

    #[test]
    fn ioctl_numbers_match_kernel_headers() {
        // Values from <linux/usbdevice_fs.h> on 64-bit targets.
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(USBDEVFS_CONTROL, 0xc0185500);
            assert_eq!(USBDEVFS_SUBMITURB, 0x8038550a);
            assert_eq!(USBDEVFS_REAPURBNDELAY, 0x4008550d);
            assert_eq!(USBDEVFS_IOCTL, 0xc0105512);
        }
        assert_eq!(USBDEVFS_SETINTERFACE, 0x80085504);
        assert_eq!(USBDEVFS_CLAIMINTERFACE, 0x8004550f);
        assert_eq!(USBDEVFS_DISCONNECT, 0x5516);
    }
}
