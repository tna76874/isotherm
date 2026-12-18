//! Minimal V4L2 capture (mmap streaming) on raw ioctls.
//!
//! Only what Isotherm needs: open, set a YUYV format, stream buffers.
//! Struct layouts match the kernel UAPI on 64-bit targets (x86_64, aarch64).

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

const fn ioc(dir: u64, nr: u64, size: usize) -> u64 {
    (dir << 30) | ((size as u64) << 16) | ((b'V' as u64) << 8) | nr
}
const R: u64 = 2;
const W: u64 = 1;
const RW: u64 = 3;

const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const MEMORY_MMAP: u32 = 1;
const FIELD_NONE: u32 = 1;
const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const CAP_STREAMING: u32 = 0x0400_0000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;

pub const fn fourcc(s: &[u8; 4]) -> u32 {
    (s[0] as u32) | (s[1] as u32) << 8 | (s[2] as u32) << 16 | (s[3] as u32) << 24
}
pub const YUYV: u32 = fourcc(b"YUYV");

#[repr(C)]
#[derive(Default)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

/// `struct v4l2_format`: the union is 200 bytes and pointer-aligned (it holds
/// pointers), so it is 208 bytes on 64-bit and 204 bytes on 32-bit systems.
#[repr(C)]
struct Format {
    type_: u32,
    fmt: FormatUnion,
}

#[repr(C)]
union FormatUnion {
    pix: PixFormat,
    raw: [u8; 200],
    _align: *const libc::c_void,
}

#[repr(C)]
#[derive(Default)]
struct RequestBuffers {
    count: u32,
    type_: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
#[derive(Default)]
struct Timecode {
    type_: u32,
    flags: u32,
    frames: u8,
    seconds: u8,
    minutes: u8,
    hours: u8,
    userbits: [u8; 4],
}

#[repr(C)]
#[derive(Default)]
struct Buffer {
    index: u32,
    type_: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    timestamp: libc::timeval,
    timecode: Timecode,
    sequence: u32,
    memory: u32,
    m: usize, // union { u32 offset; unsigned long userptr; pointer planes; s32 fd }
    length: u32,
    reserved2: u32,
    request_fd: u32,
}

// Sizes from the kernel headers; they are part of the ioctl numbers.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<Capability>() == 104);
    assert!(std::mem::size_of::<Format>() == 208);
    assert!(std::mem::size_of::<RequestBuffers>() == 20);
    assert!(std::mem::size_of::<Buffer>() == 88);
};
// 32-bit: 68 bytes with a 32-bit time_t (Android), 80 with a 64-bit time_t
// (musl armv7; the kernel has a separate ioctl number for that layout since 5.6).
#[cfg(target_pointer_width = "32")]
const _: () = {
    assert!(std::mem::size_of::<Format>() == 204);
    assert!(
        std::mem::size_of::<Buffer>()
            == if std::mem::size_of::<libc::timeval>() == 8 {
                68
            } else {
                80
            }
    );
};

const VIDIOC_QUERYCAP: u64 = ioc(R, 0, std::mem::size_of::<Capability>());
const VIDIOC_S_FMT: u64 = ioc(RW, 5, std::mem::size_of::<Format>());
const VIDIOC_REQBUFS: u64 = ioc(RW, 8, std::mem::size_of::<RequestBuffers>());
const VIDIOC_QUERYBUF: u64 = ioc(RW, 9, std::mem::size_of::<Buffer>());
const VIDIOC_QBUF: u64 = ioc(RW, 15, std::mem::size_of::<Buffer>());
const VIDIOC_DQBUF: u64 = ioc(RW, 17, std::mem::size_of::<Buffer>());
const VIDIOC_STREAMON: u64 = ioc(W, 18, std::mem::size_of::<libc::c_int>());
const VIDIOC_STREAMOFF: u64 = ioc(W, 19, std::mem::size_of::<libc::c_int>());

fn xioctl<T>(fd: &OwnedFd, req: u64, arg: &mut T) -> io::Result<()> {
    loop {
        // The request parameter type differs between libc flavours (c_ulong vs c_int).
        let r = unsafe { libc::ioctl(fd.as_raw_fd(), req as _, arg as *mut T) };
        if r != -1 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

struct Mapping {
    ptr: *mut libc::c_void,
    len: usize,
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr, self.len) };
    }
}

// The mapping is only accessed from the thread that owns the Device.
unsafe impl Send for Mapping {}

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub driver: String,
    pub card: String,
    pub bus: String,
}

/// An open V4L2 capture device that is streaming.
pub struct Device {
    fd: OwnedFd,
    maps: Vec<Mapping>,
    pub info: DeviceInfo,
}

impl Device {
    /// Opens `path`, sets `width`x`height` in `pixfmt` and starts streaming.
    pub fn open(path: &Path, width: u32, height: u32, pixfmt: u32) -> io::Result<Self> {
        let c = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
        let raw = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };

        let mut cap = Capability::default();
        xioctl(&fd, VIDIOC_QUERYCAP, &mut cap)?;
        let caps = if cap.capabilities & CAP_DEVICE_CAPS != 0 {
            cap.device_caps
        } else {
            cap.capabilities
        };
        if caps & CAP_VIDEO_CAPTURE == 0 || caps & CAP_STREAMING == 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("{} is not a streaming capture device", path.display()),
            ));
        }

        let mut fmt = Format {
            type_: BUF_TYPE_VIDEO_CAPTURE,
            fmt: FormatUnion { raw: [0; 200] },
        };
        fmt.fmt.pix = PixFormat {
            width,
            height,
            pixelformat: pixfmt,
            field: FIELD_NONE,
            ..Default::default()
        };
        xioctl(&fd, VIDIOC_S_FMT, &mut fmt)?;
        let got = unsafe { fmt.fmt.pix };
        if got.width != width || got.height != height || got.pixelformat != pixfmt {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "device refused {width}x{height}, offers {}x{}",
                    got.width, got.height
                ),
            ));
        }

        let mut req = RequestBuffers {
            count: 4,
            type_: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            ..Default::default()
        };
        xioctl(&fd, VIDIOC_REQBUFS, &mut req)?;
        if req.count < 2 {
            return Err(io::Error::other("driver granted fewer than 2 buffers"));
        }

        let mut maps = Vec::new();
        for index in 0..req.count {
            let mut b = Buffer {
                index,
                type_: BUF_TYPE_VIDEO_CAPTURE,
                memory: MEMORY_MMAP,
                ..Default::default()
            };
            xioctl(&fd, VIDIOC_QUERYBUF, &mut b)?;
            let len = b.length as usize;
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd.as_raw_fd(),
                    b.m as libc::off_t,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            maps.push(Mapping { ptr, len });
            xioctl(&fd, VIDIOC_QBUF, &mut b)?;
        }

        let mut ty: libc::c_int = BUF_TYPE_VIDEO_CAPTURE as _;
        xioctl(&fd, VIDIOC_STREAMON, &mut ty)?;

        Ok(Self {
            fd,
            maps,
            info: DeviceInfo {
                driver: cstr(&cap.driver),
                card: cstr(&cap.card),
                bus: cstr(&cap.bus_info),
            },
        })
    }

    /// Waits up to `timeout` for a frame and hands its bytes to `f`.
    /// Returns `Ok(None)` on timeout.
    pub fn next_frame<R>(
        &mut self,
        timeout: Duration,
        f: impl FnOnce(&[u8]) -> R,
    ) -> io::Result<Option<R>> {
        let mut pfd = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let r = unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as libc::c_int) };
        if r < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(None)
            } else {
                Err(e)
            };
        }
        if r == 0 {
            return Ok(None);
        }
        if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "device disconnected",
            ));
        }
        let mut b = Buffer {
            type_: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            ..Default::default()
        };
        match xioctl(&self.fd, VIDIOC_DQBUF, &mut b) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        }
        let m = &self.maps[b.index as usize];
        let used = (b.bytesused as usize).min(m.len);
        let data = unsafe { std::slice::from_raw_parts(m.ptr as *const u8, used) };
        let out = f(data);
        xioctl(&self.fd, VIDIOC_QBUF, &mut b)?;
        Ok(Some(out))
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let mut ty: libc::c_int = BUF_TYPE_VIDEO_CAPTURE as _;
        let _ = xioctl(&self.fd, VIDIOC_STREAMOFF, &mut ty);
        self.maps.clear();
    }
}
