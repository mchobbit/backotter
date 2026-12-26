//! P6 tables: a generated disk (a dump's `partition_table` and
//! `partitions`, GPT or MBR) written by `load::writetable::plan` and read
//! back by `parttable::read_table` gives back its geometry: every
//! partition's number, LBAs, type, GUID, name and attributes, the primary
//! GPT and its backup good.  The host check (og2lib/props.py) reads the
//! same image with `sfdisk --json` and `sgdisk`.

use super::{hex, jstr, Gen};
use crate::finding::{Finding, Verdict};
use bko_holt::bytes::MemSource;
use bko_holt::json::Value;
use bko_holt::parttable::{read_table, GptBackup, Table};

const TYPES: &[&str] = &[
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "0fc63daf-8483-4772-8e79-3d69d8477de4",
    "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
    "21686148-6449-6e6f-744e-656564454649",
    "e6d6d379-f507-44c2-a23c-238f2a3df928",
    "516e7cba-6ecf-11d6-8ff8-00022d09712b",
];

/// One partition as generated: (number, start, end inclusive, type, uuid,
/// name, attributes).
type Part = (u64, u64, u64, String, String, String, u64);

pub struct Disk {
    pub gpt: bool,
    pub ss: u64,
    pub size: u64,
    pub parts: Vec<Part>,
    pub json: Value,
}

fn guid(g: &mut Gen) -> String {
    let h = hex(&(0..16).map(|_| g.byte()).collect::<Vec<_>>());
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn label(g: &mut Gen) -> String {
    let mut s = String::new();
    let mut units = 0;
    for _ in 0..g.len(36) {
        let c = g.char();
        let n = c.len_utf16();
        if c == '\0' || units + n > 36 {
            continue;
        }
        units += n;
        s.push(c);
    }
    s
}

/// Cuts K spans out of FIRST..=LAST, in order, each at least one sector.
fn spans(g: &mut Gen, first: u64, last: u64, k: usize) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut at = first;
    for _ in 0..k {
        if at > last {
            break;
        }
        let room = last - at + 1;
        let gap = if g.chance(96) { 0 } else { g.below(room.min(64) as usize) as u64 };
        let s = at + gap;
        if s > last {
            break;
        }
        let max = last - s + 1;
        let len = 1 + match g.byte() % 3 {
            0 => 0,
            1 => g.below(max.min(4096) as usize) as u64,
            _ => g.below(max as usize) as u64,
        };
        let len = len.min(max);
        out.push((s, s + len - 1));
        at = s + len;
    }
    out
}

pub fn gen_disk(g: &mut Gen) -> Disk {
    let gpt = g.byte() % 4 != 0;
    let ss: u64 = if g.chance(48) { 4096 } else { 512 };
    if gpt {
        let n: u64 = g.pick(&[128, 128, 128, 4, 56, 129, 256]);
        let esz: u64 = if g.chance(24) { 256 } else { 128 };
        let es = (n * esz).div_ceil(ss);
        let min = 2 + 2 * es + 2;
        let max_sectors = (8 << 20) / ss;
        let total = (min + g.below((max_sectors - min) as usize) as u64).max(min);
        let (first, last) = (2 + es, total - 2 - es);
        let k = g.below(6.min(n as usize) + 1);
        let mut nums: Vec<u64> = (1..=n).collect();
        let mut parts = Vec::new();
        let mut pj = Vec::new();
        for (s, e) in spans(g, first, last, k) {
            let num = if g.chance(200) { nums.remove(0) } else { nums.remove(g.below(nums.len())) };
            let ty = if g.chance(200) { g.pick(TYPES).to_string() } else { guid(g) };
            let (u, name, attr) = (guid(g), label(g), if g.chance(128) { 0 } else { g.edge_u64() });
            pj.push(Value::Obj(vec![
                ("number".into(), Value::UInt(num)),
                ("type".into(), Value::Str(ty.clone())),
                ("uuid".into(), Value::Str(u.clone())),
                ("start_lba".into(), Value::UInt(s)),
                ("end_lba".into(), Value::UInt(e)),
                ("partlabel".into(), Value::Str(name.clone())),
                ("attributes".into(), Value::UInt(attr)),
            ]));
            parts.push((num, s, e, ty, u, name, attr));
        }
        let table = Value::Obj(vec![
            ("type".into(), Value::Str("gpt".into())),
            ("sector_size".into(), Value::UInt(ss)),
            ("disk_guid".into(), Value::Str(guid(g))),
            ("entry_count".into(), Value::UInt(n)),
            ("entry_size".into(), Value::UInt(esz)),
        ]);
        let json = Value::Obj(vec![
            ("size_bytes".into(), Value::UInt(total * ss)),
            ("partition_table".into(), table),
            ("partitions".into(), Value::Arr(pj)),
        ]);
        return Disk { gpt, ss, size: total * ss, parts, json };
    }
    let total = 64 + g.below(((8 << 20) / ss - 64) as usize) as u64;
    let k = g.below(5);
    let mut parts = Vec::new();
    let mut pj = Vec::new();
    for (i, (s, e)) in spans(g, 1, total - 1, k).into_iter().enumerate() {
        let ty = g.pick(&[0x83u8, 0x82, 0x07, 0x0c, 0xef, 0xa5, 0x8e, 0xfd, 0x01]);
        let num = i as u64 + 1;
        pj.push(Value::Obj(vec![
            ("number".into(), Value::UInt(num)),
            ("type".into(), Value::Str(format!("0x{ty:02x}"))),
            ("start_lba".into(), Value::UInt(s)),
            ("sectors".into(), Value::UInt(e - s + 1)),
            ("bootable".into(), Value::Bool(g.chance(64))),
        ]));
        parts.push((num, s, e, format!("{ty:02x}"), String::new(), String::new(), 0));
    }
    let table = Value::Obj(vec![
        ("type".into(), Value::Str("dos".into())),
        ("sector_size".into(), Value::UInt(ss)),
        ("disk_signature".into(), Value::Str(format!("0x{:08x}", g.u32()))),
    ]);
    let json = Value::Obj(vec![
        ("size_bytes".into(), Value::UInt(total * ss)),
        ("partition_table".into(), table),
        ("partitions".into(), Value::Arr(pj)),
    ]);
    Disk { gpt: false, ss, size: total * ss, parts, json }
}

/// The image `plan` writes for D (in memory).
pub fn image(d: &Disk) -> Result<Vec<u8>, String> {
    let w = bko_holt::load::writetable::plan(&d.json, d.size)?;
    let mut img = vec![0u8; usize::try_from(d.size).map_err(|e| e.to_string())?];
    for (off, b) in w {
        let o = usize::try_from(off).map_err(|e| e.to_string())?;
        img.get_mut(o..o + b.len()).ok_or("a write past the device")?.copy_from_slice(&b);
    }
    Ok(img)
}

fn fail(path: &str, class: &str, detail: String) -> Verdict {
    Err(Finding::new("round-trip", path, class, "load::writetable", detail))
}

/// D's image read back: the geometry D was made with.
pub fn check(d: &Disk, img: Vec<u8>) -> Verdict {
    let kind = if d.gpt { "gpt" } else { "mbr" };
    let t = read_table(&MemSource(img), d.ss);
    if !d.gpt && d.parts.is_empty() && t.is_none() {
        return Ok(()); // an MBR of no partition and no boot code: no table, as blkid says
    }
    let Some(t) = t else {
        return fail("tables.read", kind, format!("read_table finds no table on what plan wrote for {}", d.json.compact()));
    };
    match (&t, d.gpt) {
        (Table::Gpt { gpt, .. }, true) => {
            if !gpt.primary_ok {
                return fail("tables.gpt.primary", kind, format!("the primary GPT plan wrote reads bad: {}", d.json.compact()));
            }
            if gpt.backup != GptBackup::Ok {
                return fail("tables.gpt.backup", kind, format!("the backup GPT reads {:?}: {}", gpt.backup, d.json.compact()));
            }
            if gpt.parts.len() != d.parts.len() {
                return fail("tables.gpt.parts", kind, format!("{} partitions written, {} read: {}", d.parts.len(), gpt.parts.len(), d.json.compact()));
            }
            for (n, s, e, ty, u, name, attr) in &d.parts {
                let Some(p) = gpt.parts.iter().find(|p| u64::from(p.number) == *n) else {
                    return fail("tables.gpt.parts[0].number", kind, format!("partition {n} not read back"));
                };
                let got = (p.first_lba, p.last_lba, p.type_guid.to_lowercase(), p.uuid.to_lowercase(), p.name.clone(), p.attributes);
                let want = (*s, *e, ty.to_lowercase(), u.to_lowercase(), name.clone(), *attr);
                if got != want {
                    let f = ["start_lba", "end_lba", "type", "uuid", "partlabel", "attributes"];
                    let i = [got.0 != want.0, got.1 != want.1, got.2 != want.2, got.3 != want.3, got.4 != want.4, got.5 != want.5].iter().position(|x| *x).unwrap_or(0);
                    return fail(&format!("tables.gpt.parts[0].{}", f[i]), kind, format!("partition {n}: wrote {want:?}, read {got:?}"));
                }
            }
            Ok(())
        }
        (Table::Mbr(m), false) => {
            let read: Vec<_> = m.parts.iter().map(|p| (u64::from(p.number), p.start, p.start + p.sectors - 1, format!("{:02x}", p.ptype))).collect();
            let want: Vec<_> = d.parts.iter().map(|p| (p.0, p.1, p.2, p.3.clone())).collect();
            if read != want {
                return fail("tables.mbr.parts", kind, format!("wrote {want:?}, read {read:?}"));
            }
            Ok(())
        }
        _ => fail("tables.kind", kind, format!("a {kind} written, the other kind read: {}", d.json.compact())),
    }
}

/// P6 in-process.
pub fn tables(data: &[u8]) -> Verdict {
    let d = gen_disk(&mut Gen::new(data));
    match image(&d) {
        Ok(img) => check(&d, img),
        Err(e) => fail("tables.plan", if d.gpt { "gpt" } else { "mbr" }, format!("plan refuses a table it should write ({e}): {}", d.json.compact())),
    }
}

/// A P6 host case: the image written to PATH (sparse: only plan's writes),
/// its disk JSON and whether the in-process check passed.
pub fn case(g: &mut Gen, path: &std::path::Path) -> Result<String, String> {
    use std::io::{Seek as _, SeekFrom, Write as _};
    let d = gen_disk(g);
    let w = bko_holt::load::writetable::plan(&d.json, d.size);
    let inproc = match &w {
        Ok(_) => match image(&d).and_then(|img| check(&d, img).map_err(|f| f.to_string())) {
            Ok(()) => "null".to_string(),
            Err(e) => jstr(&e),
        },
        Err(e) => jstr(&format!("plan: {e}")),
    };
    if let Ok(w) = &w {
        let mut f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        f.set_len(d.size).map_err(|e| e.to_string())?;
        for (off, b) in w {
            f.seek(SeekFrom::Start(*off)).map_err(|e| e.to_string())?;
            f.write_all(b).map_err(|e| e.to_string())?;
        }
    }
    Ok(format!(
        "{{\"img\":{},\"gpt\":{},\"ss\":{},\"size\":{},\"disk\":{},\"inproc\":{inproc}}}",
        jstr(&path.to_string_lossy()),
        d.gpt,
        d.ss,
        d.size,
        d.json.compact()
    ))
}
