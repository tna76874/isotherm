//! Session analysis for the web viewer: the same code as the server
//! (isotherm_core::analysis), compiled to WebAssembly. Plain exports, no
//! generated glue; `web/src/viewer/engine.worker.ts` is the other side.
//!
//! The page supplies `frames.isr` through three imports (module "env"):
//! `file_len() -> f64`, `read_at(offset: f64, ptr, len) -> i32` (bytes read,
//! negative on error) and `progress(bytes: f64)`. Results (JSON, frame
//! packets, error texts) are left in an output buffer: `out_ptr`/`out_len`.
//! Calls return ≥ 0 on success and −1 on error (text in the buffer).

use std::cell::RefCell;
use std::io;
use std::sync::Arc;

use isotherm_core::analysis::{self, Index, Source, TrackReq};
use isotherm_core::flatfield::FlatField;

#[cfg(target_arch = "wasm32")]
mod host {
    #[link(wasm_import_module = "env")]
    extern "C" {
        pub fn file_len() -> f64;
        pub fn read_at(offset: f64, ptr: *mut u8, len: u32) -> i32;
        pub fn progress(bytes: f64);
    }
}

/// Native builds (tests, `cargo build --workspace`): no file behind it.
#[cfg(not(target_arch = "wasm32"))]
mod host {
    pub unsafe fn file_len() -> f64 {
        0.0
    }
    pub unsafe fn read_at(_offset: f64, _ptr: *mut u8, _len: u32) -> i32 {
        -1
    }
    pub unsafe fn progress(_bytes: f64) {}
}

/// frames.isr as the page provides it.
struct Page;

impl Source for Page {
    fn len(&self) -> io::Result<u64> {
        Ok(unsafe { host::file_len() } as u64)
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let n = unsafe { host::read_at(offset as f64, buf.as_mut_ptr(), buf.len() as u32) };
        if n < 0 {
            Err(io::Error::other("could not read frames.isr"))
        } else {
            Ok(n as usize)
        }
    }
}

thread_local! {
    static INDEX: RefCell<Option<Index>> = const { RefCell::new(None) };
    static FLATFIELDS: RefCell<Vec<(u32, Arc<FlatField>)>> = const { RefCell::new(Vec::new()) };
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn out(bytes: Vec<u8>) -> i32 {
    OUT.with(|o| *o.borrow_mut() = bytes);
    0
}

fn fail(e: impl std::fmt::Display) -> i32 {
    out(e.to_string().into_bytes());
    -1
}

fn with_index(f: impl FnOnce(&mut Index) -> i32) -> i32 {
    INDEX.with(|i| match i.borrow_mut().as_mut() {
        Some(idx) => f(idx),
        None => fail("no session open"),
    })
}

/// # Safety
/// `ptr`/`len` must come from `alloc` and not be used after this call.
unsafe fn input(ptr: *mut u8, len: usize) -> Vec<u8> {
    Vec::from_raw_parts(ptr, len, len)
}

/// Memory for an input of `len` bytes; handed back by the call it is passed to.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut v = vec![0u8; len];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn out_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn out_len() -> usize {
    OUT.with(|o| o.borrow().len())
}

/// Opens the session behind the imports (reads the file header).
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn open() -> i32 {
    FLATFIELDS.with(|f| f.borrow_mut().clear());
    match Index::open(&Page) {
        Ok(idx) => {
            INDEX.with(|i| *i.borrow_mut() = Some(idx));
            0
        }
        Err(e) => fail(format!("frames.isr: {e}")),
    }
}

/// A halo correction (flatfield-<seq>.bin) that applies from frame `from_seq` on.
///
/// # Safety
/// `ptr`/`len` from `alloc`.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub unsafe extern "C" fn add_flatfield(from_seq: u32, ptr: *mut u8, len: usize) -> i32 {
    let bytes = input(ptr, len);
    match FlatField::from_bytes(&bytes) {
        Some(ff) => {
            FLATFIELDS.with(|f| f.borrow_mut().push((from_seq, Arc::new(ff))));
            0
        }
        None => fail("invalid flat-field"),
    }
}

/// Puts the corrections added so far into use.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn use_flatfields() -> i32 {
    let v = FLATFIELDS.with(|f| std::mem::take(&mut *f.borrow_mut()));
    with_index(|idx| {
        idx.set_flatfields(v);
        0
    })
}

/// Takes a stored index (from `index_bytes`) if it fits; 1 if taken.
///
/// # Safety
/// `ptr`/`len` from `alloc`.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub unsafe extern "C" fn load_index(ptr: *mut u8, len: usize, file_len: f64, flatfields: u32) -> i32 {
    let bytes = input(ptr, len);
    with_index(|idx| idx.load_bytes(&bytes, file_len as u64, flatfields as usize) as i32)
}

/// Reads the frames not indexed yet; returns the number of frames.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn refresh() -> i32 {
    with_index(|idx| match idx.refresh(&Page, |b| unsafe { host::progress(b as f64) }) {
        Ok(()) => idx.entries.len() as i32,
        Err(e) => fail(e),
    })
}

/// The index for storing (index.bin).
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn index_bytes(file_len: f64, flatfields: u32) -> i32 {
    with_index(|idx| out(idx.to_bytes(file_len as u64, flatfields as usize)))
}

/// Timeline JSON (as GET /api/sessions/{id}/timeline).
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn timeline(max: u32) -> i32 {
    let max = (max as usize).clamp(10, 20_000);
    with_index(|idx| out(serde_json::to_vec(&analysis::timeline(idx, max)).unwrap_or_default()))
}

/// Frame packet (as GET /api/sessions/{id}/frames/{i}).
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub extern "C" fn frame(i: u32, corrected: u32) -> i32 {
    with_index(|idx| match idx.frame(&Page, i as usize, corrected != 0) {
        Ok((e, f)) => out(isotherm_core::wire::encode(&f, e.seq, e.time_ms)),
        Err(e) => fail(e),
    })
}

/// Region series JSON (as POST /api/sessions/{id}/track), request JSON in.
///
/// # Safety
/// `ptr`/`len` from `alloc`.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub unsafe extern "C" fn track(ptr: *mut u8, len: usize) -> i32 {
    let bytes = input(ptr, len);
    let req: TrackReq = match serde_json::from_slice(&bytes) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    if req.rois.is_empty() || req.rois.len() > 32 {
        return fail("1 to 32 regions");
    }
    with_index(|idx| match analysis::track(idx, &Page, &req) {
        Ok(r) => out(serde_json::to_vec(&r).unwrap_or_default()),
        Err(e) => fail(e),
    })
}
