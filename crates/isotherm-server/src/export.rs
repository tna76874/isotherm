//! `isotherm export`: turns a session into files any analysis tool reads.
//!
//! - `frames.npy`  NumPy array (N, 192, 256): uint16 raw (°C = raw/64 - 273.15)
//!                 or float32 °C with `--celsius`; flat-field applied unless
//!                 `--no-flatfield`.
//! - `frames.csv`  one row per frame: time and min/max/mean/centre temperature.
//! - `markers.csv` markers with the index of their frame in `frames.npy`.

use std::fs::File;
use std::io::{BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use isotherm_core::flatfield::FlatField;
use isotherm_core::{raw_to_celsius, record, ThermalFrame};

use crate::session::{self, local_time};

#[derive(clap::Args, Debug)]
pub struct ExportArgs {
    /// Session directory (or its id under <data>/sessions).
    pub session: PathBuf,
    /// Output directory; default <session>/export.
    #[arg(short, long)]
    pub out: Option<PathBuf>,
    /// Write float32 °C instead of uint16 raw.
    #[arg(long)]
    pub celsius: bool,
    /// Keep the halo: do not apply the session's flat-field.
    #[arg(long)]
    pub no_flatfield: bool,
    /// Keep only every n-th frame.
    #[arg(long, default_value_t = 1)]
    pub every: usize,
    /// Data directory, to resolve a bare session id.
    #[arg(long, default_value = "data")]
    pub data: PathBuf,
}

const NPY_HEADER: usize = 128;

fn npy_header(dtype: &str, n: usize, h: usize, w: usize) -> Vec<u8> {
    let dict =
        format!("{{'descr': '{dtype}', 'fortran_order': False, 'shape': ({n}, {h}, {w}), }}");
    let mut out = b"\x93NUMPY\x01\x00".to_vec();
    let len = NPY_HEADER - 10;
    out.extend_from_slice(&(len as u16).to_le_bytes());
    let mut d = dict.into_bytes();
    d.resize(len - 1, b' ');
    d.push(b'\n');
    out.extend_from_slice(&d);
    out
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn run(args: ExportArgs) -> Result<()> {
    println!("{}", export(&args)?);
    Ok(())
}

/// Writes the files; returns what was done, in one or two lines.
pub fn export(args: &ExportArgs) -> Result<String> {
    let dir = if args.session.join("session.json").is_file() {
        args.session.clone()
    } else {
        session::sessions_dir(&args.data).join(&args.session)
    };
    let meta =
        session::read_meta(&dir).with_context(|| format!("no session at {}", dir.display()))?;
    let markers = session::read_markers(&dir)?;
    let out = args.out.clone().unwrap_or_else(|| dir.join("export"));
    std::fs::create_dir_all(&out)?;

    let mut flatfields: Vec<(u32, FlatField)> = Vec::new();
    if !args.no_flatfield {
        for r in &meta.flatfields {
            let b = std::fs::read(dir.join(&r.file))?;
            let ff =
                FlatField::from_bytes(&b).with_context(|| format!("bad flat-field {}", r.file))?;
            flatfields.push((r.from_seq, ff));
        }
        flatfields.sort_by_key(|(s, _)| *s);
    }

    let reader = record::Reader::new(BufReader::new(File::open(dir.join("frames.isr"))?))?;
    let (w, h) = (reader.width, reader.height);
    let dtype = if args.celsius { "<f4" } else { "<u2" };

    let mut npy = BufWriter::new(File::create(out.join("frames.npy"))?);
    npy.write_all(&npy_header(dtype, 0, h, w))?;
    let mut csv = BufWriter::new(File::create(out.join("frames.csv"))?);
    writeln!(
        csv,
        "index,seq,time_ms,time,min_c,max_c,mean_c,center_c,min_x,min_y,max_x,max_y"
    )?;

    let every = args.every.max(1);
    let mut seqs: Vec<u32> = Vec::new();
    for (i, rec) in reader.enumerate() {
        let rec = rec?;
        if i % every != 0 {
            continue;
        }
        let ff = flatfields
            .iter()
            .rev()
            .find(|(from, _)| *from <= rec.seq)
            .map(|(_, f)| f);
        let frame: ThermalFrame = match ff {
            Some(ff) => ff.apply(&rec.frame),
            None => rec.frame,
        };
        if args.celsius {
            for &v in &frame.raw {
                npy.write_all(&raw_to_celsius(v).to_le_bytes())?;
            }
        } else {
            for &v in &frame.raw {
                npy.write_all(&v.to_le_bytes())?;
            }
        }
        let s = frame.stats();
        writeln!(
            csv,
            "{},{},{},{},{:.2},{:.2},{:.2},{:.2},{},{},{},{}",
            seqs.len(),
            rec.seq,
            rec.time_ms,
            local_time(rec.time_ms),
            s.min.celsius(),
            s.max.celsius(),
            s.mean_celsius(),
            s.center.celsius(),
            s.min.x,
            s.min.y,
            s.max.x,
            s.max.y
        )?;
        seqs.push(rec.seq);
    }
    if seqs.is_empty() {
        bail!("session has no frames");
    }
    let n = seqs.len();
    let mut f = npy.into_inner()?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&npy_header(dtype, n, h, w))?;
    csv.flush()?;

    let mut mcsv = BufWriter::new(File::create(out.join("markers.csv"))?);
    writeln!(mcsv, "frame_index,seq,time_ms,time,kind,label,note")?;
    for m in &markers {
        // The last exported frame at or before the marker.
        let idx = seqs.partition_point(|&s| s <= m.seq).saturating_sub(1);
        writeln!(
            mcsv,
            "{},{},{},{},{},{},{}",
            idx,
            m.seq,
            m.time_ms,
            m.time,
            csv_field(&m.kind),
            csv_field(&m.label),
            csv_field(&m.note)
        )?;
    }
    mcsv.flush()?;

    let mut msg = format!(
        "exported {n} frames ({}x{}, {}) and {} markers to {}",
        w,
        h,
        if args.celsius {
            "°C float32"
        } else {
            "raw uint16"
        },
        markers.len(),
        out.display()
    );
    if !flatfields.is_empty() {
        msg += &format!("\nflat-field correction applied ({} calibration(s))", flatfields.len());
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npy_header_is_aligned() {
        let h = npy_header("<u2", 12345, 192, 256);
        assert_eq!(h.len(), NPY_HEADER);
        assert_eq!(*h.last().unwrap(), b'\n');
    }
}
