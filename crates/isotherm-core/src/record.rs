//! Recording file format (`frames.isr`): lossless, compressed raw frames.
//!
//! File header (16 bytes, little-endian): magic `ISR1`, u16 width, u16 height,
//! u32 codec (1 = delta + byte planes + LZ4 block), u32 reserved.
//!
//! Then one record per frame: u32 payload length, u32 sequence number,
//! u64 capture time (ms since Unix epoch), payload.
//!
//! Payload: the raw values are delta-coded along the row-major scan
//! (wrapping u16), split into a low-byte and a high-byte plane, and compressed
//! with LZ4 (`lz4_flex` size-prepended block). A truncated last record (power
//! loss mid-write) is ignored by the reader.

use std::io::{self, Read, Write};

use crate::ThermalFrame;

pub const MAGIC: &[u8; 4] = b"ISR1";
pub const CODEC_DELTA_PLANES_LZ4: u32 = 1;

pub fn encode_payload(raw: &[u16]) -> Vec<u8> {
    let n = raw.len();
    let mut planes = vec![0u8; n * 2];
    let mut prev = 0u16;
    for (i, &v) in raw.iter().enumerate() {
        let d = v.wrapping_sub(prev);
        prev = v;
        planes[i] = d as u8;
        planes[n + i] = (d >> 8) as u8;
    }
    lz4_flex::compress_prepend_size(&planes)
}

pub fn decode_payload(payload: &[u8], len: usize) -> Option<Vec<u16>> {
    let planes = lz4_flex::decompress_size_prepended(payload).ok()?;
    if planes.len() != len * 2 {
        return None;
    }
    let mut out = Vec::with_capacity(len);
    let mut prev = 0u16;
    for i in 0..len {
        let d = planes[i] as u16 | (planes[len + i] as u16) << 8;
        prev = prev.wrapping_add(d);
        out.push(prev);
    }
    Some(out)
}

pub struct Writer<W: Write> {
    inner: W,
    width: usize,
    height: usize,
    pub frames: u64,
    pub bytes: u64,
}

impl<W: Write> Writer<W> {
    pub fn new(mut inner: W, width: usize, height: usize) -> io::Result<Self> {
        inner.write_all(MAGIC)?;
        inner.write_all(&(width as u16).to_le_bytes())?;
        inner.write_all(&(height as u16).to_le_bytes())?;
        inner.write_all(&CODEC_DELTA_PLANES_LZ4.to_le_bytes())?;
        inner.write_all(&0u32.to_le_bytes())?;
        Ok(Self {
            inner,
            width,
            height,
            frames: 0,
            bytes: 16,
        })
    }

    pub fn write(&mut self, frame: &ThermalFrame, seq: u32, time_ms: u64) -> io::Result<()> {
        if frame.width != self.width || frame.height != self.height {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "frame size changed",
            ));
        }
        let payload = encode_payload(&frame.raw);
        self.inner
            .write_all(&(payload.len() as u32).to_le_bytes())?;
        self.inner.write_all(&seq.to_le_bytes())?;
        self.inner.write_all(&time_ms.to_le_bytes())?;
        self.inner.write_all(&payload)?;
        self.frames += 1;
        self.bytes += 16 + payload.len() as u64;
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }

    pub fn into_inner(self) -> W {
        self.inner
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub seq: u32,
    pub time_ms: u64,
    pub frame: ThermalFrame,
}

pub struct Reader<R: Read> {
    inner: R,
    pub width: usize,
    pub height: usize,
}

impl<R: Read> Reader<R> {
    pub fn new(mut inner: R) -> io::Result<Self> {
        let mut h = [0u8; 16];
        inner.read_exact(&mut h)?;
        if &h[0..4] != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not an Isotherm recording",
            ));
        }
        let codec = u32::from_le_bytes(h[8..12].try_into().unwrap());
        if codec != CODEC_DELTA_PLANES_LZ4 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown codec {codec}"),
            ));
        }
        Ok(Self {
            inner,
            width: u16::from_le_bytes([h[4], h[5]]) as usize,
            height: u16::from_le_bytes([h[6], h[7]]) as usize,
        })
    }
}

/// One record as stored, payload still compressed.
pub struct RawRecord {
    pub seq: u32,
    pub time_ms: u64,
    pub payload: Vec<u8>,
}

impl RawRecord {
    /// Bytes the record takes in the file.
    pub fn stored_len(&self) -> u64 {
        16 + self.payload.len() as u64
    }

    pub fn decode(&self, width: usize, height: usize) -> io::Result<Record> {
        match decode_payload(&self.payload, width * height) {
            Some(raw) => Ok(Record {
                seq: self.seq,
                time_ms: self.time_ms,
                frame: ThermalFrame { width, height, raw },
            }),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("corrupt frame {}", self.seq),
            )),
        }
    }
}

/// Reads the next record at the current position. `Ok(None)` at the end of
/// the file and for an incomplete record (still being written, or cut off).
pub fn read_raw<R: Read>(r: &mut R) -> io::Result<Option<RawRecord>> {
    let mut h = [0u8; 16];
    match r.read_exact(&mut h) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(h[0..4].try_into().unwrap()) as usize;
    if len > 4 << 20 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "implausible record length",
        ));
    }
    let seq = u32::from_le_bytes(h[4..8].try_into().unwrap());
    let time_ms = u64::from_le_bytes(h[8..16].try_into().unwrap());
    let mut payload = vec![0u8; len];
    match r.read_exact(&mut payload) {
        Ok(()) => Ok(Some(RawRecord {
            seq,
            time_ms,
            payload,
        })),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    }
}

/// Length of the file header; the first record starts here.
pub const HEADER_LEN: u64 = 16;

impl<R: Read> Iterator for Reader<R> {
    type Item = io::Result<Record>;

    fn next(&mut self) -> Option<Self::Item> {
        match read_raw(&mut self.inner) {
            Ok(Some(raw)) => Some(raw.decode(self.width, self.height)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth;

    #[test]
    fn roundtrip_and_compresses() {
        let mut w = Writer::new(Vec::new(), crate::WIDTH, crate::HEIGHT).unwrap();
        let frames: Vec<_> = (0..5).map(|i| synth::frame(i as f32)).collect();
        for (i, f) in frames.iter().enumerate() {
            w.write(f, i as u32, 1000 + i as u64).unwrap();
        }
        let per_frame = w.bytes as f32 / 5.0;
        let buf = w.into_inner();
        assert!(
            per_frame < (crate::WIDTH * crate::HEIGHT * 2) as f32 * 0.6,
            "{per_frame} B/frame"
        );

        let r = Reader::new(buf.as_slice()).unwrap();
        let back: Vec<_> = r.map(Result::unwrap).collect();
        assert_eq!(back.len(), 5);
        assert_eq!(back[3].seq, 3);
        assert_eq!(back[3].time_ms, 1003);
        assert_eq!(back[3].frame.raw, frames[3].raw);
    }

    #[test]
    fn ignores_truncated_tail() {
        let mut w = Writer::new(Vec::new(), crate::WIDTH, crate::HEIGHT).unwrap();
        w.write(&synth::frame(0.0), 0, 0).unwrap();
        w.write(&synth::frame(1.0), 1, 0).unwrap();
        let mut buf = w.into_inner();
        buf.truncate(buf.len() - 10);
        assert_eq!(Reader::new(buf.as_slice()).unwrap().count(), 1);
    }
}
