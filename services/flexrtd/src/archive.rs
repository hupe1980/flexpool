//! The 1-second archive: one CSV per reserve group and delivery day, in the PQ conditions' data
//! conventions (UTC, injection positive, MW with three decimals, status ON/OFF), per technical
//! unit — never per battery (033-afrr-loop/SR-008). When a day ends, the closed file's SHA-256 goes
//! into the core's signed journal (033-afrr-loop/SR-007). The PQ conditions ask for six weeks;
//! deleting older days is the operator's retention.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read as _, Write as _};
use std::path::{Path, PathBuf};

use flexpool_rt::{GroupDef, Row};
use serde::Serialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// kW as MW with three decimals, exactly (integers in, text out).
#[must_use]
pub fn mw(kw: i64) -> String {
    let sign = if kw < 0 { "-" } else { "" };
    let a = kw.unsigned_abs();
    format!("{sign}{}.{:03}", a / 1000, a % 1000)
}

/// A closed day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Closed {
    /// The delivery day.
    pub day: String,
    /// The reserve group.
    pub group: String,
    /// The file, relative to the archive.
    pub file: String,
    /// `sha256:<hex>` of its bytes.
    pub sha256: String,
    /// Its rows.
    pub rows: u64,
}

struct Open {
    day: String,
    file: BufWriter<File>,
    rows: u64,
}

/// The archive.
pub struct Archive {
    dir: PathBuf,
    units: BTreeMap<String, Vec<String>>,
    open: BTreeMap<String, Open>,
}

fn day_of(t: i64) -> Option<String> {
    OffsetDateTime::from_unix_timestamp(t)
        .ok()
        .and_then(|i| flexpool_core::BusinessDay::containing(i).ok())
        .map(|d| d.date().to_string())
}

/// The file of `group` on `day`, relative to the archive.
#[must_use]
pub fn file_of(day: &str, group: &str) -> String {
    format!("{day}/{group}.csv")
}

/// `sha256:<hex>` of a file.
///
/// # Errors
/// It cannot be read.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let mut out = String::from("sha256:");
    for b in h.finalize() {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

impl Archive {
    /// The archive in `dir`, created when missing.
    ///
    /// # Errors
    /// The directory cannot be created.
    pub fn open(dir: &Path, groups: &[GroupDef]) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            units: groups.iter().map(|g| (g.id.clone(), g.units())).collect(),
            open: BTreeMap::new(),
        })
    }

    fn header(units: &[String]) -> String {
        let mut h = String::from(
            "time_utc,mode,target_mw,setpoint_mw,low_mw,high_mw,operating_point_mw,actual_mw,reserve_mw,status",
        );
        for u in units {
            let _ = write!(h, ",{u}_mw");
        }
        h.push('\n');
        h
    }

    fn start(&self, day: &str, group: &str) -> std::io::Result<Open> {
        let path = self.dir.join(file_of(day, group));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let fresh = file.metadata()?.len() == 0;
        let rows = if fresh {
            0
        } else {
            // A restarted core continues the day's file.
            let text = std::fs::read_to_string(&path)?;
            u64::try_from(text.lines().count().saturating_sub(1)).unwrap_or(0)
        };
        let mut w = BufWriter::new(file);
        if fresh {
            let units = self.units.get(group).cloned().unwrap_or_default();
            w.write_all(Self::header(&units).as_bytes())?;
        }
        Ok(Open {
            day: day.to_owned(),
            file: w,
            rows,
        })
    }

    fn close(&mut self, group: &str) -> std::io::Result<Option<Closed>> {
        let Some(mut o) = self.open.remove(group) else {
            return Ok(None);
        };
        o.file.flush()?;
        o.file.get_ref().sync_all()?;
        let file = file_of(&o.day, group);
        let sha256 = sha256_file(&self.dir.join(&file))?;
        Ok(Some(Closed {
            day: o.day,
            group: group.to_owned(),
            file,
            sha256,
            rows: o.rows,
        }))
    }

    /// Appends one second's rows; the days that closed with it.
    ///
    /// # Errors
    /// A file that cannot be written.
    pub fn write(&mut self, rows: &[Row]) -> std::io::Result<Vec<Closed>> {
        let mut closed = Vec::new();
        for r in rows {
            let Some(day) = day_of(r.t) else { continue };
            if self.open.get(&r.group).is_some_and(|o| o.day != day)
                && let Some(c) = self.close(&r.group)?
            {
                closed.push(c);
            }
            if !self.open.contains_key(&r.group) {
                let o = self.start(&day, &r.group)?;
                self.open.insert(r.group.clone(), o);
            }
            let line = line(r);
            if let Some(o) = self.open.get_mut(&r.group) {
                o.file.write_all(line.as_bytes())?;
                o.file.flush()?;
                o.rows += 1;
            }
        }
        Ok(closed)
    }
}

fn opt(v: Option<i64>) -> String {
    v.map(mw).unwrap_or_default()
}

fn line(r: &Row) -> String {
    let time = OffsetDateTime::from_unix_timestamp(r.t)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default();
    let mut s = format!(
        "{time},{},{},{},{},{},{},{},{},{}",
        r.mode.name(),
        opt(r.target_kw),
        mw(r.setpoint_kw),
        mw(r.low_kw),
        mw(r.high_kw),
        mw(r.operating_kw),
        opt(r.actual_kw),
        opt(r.reserve_kw),
        if r.on { "ON" } else { "OFF" },
    );
    for u in &r.units_kw {
        s.push(',');
        s.push_str(&opt(*u));
    }
    s.push('\n');
    s
}
