//! The targets that read a device: `parttable`, `probe` (with the Mem/File
//! differential), `fatfs`, `luks`, `geli`.  Their input is a disk
//! (`device::Device`) after one mode byte:
//!
//!   bit 0  make the GPT checksums right first (`fix_gpt_crcs`), so a
//!          mutated table gets past them to what is behind them;
//!   rest   reserved (0).
//!
//! What each reads mirrors D9's units (holt/src/d9.rs `DEV_UNITS`), as
//! dump calls them.

use crate::device::Device;
use crate::finding::{first_difference, Finding, Verdict};
use crate::known;
use bko_holt::bytes::{ByteSource, FileSource};
use bko_holt::json::Value;
use bko_holt::probe::{self, Content};
use std::fmt::Write as _;

/// The device of a device target's input (mode byte, then the disk).
pub fn device(data: &[u8]) -> Device {
    let (mode, rest) = match data.split_first() {
        Some((&m, r)) => (m, r),
        None => (0, data),
    };
    let mut d = Device::decode(rest);
    if mode & 1 != 0 {
        d.fix_gpt_crcs();
    }
    d
}

/// A seed's input for a device target: the mode byte, then the sample.
pub fn seed_input(mode: u8, sample: &[u8]) -> Vec<u8> {
    let mut v = vec![mode];
    v.extend_from_slice(sample);
    v
}

fn content(c: Option<Content>) -> Option<String> {
    c.map(|c| {
        let extra = c.extra.as_ref().map(Value::compact);
        let j = probe::content_json(std::slice::from_ref(&c));
        format!("{} {extra:?}", j.compact())
    })
}

/// Bytes of the gap after the MBR that the boot code's report gets to see.
/// Dump looks through its first MiB for sectors that aren't zero, a byte at
/// a time: instrumented, that was 7 to 14 ms a sector size, over 90 % of an
/// input's time (a job ran 159 inputs a second).
#[cfg(feature = "overlay")]
const GAP_MAX: usize = 4 << 10;

/// A source whose long reads come back cut to `GAP_MAX`, as a disk's that
/// ends there do.
#[cfg(feature = "overlay")]
struct ShortReads<'a>(&'a dyn ByteSource);

#[cfg(feature = "overlay")]
impl ByteSource for ShortReads<'_> {
    fn size(&self) -> u64 {
        self.0.size()
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        self.0.read_at(offset, len.min(GAP_MAX))
    }
}

/// A disk's table as dump reports it (D9's `table`): the table, each
/// partition, the boot code (through the overlay) with the start of the
/// gap after the MBR.  Not printed: that is `json`'s.
fn report(t: &bko_holt::parttable::Table, s: &dyn ByteSource, ss: u64) {
    std::hint::black_box(t.header_json(ss, s.size() / ss));
    let ext = t.extents();
    for (n, _, _) in &ext {
        std::hint::black_box(t.partition_json(*n, ss).map(bko_holt::json::Obj::build));
    }
    #[cfg(feature = "overlay")]
    {
        let first = ext.iter().map(|e| e.1).filter(|&l| l > 0).min();
        std::hint::black_box(bko_holt::fuzz_api::bootcode_json(&ShortReads(s), ss, first));
    }
}

/// `parttable`: `parse_mbr` over the first sector, `read_table` at sector
/// sizes 512 and 4096, `read_gpt` where `read_table` didn't get a GPT from
/// it.  Oracle: no panic (and libFuzzer's limits).
pub fn parttable(data: &[u8]) -> Verdict {
    use bko_holt::parttable::{parse_mbr, read_gpt, read_table, Table};
    let d = device(data);
    let s = d.source();
    std::hint::black_box(parse_mbr(&s.read_at(0, 512)));
    for ss in [512, 4096] {
        let t = read_table(s.as_ref(), ss);
        if !matches!(t, Some(Table::Gpt { .. })) {
            std::hint::black_box(read_gpt(s.as_ref(), ss));
        }
        if let Some(t) = &t {
            report(t, s.as_ref(), ss);
        }
    }
    Ok(())
}

/// Everything a device's probes say, as dump would record it: every
/// probe's content (`probe_all`: an external XFS log's too), GELI's
/// metadata, and through the overlay a partition's boot code and a LUKS
/// header's size.
pub fn describe(s: &dyn ByteSource) -> String {
    let mut out = String::new();
    for c in probe::probe_all(s) {
        let _ = write!(out, "{} ", content(Some(c)).unwrap_or_default());
    }
    let _ = write!(
        out,
        "| geli {:?}",
        probe::geli::read(s).map(|m| format!("{} {:?} {:?} {}", m.details().build().compact(), m.flag_names(), m.slots(), m.auth()))
    );
    #[cfg(feature = "overlay")]
    {
        let _ = write!(out, "| pbc {:?}", bko_holt::fuzz_api::partition_boot_code(s));
        let luks = probe::luks::probe(s).map(|c| c.to_json());
        let _ = write!(out, "| luks {:?}", luks.as_ref().and_then(bko_holt::fuzz_api::luks_hdr_and_areas));
    }
    out
}

/// What one side said: its description, or the known panic it hit.
fn side(f: impl FnOnce() -> String) -> String {
    match known::catch(f) {
        Ok(s) => s,
        Err(known::KnownHit(i)) => format!("known panic #{i}"),
    }
}

/// D9's 2 TiB claim: the file read as a disk that big, whose bytes past
/// the file read as nothing.  Not compared (its end is elsewhere).
pub const BIG: u64 = 2 << 40;

/// `probe`: `probe_all` (and the other device readers) over `MemSource`
/// (`Sparse` for a big device) and over `FileSource` on the same bytes in
/// a sparse file, and over that file claiming 2 TiB.  Oracle: no panic;
/// Mem and File say the same (a known panic on both sides is the same).
pub fn probe(data: &[u8]) -> Verdict {
    let d = device(data);
    let mem = side(|| describe(d.source().as_ref()));
    let Ok(path) = d.to_file() else {
        return Ok(()); // no scratch room: the job's harness, not a finding
    };
    let file = match FileSource::open(&path) {
        Ok(f) => side(|| describe(&f)),
        Err(_) => return Ok(()),
    };
    if let Ok(f) = FileSource::open(&path) {
        let big = f.with_size(BIG.max(d.size));
        std::hint::black_box(side(|| describe(&big)));
    }
    if mem != file {
        let (at, a, b) = first_difference(&mem, &file);
        let what = mem[..at.min(mem.len())].rsplit('|').next().unwrap_or("").split_whitespace().next().unwrap_or("probe_all");
        return Err(Finding::new(
            "mem-file",
            what,
            "differs",
            "probe",
            format!("MemSource and FileSource differ at byte {at} of their reports (device {} bytes): mem ...{a}... file ...{b}...", d.size),
        ));
    }
    Ok(())
}

/// `fatfs`: `Volume::open`, a walk of its tree (`read_dir`, `read_file`'s
/// first 64 KiB, at most 256 entries, 4 deep) and `find`, as D9's
/// `fat_walk`; `fatfs::used`'s reading of the FATs.  Oracle: no panic.
pub fn fatfs(data: &[u8]) -> Verdict {
    use bko_holt::fatfs::{boot_ids, Entry, Volume};
    let d = device(data);
    let s = d.source();
    let mut out = format!("{:?}", boot_ids(&s.read_at(0, 512)));
    let Ok(v) = Volume::open(s.as_ref()) else { return Ok(()) };
    let _ = write!(out, "{:?} ", bko_holt::fatfs::used::used(s.as_ref()).map(|u| (u.allocated, u.bad, u.spans.len())));
    let _ = write!(out, "{:?} {:?}", v.serial_text(), v.dir_label());
    let mut stack: Vec<(Option<Entry>, u32)> = vec![(None, 0)];
    let mut seen = 0;
    while let Some((dir, depth)) = stack.pop() {
        match v.read_dir(dir.as_ref()) {
            Ok(es) => {
                for e in es {
                    seen += 1;
                    if seen > 256 {
                        break;
                    }
                    let _ = write!(out, " {}:{}", e.name, e.size);
                    if e.dir {
                        if depth < 4 {
                            stack.push((Some(e), depth + 1));
                        }
                    } else {
                        match v.read_file(&e, 1 << 16) {
                            Ok(b) => {
                                let _ = write!(out, "={}", b.len());
                            }
                            Err(x) => out.push_str(&x),
                        }
                    }
                }
            }
            Err(x) => out.push_str(&x),
        }
    }
    let _ = write!(out, " {:?}", v.find("EFI/BOOT/BOOTX64.EFI"));
    std::hint::black_box(out);
    Ok(())
}

/// `luks`: the LUKS probe and its header's JSON as dump keeps it, and
/// `luksheader`'s size of header and key areas (through the overlay).
/// Oracle: no panic.
pub fn luks(data: &[u8]) -> Verdict {
    let d = device(data);
    let s = d.source();
    if let Some(c) = probe::luks::probe(s.as_ref()) {
        let j = c.to_json();
        std::hint::black_box(j.compact());
        #[cfg(feature = "overlay")]
        std::hint::black_box(bko_holt::fuzz_api::luks_hdr_and_areas(&j));
    }
    Ok(())
}

/// `geli`: first byte even, the input is GELI metadata's bytes
/// (`probe::geli::decode`, then the probe over them as a device's last
/// sector); odd, JSON that `from_json` reads (a dump's `geli`).  Oracle: no
/// panic; what `decode` read, `from_json` of its own details reads back
/// the same way.
pub fn geli(data: &[u8]) -> Verdict {
    let (arm, rest) = crate::util::arm(data, 2);
    if arm == 0 {
        if let Some(m) = probe::geli::decode(rest) {
            let det = m.details().build();
            std::hint::black_box((m.flag_names(), m.slots(), m.auth()));
            if let Some(back) = probe::geli::from_json(&det) {
                let (a, b) = (m.details().build().compact(), back.details().build().compact());
                if a != b {
                    return Err(Finding::new("round-trip", "geli.details", "differs", "probe::geli", format!("decode's details {a} read back by from_json as {b}")));
                }
            }
        }
        // As a provider's last sector, where GELI keeps it.
        let n = rest.len().min(512);
        let mut v = vec![0u8; 1024];
        v[512..512 + n].copy_from_slice(&rest[..n]);
        let d = Device { size: v.len() as u64, pieces: vec![(0, v)] };
        std::hint::black_box(content(probe::geli::probe(d.source().as_ref())));
    } else {
        let t = crate::util::text(rest);
        if let Ok(v) = bko_holt::json::parse(&t) {
            if let Some(m) = probe::geli::from_json(&v) {
                std::hint::black_box((m.details().build().compact(), m.flag_names(), m.slots(), m.auth()));
            }
        }
    }
    Ok(())
}
