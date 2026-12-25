//! LVM's text format, as in a PV's metadata area and in `/etc/lvm/backup`,
//! parsed into JSON.  Text in, JSON out, and no `use crate::` but `json`:
//! mondo/ takes this file by its path, as it does json.rs.

use crate::json::{Obj, Value};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(Value),
    Punct(char),
}

fn tokenize(text: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let c: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            ' ' | '\t' | '\n' | '\r' => i += 1,
            '#' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '{' | '}' | '[' | ']' | '=' | ',' => {
                out.push(Tok::Punct(ch));
                i += 1;
            }
            '"' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match c.get(i) {
                        None => return Err("unterminated string".into()),
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some('\\') => {
                            if let Some(&n) = c.get(i + 1) {
                                s.push(n);
                            }
                            i += 2;
                        }
                        Some(&x) => {
                            s.push(x);
                            i += 1;
                        }
                    }
                }
                out.push(Tok::Str(s));
            }
            _ if ch.is_alphanumeric() || "_.+-/".contains(ch) => {
                let start = i;
                while i < c.len() && (c[i].is_alphanumeric() || "_.+-/".contains(c[i])) {
                    i += 1;
                }
                let t: String = c[start..i].iter().collect();
                // Names may be all digits (a VG or LV called "100"): only a
                // word where a value stands, and that parses whole, is a
                // number.
                let value = matches!(out.last(), Some(Tok::Punct('=' | '[' | ',')));
                let num = if value && t.starts_with(|x: char| x.is_ascii_digit() || x == '-') {
                    t.parse::<i64>()
                        .map(|n| {
                            if n >= 0 {
                                Value::UInt(n as u64)
                            } else {
                                Value::Int(n)
                            }
                        })
                        .ok()
                        .or_else(|| {
                            t.parse::<f64>()
                                .ok()
                                .filter(|f| f.is_finite())
                                .map(Value::Float)
                        })
                } else {
                    None
                };
                out.push(match num {
                    Some(n) => Tok::Num(n),
                    None => Tok::Ident(t),
                });
            }
            _ => return Err(format!("unexpected character {ch:?}")),
        }
    }
    Ok(out)
}

/// Parses LVM metadata text ("name { key = value ... }", arrays in [ ]) into
/// JSON objects, keys in their order.
pub fn parse_config(text: &str) -> Result<Value, String> {
    let toks = tokenize(text)?;
    let mut i = 0;
    let v = section_body(&toks, &mut i, 0)?;
    if i != toks.len() {
        return Err("unexpected '}'".into());
    }
    Ok(v)
}

/// How deeply sections and arrays may nest, together: LVM writes sections a
/// few deep and arrays one deep, so only crafted text comes near it.
const MAX_DEPTH: usize = 64;

fn section_body(t: &[Tok], i: &mut usize, depth: usize) -> Result<Value, String> {
    if depth > MAX_DEPTH {
        return Err("nested too deeply".into());
    }
    let mut o = Obj::new();
    while *i < t.len() {
        let key = match &t[*i] {
            Tok::Punct('}') => break,
            Tok::Ident(k) | Tok::Str(k) => k.clone(),
            other => return Err(format!("expected a name, found {other:?}")),
        };
        *i += 1;
        match t.get(*i) {
            Some(Tok::Punct('{')) => {
                *i += 1;
                let v = section_body(t, i, depth + 1)?;
                if t.get(*i) != Some(&Tok::Punct('}')) {
                    return Err(format!("section {key} not closed"));
                }
                *i += 1;
                o.put(&key, v);
            }
            Some(Tok::Punct('=')) => {
                *i += 1;
                let v = value(t, i, depth)?;
                o.put(&key, v);
            }
            _ => return Err(format!("expected '=' or '{{' after {key}")),
        }
    }
    Ok(o.build())
}

/// The value at `t[*i]`, an array's items read to the same depth limit as
/// sections (its `depth` counts both).
fn value(t: &[Tok], i: &mut usize, depth: usize) -> Result<Value, String> {
    if depth > MAX_DEPTH {
        return Err("nested too deeply".into());
    }
    let v = match t.get(*i) {
        Some(Tok::Str(s)) => Value::Str(s.clone()),
        Some(Tok::Num(n)) => n.clone(),
        Some(Tok::Ident(s)) => Value::Str(s.clone()),
        Some(Tok::Punct('[')) => {
            *i += 1;
            let mut a = Vec::new();
            loop {
                match t.get(*i) {
                    Some(Tok::Punct(']')) => break,
                    None => return Err("array not closed".into()),
                    _ => {}
                }
                a.push(value(t, i, depth + 1)?);
                match t.get(*i) {
                    Some(Tok::Punct(',')) => *i += 1,
                    Some(Tok::Punct(']')) => {}
                    _ => return Err("expected ',' or ']'".into()),
                }
            }
            Value::Arr(a)
        }
        other => return Err(format!("expected a value, found {other:?}")),
    };
    *i += 1;
    Ok(v)
}

/// The volume group in parsed metadata: the one top-level section that has
/// an id and a seqno.
pub fn vg_summary(cfg: &Value) -> Option<Value> {
    let (name, vg) = cfg
        .as_object()?
        .iter()
        .find(|(_, v)| v.get("id").is_some() && v.get("seqno").is_some())?;
    let u = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
    // A size in bytes, unknown (null) when it doesn't fit: the numbers come
    // off the disk, and load would write a wrapped one into the VG.
    let bytes = |sectors: Option<u64>| sectors.and_then(|s| s.checked_mul(512));
    let extent_sectors = u(vg, "extent_size").unwrap_or(0);
    let mut pvs = Vec::new();
    if let Some(Value::Obj(list)) = vg.get("physical_volumes") {
        for (pn, pv) in list {
            pvs.push(
                Obj::new()
                    .set("name", pn.as_str())
                    .set("id", pv.get("id").cloned().unwrap_or(Value::Null))
                    .set(
                        "device_hint",
                        pv.get("device").cloned().unwrap_or(Value::Null),
                    )
                    .set("dev_size_bytes", bytes(u(pv, "dev_size")))
                    .set("pe_start_bytes", bytes(u(pv, "pe_start")))
                    .set("pe_count", u(pv, "pe_count"))
                    .set(
                        "status",
                        pv.get("status").cloned().unwrap_or(Value::Arr(vec![])),
                    )
                    .build(),
            );
        }
    }
    let mut lvs = Vec::new();
    if let Some(Value::Obj(list)) = vg.get("logical_volumes") {
        for (ln, lv) in list {
            let mut segs = Vec::new();
            let mut extents = Some(0u64);
            for (k, seg) in lv.as_object().into_iter().flatten() {
                if k.starts_with("segment") && seg.as_object().is_some() {
                    let n = u(seg, "extent_count").unwrap_or(0);
                    extents = extents.and_then(|e| e.checked_add(n));
                    segs.push(seg.clone());
                }
            }
            lvs.push(
                Obj::new()
                    .set("name", ln.as_str())
                    .set("id", lv.get("id").cloned().unwrap_or(Value::Null))
                    .set(
                        "status",
                        lv.get("status").cloned().unwrap_or(Value::Arr(vec![])),
                    )
                    .set(
                        "flags",
                        lv.get("flags").cloned().unwrap_or(Value::Arr(vec![])),
                    )
                    .set(
                        "size_bytes",
                        bytes(extents.and_then(|e| e.checked_mul(extent_sectors))),
                    )
                    .set(
                        "creation_host",
                        lv.get("creation_host").cloned().unwrap_or(Value::Null),
                    )
                    .set(
                        "creation_time",
                        lv.get("creation_time").cloned().unwrap_or(Value::Null),
                    )
                    // Only where the LV has tags (load's vgcfgrestore puts
                    // them back; its lvcreate of a thin LV adds them).
                    .set_some(
                        "tags",
                        lv.get("tags")
                            .filter(|t| t.as_array().is_some_and(|a| !a.is_empty()))
                            .cloned(),
                    )
                    .set("segments", segs)
                    .build(),
            );
        }
    }
    Some(
        Obj::new()
            .set("name", name.as_str())
            .set("id", vg.get("id").cloned().unwrap_or(Value::Null))
            .set("seqno", u(vg, "seqno"))
            .set("format", vg.get("format").cloned().unwrap_or(Value::Null))
            .set(
                "status",
                vg.get("status").cloned().unwrap_or(Value::Arr(vec![])),
            )
            .set(
                "flags",
                vg.get("flags").cloned().unwrap_or(Value::Arr(vec![])),
            )
            // Only where the group has tags (load's vgcfgrestore puts them
            // back, as the LVs').
            .set_some(
                "tags",
                vg.get("tags")
                    .filter(|t| t.as_array().is_some_and(|a| !a.is_empty()))
                    .cloned(),
            )
            .set("extent_size_bytes", bytes(Some(extent_sectors)))
            .set("max_lv", u(vg, "max_lv"))
            .set("max_pv", u(vg, "max_pv"))
            .set("metadata_copies", u(vg, "metadata_copies"))
            .set("physical_volumes", pvs)
            .set("logical_volumes", lvs)
            .set(
                "creation_host",
                cfg.get("creation_host").cloned().unwrap_or(Value::Null),
            )
            .set(
                "creation_time",
                cfg.get("creation_time").cloned().unwrap_or(Value::Null),
            )
            .build(),
    )
}

#[cfg(test)]
pub(crate) mod sample {
    pub const METADATA: &str = r#"vg0 {
id = "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv"
seqno = 4
format = "lvm2"			# informational
status = ["RESIZEABLE", "READ", "WRITE"]
flags = []
extent_size = 8192		# 4 Megabytes
max_lv = 0
max_pv = 0
metadata_copies = 0

physical_volumes {

pv0 {
id = "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff"
device = "/dev/vda5"	# Hint only

status = ["ALLOCATABLE"]
flags = []
dev_size = 31455232	# 15 Gigabytes
pe_start = 2048
pe_count = 3839	# 14.9961 Gigabytes
}
}

logical_volumes {

root {
id = "r00t00-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = 1762300000	# 2025-11-05 00:00:00 +0000
creation_host = "debian"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 3000	# 11.7188 Gigabytes

type = "striped"
stripe_count = 1	# linear

stripes = [
"pv0", 0
]
}
}

swap_1 {
id = "sw4p00-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = 1762300001
creation_host = "debian"
segment_count = 2

segment1 {
start_extent = 0
extent_count = 200

type = "striped"
stripe_count = 1

stripes = [
"pv0", 3000
]
}
segment2 {
start_extent = 200
extent_count = 39

type = "striped"
stripe_count = 1

stripes = [
"pv0", 3200
]
}
}
}

}
# Generated by LVM2 version 2.03.31(2) (2025-02-27): Wed Nov  5 00:00:01 2025

contents = "Text Format Volume Group"
version = 1

description = "Created *after* executing 'lvcreate'"

creation_host = "debian"	# Linux debian 6.12.48+deb13-amd64 #1 SMP PREEMPT_DYNAMIC Debian 6.12.48-1 x86_64
creation_time = 1762300001	# Wed Nov  5 00:00:01 2025
"#;

    /// Vanilla OS 3's VG `vos-root` (docs/design/vanillaos.md), as LVM
    /// writes it after the installer's make-thin-pool: the linear `init`
    /// (1 GiB), the thin pool `root` (data 19 GiB in `root_tdata`, metadata
    /// 1 GiB in `root_tmeta`, the 1 GiB `lvol0_pmspare`), and the thin LVs
    /// `root-a` and `root-b`, 19 GiB virtual each.  The hidden LVs have no
    /// VISIBLE in their status.  Its PV is `pv()`'s (Hc7n2m-...).
    pub const THIN: &str = r#"vos-root {
id = "VoSr00-tAAA-BBBB-CCCC-DDDD-EEEE-FFFFFF"
seqno = 9
format = "lvm2"			# informational
status = ["RESIZEABLE", "READ", "WRITE"]
flags = []
extent_size = 8192		# 4 Megabytes
max_lv = 0
max_pv = 0
metadata_copies = 0

physical_volumes {

pv0 {
id = "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff"
device = "/dev/vda3"	# Hint only

status = ["ALLOCATABLE"]
flags = []
dev_size = 46348288	# 22.1006 Gigabytes
pe_start = 2048
pe_count = 5657	# 22.0977 Gigabytes
}
}

logical_volumes {

init {
id = "1n1t00-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = 1762300000	# 2025-11-05 00:00:00 +0000
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 256	# 1024 Megabytes

type = "striped"
stripe_count = 1	# linear

stripes = [
"pv0", 0
]
}
}

root {
id = "p00l00-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = 1762300001
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 4864	# 19 Gigabytes

type = "thin-pool"
metadata = "root_tmeta"
pool = "root_tdata"
transaction_id = 2
chunk_size = 128	# 64 Kilobytes
discards = "passdown"
zero_new_blocks = 1
}
}

root-a {
id = "r00ta0-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = 1762300002
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 4864	# 19 Gigabytes

type = "thin"
thin_pool = "root"
transaction_id = 0
device_id = 1
}
}

root-b {
id = "r00tb0-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE", "VISIBLE"]
flags = []
creation_time = 1762300003
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 4864	# 19 Gigabytes

type = "thin"
thin_pool = "root"
transaction_id = 1
device_id = 2
}
}

lvol0_pmspare {
id = "sp4re0-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE"]
flags = []
creation_time = 1762300001
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 256	# 1024 Megabytes

type = "striped"
stripe_count = 1	# linear

stripes = [
"pv0", 256
]
}
}

root_tmeta {
id = "tm3ta0-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE"]
flags = []
creation_time = 1762300000
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 256	# 1024 Megabytes

type = "striped"
stripe_count = 1	# linear

stripes = [
"pv0", 512
]
}
}

root_tdata {
id = "td4ta0-aaaa-bbbb-cccc-dddd-eeee-ffffff"
status = ["READ", "WRITE"]
flags = []
creation_time = 1762300000
creation_host = "vanilla"
segment_count = 1

segment1 {
start_extent = 0
extent_count = 4864	# 19 Gigabytes

type = "striped"
stripe_count = 1	# linear

stripes = [
"pv0", 768
]
}
}
}

}
# Generated by LVM2 version 2.03.31(2) (2025-02-27): Wed Nov  5 00:00:03 2025

contents = "Text Format Volume Group"
version = 1

description = "Created *after* executing 'lvcreate -n root-b -V 19456M --thinpool vos-root/root'"

creation_host = "vanilla"	# Linux vanilla 6.17.8-amd64 x86_64
creation_time = 1762300003	# Wed Nov  5 00:00:03 2025
"#;

    /// `thin_vg`: THIN as the dump has it (`vg_summary`'s JSON).
    pub fn thin_vg() -> crate::json::Value {
        super::vg_summary(&super::parse_config(THIN).unwrap()).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::sample::*;
    use super::*;

    #[test]
    fn parses_installer_metadata() {
        let cfg = parse_config(METADATA).unwrap();
        assert_eq!(cfg.at(&["vg0", "seqno"]).and_then(Value::as_u64), Some(4));
        assert_eq!(
            cfg.at(&["vg0", "status", "1"]).and_then(Value::as_str),
            Some("READ")
        );
        assert_eq!(
            cfg.at(&["vg0", "logical_volumes", "root", "segment1", "stripes", "0"])
                .and_then(Value::as_str),
            Some("pv0")
        );
        assert_eq!(
            cfg.get("contents").and_then(Value::as_str),
            Some("Text Format Volume Group")
        );
        let vg = vg_summary(&cfg).unwrap();
        assert_eq!(vg.get("name").and_then(Value::as_str), Some("vg0"));
        assert_eq!(
            vg.get("extent_size_bytes").and_then(Value::as_u64),
            Some(4 << 20)
        );
        assert_eq!(
            vg.at(&["physical_volumes", "0", "pe_start_bytes"])
                .and_then(Value::as_u64),
            Some(1 << 20)
        );
        assert_eq!(
            vg.at(&["physical_volumes", "0", "device_hint"])
                .and_then(Value::as_str),
            Some("/dev/vda5")
        );
        assert_eq!(
            vg.at(&["logical_volumes", "0", "name"])
                .and_then(Value::as_str),
            Some("root")
        );
        assert_eq!(
            vg.at(&["logical_volumes", "0", "size_bytes"])
                .and_then(Value::as_u64),
            Some(3000 * (4 << 20))
        );
        assert_eq!(
            vg.at(&["logical_volumes", "1", "size_bytes"])
                .and_then(Value::as_u64),
            Some(239 * (4 << 20))
        );
        assert_eq!(
            vg.at(&["logical_volumes", "1", "segments", "1", "start_extent"])
                .and_then(Value::as_u64),
            Some(200)
        );
        assert_eq!(
            vg.get("creation_host").and_then(Value::as_str),
            Some("debian")
        );
    }

    /// A thin pool's and its thin LVs' segments come through with their own
    /// keys, and the hidden LVs keep their status (no VISIBLE).
    #[test]
    fn parses_thin_metadata() {
        let vg = thin_vg();
        assert_eq!(vg.get("name").and_then(Value::as_str), Some("vos-root"));
        let lvs = vg.get("logical_volumes").and_then(Value::as_array).unwrap();
        let names: Vec<&str> = lvs
            .iter()
            .filter_map(|l| l.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(
            names,
            vec![
                "init",
                "root",
                "root-a",
                "root-b",
                "lvol0_pmspare",
                "root_tmeta",
                "root_tdata"
            ]
        );
        let pool = lvs[1].at(&["segments", "0"]).unwrap();
        assert_eq!(pool.get("type").and_then(Value::as_str), Some("thin-pool"));
        assert_eq!(
            pool.get("metadata").and_then(Value::as_str),
            Some("root_tmeta")
        );
        assert_eq!(pool.get("pool").and_then(Value::as_str), Some("root_tdata"));
        assert_eq!(pool.get("chunk_size").and_then(Value::as_u64), Some(128));
        assert_eq!(
            pool.get("discards").and_then(Value::as_str),
            Some("passdown")
        );
        assert_eq!(pool.get("zero_new_blocks").and_then(Value::as_u64), Some(1));
        let thin = lvs[3].at(&["segments", "0"]).unwrap();
        assert_eq!(thin.get("thin_pool").and_then(Value::as_str), Some("root"));
        assert_eq!(thin.get("device_id").and_then(Value::as_u64), Some(2));
        assert_eq!(
            lvs[3].get("size_bytes").and_then(Value::as_u64),
            Some(19 << 30)
        );
        assert_eq!(
            lvs[6].get("status").map(Value::compact).as_deref(),
            Some(r#"["READ","WRITE"]"#)
        );
    }

    /// The other sizes `vg_summary` works out (og2 322f48a8244e45ed's
    /// sweep): one past a u64 is unknown, never a wrapped number.
    #[test]
    fn sizes_past_u64_are_unknown() {
        let vg = |from: &str, to: &str| {
            assert_eq!(sample::METADATA.matches(from).count(), 1, "{from}");
            vg_summary(&parse_config(&sample::METADATA.replace(from, to)).unwrap()).unwrap()
        };
        let pv = ["physical_volumes", "0"];
        for (from, key) in [
            ("dev_size = 31455232", "dev_size_bytes"),
            ("pe_start = 2048", "pe_start_bytes"),
        ] {
            let name = from.split(' ').next().unwrap();
            let fits = vg(from, &format!("{name} = {}", (1u64 << 55) - 1));
            assert_eq!(
                fits.at(&[pv[0], pv[1], key]).and_then(Value::as_u64),
                Some(u64::MAX - 511)
            );
            let past = vg(from, &format!("{name} = {}", 1u64 << 55));
            assert_eq!(past.at(&[pv[0], pv[1], key]), Some(&Value::Null), "{key}");
        }
        // The LV's extents times the extent size, that times 512, and the
        // sum of its segments' extents.
        let root = ["logical_volumes", "0", "size_bytes"];
        for n in [1u64 << 52, 1 << 45] {
            let v = vg("extent_count = 3000", &format!("extent_count = {n}"));
            assert_eq!(v.at(&root), Some(&Value::Null), "{n}");
        }
        let max = i64::MAX;
        let v = vg(
            "extent_count = 3000",
            &format!(
                "extent_count = {max}\n}}\nsegment2 {{\nextent_count = {max}\n}}\nsegment3 {{\nextent_count = 3"
            ),
        );
        assert_eq!(v.at(&root), Some(&Value::Null));
    }

    #[test]
    fn config_syntax() {
        let v = parse_config("2024data { x = 1 }\nver = 1.2.3\na = -3\nb = 1.5\nc = [ ]\nd = [1, \"x\\\"y\", 2]\ne { f = bare_word }\n\"q k\" = 1").unwrap();
        assert_eq!(v.at(&["2024data", "x"]).and_then(Value::as_u64), Some(1));
        assert_eq!(v.get("ver").and_then(Value::as_str), Some("1.2.3"));
        assert_eq!(v.get("a"), Some(&Value::Int(-3)));
        assert_eq!(v.get("b"), Some(&Value::Float(1.5)));
        assert_eq!(v.get("c"), Some(&Value::Arr(vec![])));
        assert_eq!(v.at(&["d", "1"]).and_then(Value::as_str), Some("x\"y"));
        assert_eq!(v.at(&["e", "f"]).and_then(Value::as_str), Some("bare_word"));
        assert_eq!(v.get("q k").and_then(Value::as_u64), Some(1));
        assert_eq!(
            v.get("d").map(Value::compact).as_deref(),
            Some(r#"[1,"x\"y",2]"#)
        );
        // A name that reads as a number, wherever a name stands.
        for n in ["100", "2024", "1.5", "2e3", "-7"] {
            let v = parse_config(&format!(
                "{n} {{ {n} {{ x = {n}\n{n} = [{n}, {n}]\n{n}a = 1 }}\n}}\ny = 2"
            ))
            .unwrap_or_else(|e| panic!("{n}: {e}"));
            assert!(
                matches!(
                    v.at(&[n, n, "x"]),
                    Some(Value::UInt(_) | Value::Int(_) | Value::Float(_))
                ),
                "{n}: {v:?}"
            );
            assert_eq!(v.at(&[n, n, n, "1"]), v.at(&[n, n, "x"]), "{n}");
            assert_eq!(v.get("y").and_then(Value::as_u64), Some(2));
        }
        for bad in [
            "a = ",
            "a {",
            "a = [1",
            "a = [1 2]",
            "}",
            "a b",
            "a = \"x",
            "= 1",
            "a = $",
        ] {
            assert!(parse_config(bad).is_err(), "accepted {bad:?}");
        }
        let deep = "a { ".repeat(100) + &"} ".repeat(100);
        assert!(parse_config(&deep).is_err());
        // RustAudit1 H2-02: arrays count toward the depth too, so deep '['
        // is an error and not a stack overflow.
        assert_eq!(
            parse_config(&("a = ".to_string() + &"[".repeat(100_000))),
            Err("nested too deeply".to_string())
        );
        assert_eq!(
            parse_config(&("vg { a = ".to_string() + &"[".repeat(1_000_000))),
            Err("nested too deeply".to_string())
        );
        let arrays = |n: usize| format!("a = {}1{}", "[".repeat(n), "]".repeat(n));
        assert!(parse_config(&arrays(MAX_DEPTH)).is_ok());
        assert!(parse_config(&arrays(MAX_DEPTH + 1)).is_err());
    }
}
