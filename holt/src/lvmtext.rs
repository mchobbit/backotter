//! LVM's text format, as in a PV's metadata area and in `/etc/lvm/backup`,
//! parsed into JSON.  Text in, JSON out, and no `use crate::` but `json`:
//! mondo/ takes this file by its path, as it does json.rs.

use crate::json::{Obj, Value};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// A word that isn't a number.
    Ident(String),
    /// What stood between quotes, its escapes undone.
    Str(String),
    Num(Value),
    Punct(char),
}

/// The whole text as tokens, white space and comments left out.
fn tokenize(text: &str) -> Result<Vec<Tok>, String> {
    // autorewritten
    let mut toks = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            ' ' | '\t' | '\n' | '\r' => {}
            '#' => while chars.next_if(|&c| c != '\n').is_some() {},
            '{' | '}' | '[' | ']' | '=' | ',' => toks.push(Tok::Punct(ch)),
            '"' => toks.push(Tok::Str(rest_of_string(&mut chars)?)),
            _ if in_word(ch) => {
                let mut word = String::from(ch);
                while let Some(c) = chars.next_if(|&c| in_word(c)) {
                    word.push(c);
                }
                // Names may be all digits (a VG or LV called "100"): only a
                // word where a value stands can be a number.
                let is_value = matches!(toks.last(), Some(Tok::Punct('=' | '[' | ',')));
                let num = if is_value { number(&word) } else { None };
                toks.push(num.map_or(Tok::Ident(word), Tok::Num));
            }
            _ => return Err(format!("unexpected character {ch:?}")),
        }
    }
    Ok(toks)
}

/// The string whose opening quote was just taken, up to its closing one.  A
/// backslash stands for the character after it, whatever that is.
fn rest_of_string(chars: &mut impl Iterator<Item = char>) -> Result<String, String> {
    let mut s = String::new();
    loop {
        match chars.next().ok_or("unterminated string")? {
            '"' => return Ok(s),
            '\\' => s.push(chars.next().ok_or("unterminated string")?),
            c => s.push(c),
        }
    }
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '+' | '-' | '/')
}

/// The word as a number, if all of it is one: an `i64`, else a finite float.
/// The first character is asked too, for Rust also reads "+5", ".5" and "inf".
fn number(word: &str) -> Option<Value> {
    if !word.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        return None;
    }
    if let Ok(n) = word.parse::<i64>() {
        return Some(u64::try_from(n).map_or(Value::Int(n), Value::UInt));
    }
    let f: f64 = word.parse().ok()?;
    f.is_finite().then_some(Value::Float(f))
}

/// Parses LVM metadata text ("name { key = value ... }", arrays in [ ]) into
/// JSON objects, keys in their order.
pub fn parse_config(text: &str) -> Result<Value, String> {
    let mut toks = tokenize(text)?.into_iter().peekable();
    let config = section_body(&mut toks, 0)?;
    // The outermost body has no '}' of its own.
    if toks.next().is_some() {
        return Err("unexpected '}'".into());
    }
    Ok(config)
}

/// How deeply sections and arrays may nest, together: LVM writes sections a
/// few deep and arrays one deep, so only crafted text comes near it.
const MAX_DEPTH: usize = 64;

/// The tokens still to be read.
type Toks = std::iter::Peekable<std::vec::IntoIter<Tok>>;

/// The entries up to a '}', which is left for the caller, or to the end.
fn section_body(toks: &mut Toks, depth: usize) -> Result<Value, String> {
    // autorewritten
    if depth > MAX_DEPTH {
        return Err("nested too deeply".into());
    }
    let mut section = Obj::new();
    while let Some(tok) = toks.next_if(|t| *t != Tok::Punct('}')) {
        let key = match tok {
            Tok::Ident(name) | Tok::Str(name) => name,
            other => return Err(format!("expected a name, found {other:?}")),
        };
        let v = match toks.next() {
            Some(Tok::Punct('=')) => value(toks, depth)?,
            Some(Tok::Punct('{')) => {
                let body = section_body(toks, depth + 1)?;
                if toks.next() != Some(Tok::Punct('}')) {
                    return Err(format!("section {key} not closed"));
                }
                body
            }
            _ => return Err(format!("expected '=' or '{{' after {key}")),
        };
        section.put(&key, v);
    }
    Ok(section.build())
}

/// One value.  Its `depth` counts the sections and the arrays around it: they
/// share one limit.
fn value(toks: &mut Toks, depth: usize) -> Result<Value, String> {
    // autorewritten
    if depth > MAX_DEPTH {
        return Err("nested too deeply".into());
    }
    match toks.next() {
        Some(Tok::Ident(s) | Tok::Str(s)) => Ok(Value::Str(s)),
        Some(Tok::Num(n)) => Ok(n),
        Some(Tok::Punct('[')) => rest_of_array(toks, depth),
        other => Err(format!("expected a value, found {other:?}")),
    }
}

/// An array from just after its opening bracket to its closing one; a comma
/// may follow its last item.  `depth` is the array's own.
fn rest_of_array(toks: &mut Toks, depth: usize) -> Result<Value, String> {
    // autorewritten
    let mut items = Vec::new();
    while toks.next_if_eq(&Tok::Punct(']')).is_none() {
        if toks.peek().is_none() {
            return Err("array not closed".into());
        }
        items.push(value(toks, depth + 1)?);
        match toks.next() {
            Some(Tok::Punct(',')) => {}
            Some(Tok::Punct(']')) => break,
            _ => return Err("expected ',' or ']'".into()),
        }
    }
    Ok(Value::Arr(items))
}

/// The volume group in parsed metadata: the one top-level section that has
/// an id and a seqno.
pub fn vg_summary(cfg: &Value) -> Option<Value> {
    // autorewritten
    let (name, vg) = cfg
        .as_object()?
        .iter()
        .find(|(_, v)| v.get("id").is_some() && v.get("seqno").is_some())?;
    let extent_sectors = vg.get_u64("extent_size").unwrap_or(0);
    let pvs: Vec<Value> = entries(vg.get("physical_volumes"))
        .iter()
        .map(|(name, pv)| pv_summary(name, pv))
        .collect();
    let lvs: Vec<Value> = entries(vg.get("logical_volumes"))
        .iter()
        .map(|(name, lv)| lv_summary(name, lv, extent_sectors))
        .collect();
    let summary = Obj::new()
        .set("name", name.as_str())
        .set("id", vg.get("id").cloned())
        .set("seqno", vg.get_u64("seqno"))
        .set("format", vg.get("format").cloned())
        .set("status", copied_list(vg, "status"))
        .set("flags", copied_list(vg, "flags"))
        .set_some("tags", tags(vg))
        .set("extent_size_bytes", bytes(extent_sectors))
        .set("max_lv", vg.get_u64("max_lv"))
        .set("max_pv", vg.get_u64("max_pv"))
        .set("metadata_copies", vg.get_u64("metadata_copies"))
        .set("physical_volumes", pvs)
        .set("logical_volumes", lvs)
        // Of the text, not of the VG: LVM writes them after its section.
        .set("creation_host", cfg.get("creation_host").cloned())
        .set("creation_time", cfg.get("creation_time").cloned());
    Some(summary.build())
}

fn pv_summary(name: &str, pv: &Value) -> Value {
    // autorewritten
    Obj::new()
        .set("name", name)
        .set("id", pv.get("id").cloned())
        .set("device_hint", pv.get("device").cloned())
        .set("dev_size_bytes", pv.get_u64("dev_size").and_then(bytes))
        .set("pe_start_bytes", pv.get_u64("pe_start").and_then(bytes))
        .set("pe_count", pv.get_u64("pe_count"))
        .set("status", copied_list(pv, "status"))
        .build()
}

fn lv_summary(name: &str, lv: &Value, extent_sectors: u64) -> Value {
    // autorewritten
    // An LV also has a number called segment_count.
    let segments: Vec<Value> = entries(Some(lv))
        .iter()
        .filter(|(key, v)| key.starts_with("segment") && v.as_object().is_some())
        .map(|(_, segment)| segment.clone())
        .collect();
    let size_bytes = segments
        .iter()
        .map(|segment| segment.get_u64("extent_count").unwrap_or(0))
        .try_fold(0, u64::checked_add)
        .and_then(|extents| extents.checked_mul(extent_sectors))
        .and_then(bytes);
    Obj::new()
        .set("name", name)
        .set("id", lv.get("id").cloned())
        .set("status", copied_list(lv, "status"))
        .set("flags", copied_list(lv, "flags"))
        .set("size_bytes", size_bytes)
        .set("creation_host", lv.get("creation_host").cloned())
        .set("creation_time", lv.get("creation_time").cloned())
        .set_some("tags", tags(lv))
        .set("segments", segments)
        .build()
}

/// The entries of a section; none if it is missing or no section.
fn entries(section: Option<&Value>) -> &[(String, Value)] {
    section
        .and_then(Value::as_object)
        .map_or(&[], Vec::as_slice)
}

/// A size in bytes, unknown (null) when it doesn't fit: the numbers come off
/// the disk, and load would write a wrapped one into the VG.
fn bytes(sectors: u64) -> Option<u64> {
    sectors.checked_mul(512)
}

/// KEY's value as it is, or an empty list.
fn copied_list(section: &Value, key: &str) -> Value {
    section.get(key).cloned().unwrap_or(Value::Arr(vec![]))
}

/// The tags of a VG or an LV, only where it has any: load's vgcfgrestore puts
/// them back, and its lvcreate of a thin LV adds them.
fn tags(section: &Value) -> Option<Vec<Value>> {
    let tags = section.get_arr("tags")?;
    (!tags.is_empty()).then(|| tags.clone())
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
    use crate::json;

    /// The Debug text of what VALUE is read as: `==` takes `Int(5)` and
    /// `UInt(5)` as the same, and `-0.0` and `0.0`.
    fn value_of(value: &str) -> String {
        let cfg = parse_config(&format!("a = {value}")).unwrap_or_else(|e| panic!("{value}: {e}"));
        format!("{:?}", cfg.get("a").unwrap())
    }

    /// The parsed text as JSON, which shows the order of the keys.
    fn compact(text: &str) -> String {
        parse_config(text)
            .unwrap_or_else(|e| panic!("{text:?}: {e}"))
            .compact()
    }

    /// TEXT is refused, for REASON.
    fn refused(text: &str, reason: &str) {
        assert_eq!(parse_config(text), Err(reason.to_string()), "{text:.80?}");
    }

    /// The summary of a VG that has an id, a seqno and what BODY says.
    fn summary(body: &str) -> Value {
        let cfg = parse_config(&format!("vg {{ id = i seqno = 1 {body} }}")).unwrap();
        vg_summary(&cfg).unwrap()
    }

    #[test]
    fn parses_installer_metadata() {
        // autorewritten
        let cfg = parse_config(METADATA).unwrap();
        assert_eq!(cfg.u64_at(&["vg0", "seqno"]), Some(4));
        assert_eq!(cfg.str_at(&["vg0", "status", "1"]), Some("READ"));
        let root = ["vg0", "logical_volumes", "root", "segment1", "stripes", "0"];
        assert_eq!(cfg.str_at(&root), Some("pv0"));
        assert_eq!(cfg.get_str("contents"), Some("Text Format Volume Group"));

        // Objects are equal only with their keys in the same order.
        let expected = r#"{
            "name": "vg0",
            "id": "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv",
            "seqno": 4,
            "format": "lvm2",
            "status": ["RESIZEABLE", "READ", "WRITE"],
            "flags": [],
            "extent_size_bytes": 4194304,
            "max_lv": 0,
            "max_pv": 0,
            "metadata_copies": 0,
            "physical_volumes": [{
                "name": "pv0",
                "id": "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff",
                "device_hint": "/dev/vda5",
                "dev_size_bytes": 16105078784,
                "pe_start_bytes": 1048576,
                "pe_count": 3839,
                "status": ["ALLOCATABLE"]
            }],
            "logical_volumes": [{
                "name": "root",
                "id": "r00t00-aaaa-bbbb-cccc-dddd-eeee-ffffff",
                "status": ["READ", "WRITE", "VISIBLE"],
                "flags": [],
                "size_bytes": 12582912000,
                "creation_host": "debian",
                "creation_time": 1762300000,
                "segments": [{
                    "start_extent": 0,
                    "extent_count": 3000,
                    "type": "striped",
                    "stripe_count": 1,
                    "stripes": ["pv0", 0]
                }]
            }, {
                "name": "swap_1",
                "id": "sw4p00-aaaa-bbbb-cccc-dddd-eeee-ffffff",
                "status": ["READ", "WRITE", "VISIBLE"],
                "flags": [],
                "size_bytes": 1002438656,
                "creation_host": "debian",
                "creation_time": 1762300001,
                "segments": [{
                    "start_extent": 0,
                    "extent_count": 200,
                    "type": "striped",
                    "stripe_count": 1,
                    "stripes": ["pv0", 3000]
                }, {
                    "start_extent": 200,
                    "extent_count": 39,
                    "type": "striped",
                    "stripe_count": 1,
                    "stripes": ["pv0", 3200]
                }]
            }],
            "creation_host": "debian",
            "creation_time": 1762300001
        }"#;
        assert_eq!(vg_summary(&cfg), Some(json::parse(expected).unwrap()));
    }

    /// A thin pool's and its thin LVs' segments come through with their own
    /// keys, and the hidden LVs keep their status (no VISIBLE).
    #[test]
    fn parses_thin_metadata() {
        // autorewritten
        let vg = thin_vg();
        assert_eq!(vg.get_str("name"), Some("vos-root"));
        let lvs = vg.get_arr("logical_volumes").unwrap();
        let names: Vec<_> = lvs.iter().filter_map(|lv| lv.get_str("name")).collect();
        assert_eq!(
            names,
            [
                "init",
                "root",
                "root-a",
                "root-b",
                "lvol0_pmspare",
                "root_tmeta",
                "root_tdata"
            ]
        );
        let segments = |lv: usize| lvs[lv].get("segments").unwrap().compact();
        assert_eq!(
            segments(1),
            r#"[{"start_extent":0,"extent_count":4864,"type":"thin-pool","metadata":"root_tmeta","pool":"root_tdata","transaction_id":2,"chunk_size":128,"discards":"passdown","zero_new_blocks":1}]"#
        );
        assert_eq!(
            segments(3),
            r#"[{"start_extent":0,"extent_count":4864,"type":"thin","thin_pool":"root","transaction_id":1,"device_id":2}]"#
        );
        assert_eq!(lvs[3].get_u64("size_bytes"), Some(19 << 30));
        let status = lvs[6].get("status").unwrap();
        assert_eq!(status.compact(), r#"["READ","WRITE"]"#);
    }

    /// The other sizes `vg_summary` works out (og2 322f48a8244e45ed's
    /// sweep): one past a u64 is unknown, never a wrapped number.
    #[test]
    fn sizes_past_u64_are_unknown() {
        // autorewritten
        const FITS: u64 = (1 << 55) - 1;
        const FITS_IN_BYTES: Option<u64> = Some(u64::MAX - 511);
        let sizes = |sectors: u64| {
            summary(&format!(
                "extent_size = {sectors}
                 physical_volumes {{ pv {{ dev_size = {sectors} pe_start = {sectors} }} }}"
            ))
        };
        let (fits, past) = (sizes(FITS), sizes(FITS + 1));
        for key in [
            &["extent_size_bytes"][..],
            &["physical_volumes", "0", "dev_size_bytes"],
            &["physical_volumes", "0", "pe_start_bytes"],
        ] {
            assert_eq!(fits.u64_at(key), FITS_IN_BYTES, "{key:?}");
            assert_eq!(past.at(key), Some(&Value::Null), "{key:?}");
        }

        // An LV's size: its segments' extents summed, times the extent size,
        // times 512.
        let size_of = |extent_size: u64, extent_counts: &[u64]| {
            let mut segments = String::new();
            for (i, n) in extent_counts.iter().enumerate() {
                segments += &format!("segment{i} {{ extent_count = {n} }}\n");
            }
            let vg = summary(&format!(
                "extent_size = {extent_size} logical_volumes {{ lv {{ {segments} }} }}"
            ));
            vg.at(&["logical_volumes", "0", "size_bytes"]).cloned()
        };
        let max = i64::MAX.unsigned_abs();
        let past = Some(Value::Null);
        assert_eq!(size_of(1, &[FITS - 1, 1]), Some(Value::from(FITS_IN_BYTES)));
        assert_eq!(size_of(1, &[FITS, 1]), past);
        for n in [1 << 45, 1 << 52] {
            assert_eq!(size_of(8192, &[n]), past, "{n}");
        }
        assert_eq!(size_of(8192, &[max, max, 3]), past);
        // Past a u64 even where no extent has a size, and whatever follows.
        assert_eq!(size_of(0, &[max, max, 1]), Some(Value::UInt(0)));
        assert_eq!(size_of(0, &[max, max, 2]), past);
        assert_eq!(size_of(0, &[max, max, 2, 5]), past);
    }

    /// What is null, `[]` or 0 where the text leaves it out, or has something
    /// else in its place.
    #[test]
    fn summary_of_what_is_missing() {
        // autorewritten
        assert_eq!(
            summary("").compact(),
            r#"{"name":"vg","id":"i","seqno":1,"format":null,"status":[],"flags":[],"extent_size_bytes":0,"max_lv":null,"max_pv":null,"metadata_copies":null,"physical_volumes":[],"logical_volumes":[],"creation_host":null,"creation_time":null}"#
        );
        // An entry that is no section is still listed.
        let vg = summary("physical_volumes { p = 1 } logical_volumes { l = 1 }");
        assert_eq!(
            vg.get("physical_volumes").unwrap().compact(),
            r#"[{"name":"p","id":null,"device_hint":null,"dev_size_bytes":null,"pe_start_bytes":null,"pe_count":null,"status":[]}]"#
        );
        assert_eq!(
            vg.get("logical_volumes").unwrap().compact(),
            r#"[{"name":"l","id":null,"status":[],"flags":[],"size_bytes":0,"creation_host":null,"creation_time":null,"segments":[]}]"#
        );
        let vg = summary(
            "format = 2 status = READ flags = 0 extent_size = big max_lv = -1 max_pv = 1.5
             metadata_copies = \"1\" physical_volumes = [1] logical_volumes = 5",
        );
        assert_eq!(
            vg.compact(),
            r#"{"name":"vg","id":"i","seqno":1,"format":2,"status":"READ","flags":0,"extent_size_bytes":0,"max_lv":null,"max_pv":null,"metadata_copies":null,"physical_volumes":[],"logical_volumes":[],"creation_host":null,"creation_time":null}"#
        );
    }

    /// Each key gets its own value, not a neighbour's.  A PV's flags and tags
    /// are left out.
    #[test]
    fn summary_of_everything() {
        // autorewritten
        let vg = summary(
            "format = f status = [s] flags = [g] tags = [t, u] extent_size = 2
             max_lv = 3 max_pv = 4 metadata_copies = 5
             physical_volumes { p {
                 id = pi device = /dev/p status = [ps] flags = [pf] tags = [pt]
                 dev_size = 6 pe_start = 7 pe_count = 8
             } }
             logical_volumes { l {
                 id = li status = [ls] flags = [lf] tags = [lt]
                 creation_host = lh creation_time = 9 segment1 { extent_count = 10 }
             } }",
        );
        let expected = r#"{
            "name": "vg", "id": "i", "seqno": 1, "format": "f",
            "status": ["s"], "flags": ["g"], "tags": ["t", "u"],
            "extent_size_bytes": 1024, "max_lv": 3, "max_pv": 4, "metadata_copies": 5,
            "physical_volumes": [{
                "name": "p", "id": "pi", "device_hint": "/dev/p",
                "dev_size_bytes": 3072, "pe_start_bytes": 3584, "pe_count": 8, "status": ["ps"]
            }],
            "logical_volumes": [{
                "name": "l", "id": "li", "status": ["ls"], "flags": ["lf"], "size_bytes": 10240,
                "creation_host": "lh", "creation_time": 9, "tags": ["lt"],
                "segments": [{ "extent_count": 10 }]
            }],
            "creation_host": null, "creation_time": null
        }"#;
        assert_eq!(vg, json::parse(expected).unwrap());
    }

    #[test]
    fn tags_only_where_there_are_any() {
        for none in ["", "tags = []", "tags = a", "tags { a = 1 }"] {
            let vg = summary(&format!("{none} logical_volumes {{ l {{ {none} }} }}"));
            assert_eq!(vg.get("tags"), None, "{none}");
            assert_eq!(vg.at(&["logical_volumes", "0", "tags"]), None, "{none}");
        }
    }

    /// A segment is any section whose name starts with "segment"; the number
    /// `segment_count` stands among them.
    #[test]
    fn segments_are_sections() {
        // autorewritten
        let vg = summary(
            "extent_size = 1 logical_volumes { l {
                 segment_count = 9 segment2 { extent_count = 2 } segment1 { extent_count = 1 }
                 other { extent_count = 100 } segment { x = 1 } segment_count { extent_count = 4 }
                 segment3 { extent_count = -1 } my_segment { extent_count = 200 }
             } }",
        );
        let lv = vg.at(&["logical_volumes", "0"]).unwrap();
        // The second `segment_count` took the place of the first.
        assert_eq!(
            lv.get("segments").unwrap().compact(),
            r#"[{"extent_count":4},{"extent_count":2},{"extent_count":1},{"x":1},{"extent_count":-1}]"#
        );
        assert_eq!(lv.get_u64("size_bytes"), Some(7 * 512));
    }

    /// The VG is the first section with an id and a seqno; the creation host
    /// and time are those beside it, not those in it.
    #[test]
    fn which_section_is_the_vg() {
        // autorewritten
        let cfg = parse_config(
            "id = 1 seqno = 2 a { id = 1 } b { seqno = 1 } c { id = [] seqno = x creation_host = in }
             d { id = 1 seqno = 1 } creation_host = beside creation_time = 7",
        );
        let vg = vg_summary(&cfg.unwrap()).unwrap();
        assert_eq!(vg.get_str("name"), Some("c"));
        assert_eq!(vg.get("id"), Some(&Value::Arr(vec![])));
        assert_eq!(vg.get("seqno"), Some(&Value::Null));
        assert_eq!(vg.get_str("creation_host"), Some("beside"));
        assert_eq!(vg.get_u64("creation_time"), Some(7));

        for none in ["", "id = 1 seqno = 1", "a { id = 1 } b { seqno = 1 }"] {
            assert_eq!(vg_summary(&parse_config(none).unwrap()), None, "{none}");
        }
        assert_eq!(vg_summary(&Value::Null), None);
    }

    #[test]
    fn config_syntax() {
        // autorewritten
        for (text, expected) in [
            ("", "{}"),
            ("2024data { x = 1 }", r#"{"2024data":{"x":1}}"#),
            ("e { f = bare_word }", r#"{"e":{"f":"bare_word"}}"#),
            ("\"q k\" = 1 \"\" = 2", r#"{"q k":1,"":2}"#),
            ("a = b c = d", r#"{"a":"b","c":"d"}"#),
            (
                "a{b=1}c=[2]d=\"x\"e=3",
                r#"{"a":{"b":1},"c":[2],"d":"x","e":3}"#,
            ),
            (
                "a = [ ] b = [1,] c = [[], [x]]",
                r#"{"a":[],"b":[1],"c":[[],["x"]]}"#,
            ),
            ("a = [1, \"x\\\"y\", 2]", r#"{"a":[1,"x\"y",2]}"#),
            // A key twice: the later value, in the earlier one's place.
            ("a = 1 b = 2 a = 3", r#"{"a":3,"b":2}"#),
            ("a { x = 1 } b = 2 a { y = 1 }", r#"{"a":{"y":1},"b":2}"#),
            // Space, comments and strings.
            ("\r\n\ta\t=\r1 ", r#"{"a":1}"#),
            ("a = # = $ \" \r b\n 1 # end", r#"{"a":1}"#),
            ("a = 1#\nb = 2#", r#"{"a":1,"b":2}"#),
            ("a = \"{ #\n\"", r#"{"a":"{ #\n"}"#),
            (r#"a = "\n\\\é" b = 1"#, r#"{"a":"n\\é","b":1}"#),
            ("é½_.+-/٣ = ß", r#"{"é½_.+-/٣":"ß"}"#),
        ] {
            assert_eq!(compact(text), expected, "{text:?}");
        }
    }

    #[test]
    fn numbers_and_words() {
        // autorewritten
        for (word, number) in [
            ("0", "UInt(0)"),
            ("-0", "UInt(0)"),
            ("007", "UInt(7)"),
            ("-3", "Int(-3)"),
            ("9223372036854775807", "UInt(9223372036854775807)"),
            ("-9223372036854775808", "Int(-9223372036854775808)"),
            // Past an i64: a float, and so no size.
            ("9223372036854775808", "Float(9.223372036854776e18)"),
            ("-9223372036854775809", "Float(-9.223372036854776e18)"),
            ("1.5", "Float(1.5)"),
            ("5.", "Float(5.0)"),
            ("-.5", "Float(-0.5)"),
            ("-0.0", "Float(-0.0)"),
            ("2e3", "Float(2000.0)"),
            ("1e-400", "Float(0.0)"),
        ] {
            assert_eq!(value_of(word), number, "{word}");
            // In an array too, with a comment before it.
            let both = value_of(&format!("[ # 1\n {word},{word}]"));
            assert_eq!(both, format!("Arr([{number}, {number}])"));
            assert_eq!(value_of(&format!("\"{word}\"")), format!("Str({word:?})"));
        }
        for word in [
            "1.2.3", "+5", ".5", "-", "1e400", "-1e400", "inf", "-inf", "nan", "-nan", "0x10",
            "1_0", "1/2", "٣",
        ] {
            assert_eq!(value_of(word), format!("Str({word:?})"));
        }
        // A name that reads as a number, wherever a name stands.
        for n in ["100", "2024", "1.5", "2e3", "-7"] {
            let cfg = parse_config(&format!(
                "{n} {{ {n} {{ x = {n}\n{n} = [{n}, {n}]\n{n}a = 1 }}\n}}\ny = 2"
            ))
            .unwrap_or_else(|e| panic!("{n}: {e}"));
            let value = cfg.at(&[n, n, "x"]);
            assert!(value.is_some_and(|v| v.as_str().is_none()), "{n}: {cfg:?}");
            assert_eq!(cfg.at(&[n, n, n, "1"]), value, "{n}");
            assert_eq!(cfg.u64_at(&["y"]), Some(2));
        }
        assert_eq!(compact("a = 1 5 = 2"), r#"{"a":1,"5":2}"#);
    }

    #[test]
    fn refusals_say_why() {
        // autorewritten
        for (text, reason) in [
            ("a = \"x", "unterminated string"),
            ("a = \"x\\", "unterminated string"),
            ("a = \"x\\\"", "unterminated string"),
            ("a = $", "unexpected character '$'"),
            ("a = 'x'", "unexpected character '\\''"),
            ("a = 1;", "unexpected character ';'"),
            ("a\u{b}= 1", "unexpected character '\\u{b}'"),
            ("\u{feff}a = 1", "unexpected character '\\u{feff}'"),
            ("a =\u{a0}1", "unexpected character '\\u{a0}'"),
            ("a = 1\0", "unexpected character '\\0'"),
            ("}", "unexpected '}'"),
            ("a { } } b", "unexpected '}'"),
            ("= 1", "expected a name, found Punct('=')"),
            ("a = 1, b = 2", "expected a name, found Punct(',')"),
            ("a { [", "expected a name, found Punct('[')"),
            ("{ }", "expected a name, found Punct('{')"),
            ("a = [1]]", "expected a name, found Punct(']')"),
            ("a", "expected '=' or '{' after a"),
            ("a b", "expected '=' or '{' after a"),
            ("\"q\\\" k\" }", "expected '=' or '{' after q\" k"),
            ("a = ", "expected a value, found None"),
            ("a = }", "expected a value, found Some(Punct('}'))"),
            ("a = {", "expected a value, found Some(Punct('{'))"),
            ("a = [,1]", "expected a value, found Some(Punct(','))"),
            ("a = [1,,2]", "expected a value, found Some(Punct(','))"),
            ("a = [", "array not closed"),
            ("a = [1,", "array not closed"),
            ("a = [1", "expected ',' or ']'"),
            ("a = [1 2]", "expected ',' or ']'"),
            ("a = [1 }", "expected ',' or ']'"),
            ("a {", "section a not closed"),
            // The innermost open one.
            ("a { b { c = 1 ", "section b not closed"),
            ("a { b { c = 1 }", "section a not closed"),
            // The whole text is split into tokens first, so a bad character at
            // its end comes before any other fault, and of two the first.
            ("= $", "unexpected character '$'"),
            ("} \"", "unterminated string"),
            ("$ \"", "unexpected character '$'"),
            ("\" $", "unterminated string"),
        ] {
            refused(text, reason);
        }
    }

    #[test]
    fn depth_has_a_limit() {
        // autorewritten
        const TOO_DEEP: &str = "nested too deeply";
        let sections = |n: usize, body: &str| "s { ".repeat(n) + body + &" }".repeat(n);
        let arrays = |n: usize, item: &str| format!("a = {}{item}{}", "[".repeat(n), "]".repeat(n));
        for text in [
            sections(MAX_DEPTH, ""),
            sections(MAX_DEPTH, "a = 1"),
            sections(MAX_DEPTH, "a = []"),
            sections(MAX_DEPTH - 1, "a = [1]"),
            arrays(MAX_DEPTH, "1"),
            // Only an item is deeper than its array.
            arrays(MAX_DEPTH + 1, ""),
        ] {
            assert!(parse_config(&text).is_ok(), "{text}");
        }
        for text in [
            sections(MAX_DEPTH + 1, ""),
            sections(MAX_DEPTH, "a = [1]"),
            sections(MAX_DEPTH - 1, "a = [[1]]"),
            arrays(MAX_DEPTH + 1, "1"),
            arrays(MAX_DEPTH + 2, ""),
            // Before anything that is wrong further in.
            "s { ".repeat(MAX_DEPTH + 1),
            arrays(MAX_DEPTH + 1, "}"),
            "a { ".repeat(100) + &"} ".repeat(100),
            // RustAudit1 H2-02: arrays count toward the depth too, so deep '['
            // is an error and not a stack overflow.
            "a = ".to_string() + &"[".repeat(100_000),
            "vg { a = ".to_string() + &"[".repeat(1_000_000),
        ] {
            refused(&text, TOO_DEEP);
        }
        refused(&"s { ".repeat(MAX_DEPTH), "section s not closed");
        refused(
            &("a = ".to_string() + &"[".repeat(MAX_DEPTH + 1)),
            "array not closed",
        );
        refused(
            &arrays(MAX_DEPTH, "}"),
            "expected a value, found Some(Punct('}'))",
        );
    }
}
