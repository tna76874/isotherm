//! FLIR ONE (09cb:1996) over Linux usbdevfs, like the UVC cameras in uvc.rs:
//! on Android with the descriptor the app hands over, on desktop Linux with
//! the device node.
//!
//! The camera has three vendor interfaces (iAP, file I/O, frames). Streaming
//! starts with the same standard requests FLIR's own SDK sends: SET_INTERFACE
//! alternate 0 then 1 on the file I/O (1) and frame (2) interfaces, as plain
//! control transfers. (Alternate 1 has no endpoints in the descriptors; the
//! host side stays on alternate 0, whose bulk endpoints carry the data.)
//! Nothing is written to the bulk OUT endpoints; 0x04 would be the firmware
//! update.
//!
//! Frames arrive on bulk endpoint 0x85 (see isotherm_core::flirone). 0x81 and
//! 0x83 are read as well and their data dropped, as the SDK does.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::time::{Duration, Instant};

use isotherm_core::flirone::{Frame, Parser};

use crate::uvc::{
    check, read_descriptors, CtrlTransfer, Urb, UsbIoctl, URB_TYPE_BULK, USBDEVFS_CLAIMINTERFACE,
    USBDEVFS_CONNECT, USBDEVFS_CONTROL, USBDEVFS_DISCARDURB, USBDEVFS_DISCONNECT, USBDEVFS_IOCTL,
    USBDEVFS_REAPURBNDELAY, USBDEVFS_RELEASEINTERFACE, USBDEVFS_SUBMITURB,
};

pub use isotherm_core::flirone::{PID, VID};

const INTERFACES: [u32; 3] = [0, 1, 2];
const EP_FRAMES: u8 = 0x85;
const EP_SIDE: [u8; 2] = [0x81, 0x83];
/// Transfers on 0x85 in flight, and their size. (Short timeouts lose data on
/// this endpoint; transfers that stay queued do not.)
const FRAME_URBS: usize = 4;
const URB_LEN: usize = 16 * 1024;

/// USB id of the device behind a usbdevfs descriptor (from its device descriptor).
pub fn usb_id(fd: RawFd) -> Option<(u16, u16)> {
    let d = read_descriptors(fd).ok()?;
    (d.len() >= 18 && d[1] == 1).then(|| (u16::from_le_bytes([d[8], d[9]]), u16::from_le_bytes([d[10], d[11]])))
}

pub struct FlirOne {
    fd: OwnedFd,
    claimed: Vec<u32>,
    detached: Vec<u32>,
    streaming: bool,
}

impl FlirOne {
    pub fn open(fd: OwnedFd) -> io::Result<Self> {
        match usb_id(fd.as_raw_fd()) {
            Some((VID, PID)) => {}
            Some((v, p)) => return Err(io::Error::new(io::ErrorKind::Unsupported, format!("not a FLIR ONE: {v:04x}:{p:04x}"))),
            None => return Err(io::Error::other("no device descriptor")),
        }
        let mut cam = FlirOne { fd, claimed: Vec::new(), detached: Vec::new(), streaming: false };
        for i in INTERFACES {
            cam.claim(i).map_err(|e| io::Error::new(e.kind(), format!("claim interface {i}: {e}")))?;
        }
        // Stop first (a previous run may have left it streaming), then start.
        for (iface, alt) in [(2, 0), (1, 0), (1, 1), (2, 1)] {
            cam.set_interface_request(iface, alt)
                .map_err(|e| io::Error::new(e.kind(), format!("SET_INTERFACE {iface}/{alt}: {e}")))?;
        }
        cam.streaming = true;
        Ok(cam)
    }

    fn ioctl(&self, req: libc::c_ulong, arg: *mut libc::c_void) -> io::Result<libc::c_int> {
        check(unsafe { libc::ioctl(self.fd.as_raw_fd(), req as _, arg) })
    }

    fn claim(&mut self, iface: u32) -> io::Result<()> {
        let mut n = iface as libc::c_uint;
        if let Err(e) = self.ioctl(USBDEVFS_CLAIMINTERFACE, &mut n as *mut _ as *mut _) {
            if e.raw_os_error() != Some(libc::EBUSY) {
                return Err(e);
            }
            let mut cmd = UsbIoctl { ifno: iface as _, ioctl_code: USBDEVFS_DISCONNECT as _, data: std::ptr::null_mut() };
            self.ioctl(USBDEVFS_IOCTL, &mut cmd as *mut _ as *mut _)?;
            self.detached.push(iface);
            self.ioctl(USBDEVFS_CLAIMINTERFACE, &mut n as *mut _ as *mut _)?;
        }
        self.claimed.push(iface);
        Ok(())
    }

    /// Standard SET_INTERFACE request sent as a plain control transfer (as
    /// the SDK does), without changing the host's view of the endpoints.
    fn set_interface_request(&self, iface: u16, alt: u16) -> io::Result<()> {
        let mut c = CtrlTransfer {
            request_type: 0x01,
            request: 0x0b,
            value: alt,
            index: iface,
            length: 0,
            timeout: 500,
            data: std::ptr::null_mut(),
        };
        self.ioctl(USBDEVFS_CONTROL, &mut c as *mut _ as *mut _).map(|_| ())
    }

    /// Streams frames to `on_frame` until it returns false or no data comes
    /// for `timeout`.
    pub fn stream(&mut self, timeout: Duration, mut on_frame: impl FnMut(Frame) -> bool) -> io::Result<()> {
        let eps: Vec<u8> = std::iter::repeat_n(EP_FRAMES, FRAME_URBS).chain(EP_SIDE).collect();
        let words = std::mem::size_of::<Urb>().div_ceil(8);
        // Headers and buffers stay at fixed addresses while submitted.
        let mut urbs: Vec<Vec<u64>> = eps.iter().map(|_| vec![0u64; words]).collect();
        let mut bufs: Vec<Vec<u8>> = eps.iter().map(|_| vec![0u8; URB_LEN]).collect();
        let prepare = |u: &mut Vec<u64>, b: &mut Vec<u8>, ep: u8| {
            u.iter_mut().for_each(|w| *w = 0);
            let urb = u.as_mut_ptr() as *mut Urb;
            unsafe {
                (*urb).kind = URB_TYPE_BULK;
                (*urb).endpoint = ep;
                (*urb).buffer = b.as_mut_ptr() as *mut _;
                (*urb).buffer_length = b.len() as _;
            }
            urb
        };
        let mut submitted = 0usize;
        let mut result = Ok(());
        for k in 0..eps.len() {
            let urb = prepare(&mut urbs[k], &mut bufs[k], eps[k]);
            if let Err(e) = self.ioctl(USBDEVFS_SUBMITURB, urb as *mut _) {
                result = Err(io::Error::new(e.kind(), format!("submit transfer on {:#04x}: {e}", eps[k])));
                break;
            }
            submitted += 1;
        }
        let mut parser = Parser::new();
        let mut last = Instant::now();
        let mut bytes = 0u64;
        if result.is_ok() {
            result = 'outer: loop {
                let mut pfd = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
                if unsafe { libc::poll(&mut pfd, 1, 100) } < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    break Err(e);
                }
                if pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                    break Err(io::Error::new(io::ErrorKind::BrokenPipe, "camera disconnected"));
                }
                if last.elapsed() > timeout {
                    break Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("no frames from the FLIR ONE ({bytes} bytes, {} skipped)", parser.skipped),
                    ));
                }
                loop {
                    let mut done: *mut Urb = std::ptr::null_mut();
                    match self.ioctl(USBDEVFS_REAPURBNDELAY, &mut done as *mut _ as *mut _) {
                        Ok(_) => {}
                        Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => break,
                        Err(e) => break 'outer Err(e),
                    }
                    let Some(k) = urbs.iter().position(|u| u.as_ptr() as *mut Urb == done) else { continue };
                    submitted -= 1;
                    let (status, n) = unsafe { ((*done).status, (*done).actual_length as usize) };
                    if status == -libc::ENODEV || status == -libc::ESHUTDOWN {
                        break 'outer Err(io::Error::new(io::ErrorKind::BrokenPipe, "camera disconnected"));
                    }
                    if status == 0 && eps[k] == EP_FRAMES {
                        bytes += n as u64;
                        for f in parser.push(&bufs[k][..n]) {
                            last = Instant::now();
                            if !on_frame(f) {
                                break 'outer Ok(());
                            }
                        }
                    }
                    if status == -libc::EPIPE {
                        // Stalled: give it a moment rather than spinning.
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    let urb = prepare(&mut urbs[k], &mut bufs[k], eps[k]);
                    if let Err(e) = self.ioctl(USBDEVFS_SUBMITURB, urb as *mut _) {
                        break 'outer Err(e);
                    }
                    submitted += 1;
                }
            };
        }
        // Cancel and collect what is in flight before the buffers go away.
        for u in &mut urbs {
            let _ = self.ioctl(USBDEVFS_DISCARDURB, u.as_mut_ptr() as *mut _);
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while submitted > 0 && Instant::now() < deadline {
            let mut done: *mut Urb = std::ptr::null_mut();
            match self.ioctl(USBDEVFS_REAPURBNDELAY, &mut done as *mut _ as *mut _) {
                Ok(_) => submitted -= 1,
                Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => std::thread::sleep(Duration::from_millis(5)),
                Err(_) => break,
            }
        }
        if submitted > 0 {
            // The kernel may still write into them: never free.
            std::mem::forget(urbs);
            std::mem::forget(bufs);
        }
        result
    }
}

impl Drop for FlirOne {
    fn drop(&mut self) {
        if self.streaming {
            let _ = self.set_interface_request(2, 0);
            let _ = self.set_interface_request(1, 0);
        }
        for &i in &self.claimed {
            let mut n = i as libc::c_uint;
            let _ = self.ioctl(USBDEVFS_RELEASEINTERFACE, &mut n as *mut _ as *mut _);
        }
        for &i in &self.detached {
            let mut cmd = UsbIoctl { ifno: i as _, ioctl_code: USBDEVFS_CONNECT as _, data: std::ptr::null_mut() };
            let _ = self.ioctl(USBDEVFS_IOCTL, &mut cmd as *mut _ as *mut _);
        }
    }
}
