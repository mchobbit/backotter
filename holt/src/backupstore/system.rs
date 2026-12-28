//! The machine's system.json (docs/design/stick-config.md), which goes into
//! each snapshot at `/.bko-holt/system.json` and which `bko-holt
//! snapshot-layout` reads back: bko-store's `system-json`, `system-id` and
//! `layouts-since`.
//!
//! Left out, against bko-store: `--root`, the root folder's own metadata
//! (`snapshot_root` in the layout), which it reads by Linux's calls.  A
//! caller that has it puts it into the layout.

use super::snaps::{Snapshot, utc};
use crate::json::{Obj, Value};
use crate::report::rfc3339;
use crate::stick::{LAYOUTS_SINCE_KEY, SECTION_MAX};

/// system.json's `format` and `schema`.
pub const FORMAT: &str = "backotter-system";
pub const SCHEMA: u64 = 1;

/// The key of `backup` with `System::used`.  FreeBSD's stick writes it;
/// bko-store doesn't.
const USED_KEY: &str = "used_bytes";

/// The key of `backup` with `System::left_out`: FreeBSD's stick too.
const LEFT_OUT_KEY: &str = "left_out";

/// `System::left_out` of the system.json DOC.
pub fn left_out(doc: &Value) -> Vec<String> {
    let b = doc.get("backup").map(|b| b.arr_at(&[LEFT_OUT_KEY]));
    let l = b.into_iter().flatten();
    l.filter_map(|p| p.as_str().map(str::to_string)).collect()
}

/// `System::used` of the system.json DOC.
pub fn used(doc: &Value) -> Option<u64> {
    doc.u64_at(&["backup", USED_KEY])
}

/// The namespace a machine's UUID is made in from a folder name that has
/// none: bko-store's `NS`.
const NAMESPACE: [u8; 16] = [
    0x5f, 0x0e, 0x6b, 0x9c, 0x7d, 0x0a, 0x4a, 0x52, 0x9b, 0x38, 0x6b, 0x6f, 0x74, 0x74, 0x65, 0x72,
];

/// What system.json says beside the layout.
#[derive(Debug, Default)]
pub struct System<'a> {
    /// The machine's folder in the store.
    pub folder: &'a str,
    pub hostname: Option<&'a str>,
    /// os-release's `ID`, `VERSION_ID` and `PRETTY_NAME`.
    pub os_id: Option<&'a str>,
    pub os_version: Option<&'a str>,
    pub os_name: Option<&'a str>,
    pub kernel: Option<&'a str>,
    /// `uefi` or `bios`.
    pub boot_mode: Option<&'a str>,
    /// The repository's path, as it is mounted for the backup.
    pub repo_url: &'a str,
    /// Its ID (`cat config`).
    pub repo_id: Option<&'a str>,
    /// One more than the snapshots there were.
    pub sequence: u64,
    /// What the files saved take on the machine's disks, for the next run's
    /// estimate (`USED_KEY`).
    pub used: Option<u64>,
    /// The folders whose contents aren't in it, for the same.
    pub left_out: Vec<String>,
    /// `layouts_since`'s.
    pub layouts_since: Option<&'a str>,
    /// Now, in seconds since 1970.
    pub written: u64,
    /// The program, and the image it is on.
    pub written_by: &'a str,
}

/// system.json for S, carrying LAYOUT (a `bko-holt dump`).
///
/// # Errors
///
/// LAYOUT is no dump, the folder's name isn't one, or `layouts_since` is no
/// time.
pub fn system_json(s: &System<'_>, layout: Value) -> Result<String, String> {
    if layout.get_str("format") != Some("bko-holt") {
        return Err("the layout isn't a bko-holt dump".into());
    }
    if !super::valid_id(s.folder) {
        return Err(format!("{:?} can't name a machine's folder", s.folder));
    }
    let some = |t: Option<&str>| t.filter(|t| !t.is_empty()).map(str::to_string);
    let sections = ["keyboard", "time"].map(|k| (k, section(&layout, k)));
    let mut o = Obj::new()
        .set("format", FORMAT)
        .set("schema", SCHEMA)
        .set("sequence", s.sequence)
        .set("written", rfc3339(s.written))
        .set("written_by", s.written_by)
        .set(
            "machine",
            Obj::new()
                .set("install_id", system_id(s.folder))
                .set("folder", s.folder)
                .set("hostname", some(s.hostname)),
        )
        .set(
            "os",
            Obj::new()
                .set("id", some(s.os_id))
                .set("version_id", some(s.os_version))
                .set("pretty_name", some(s.os_name))
                .set("kernel", some(s.kernel))
                .set("boot_mode", some(s.boot_mode)),
        )
        .set(
            "backup",
            Obj::new()
                .set("engine", "rustic")
                .set(
                    "repository",
                    Obj::new().set("kind", "local").set("url", s.repo_url),
                )
                .set("repository_id", some(s.repo_id))
                .set("credential", Obj::new().set("kind", "prompt"))
                .set_some(USED_KEY, s.used)
                .set_some(
                    LEFT_OUT_KEY,
                    Some(s.left_out.clone()).filter(|l| !l.is_empty()),
                ),
        )
        .set(
            "requirements",
            Obj::new()
                .set("zfs_features", Value::Arr(Vec::new()))
                .set("kernel_modules", Value::Arr(Vec::new())),
        )
        .set("layout", layout);
    for (k, v) in sections {
        o.put_some(k, v);
    }
    if let Some(t) = some(s.layouts_since) {
        let secs = utc(&t).ok_or("layouts_since isn't a time")?;
        o.put(LAYOUTS_SINCE_KEY, rfc3339(secs));
    }
    Ok(o.build().pretty())
}

/// The dump's own KEY section, as system.json's top level carries it; None
/// when it has none, or it is over the stick's limit.
fn section(layout: &Value, key: &str) -> Option<Value> {
    let mut v = layout.get(key).filter(|v| v.as_object().is_some())?.clone();
    if key == "keyboard" && v.get("at_setup").is_none() {
        v.put("at_setup", Value::Null);
    }
    (v.compact().len() <= SECTION_MAX).then_some(v)
}

/// The `layouts_since` a new system.json carries (bko-store's): PREVIOUS's
/// own, the system.json of the newest checked snapshot ID; else that
/// snapshot's time, when PREVIOUS is a system.json at all; else none.
pub fn layouts_since(snaps: &[Snapshot], previous: Option<&Value>, id: &str) -> Option<String> {
    let doc = previous?;
    if let Some(t) = doc.get_str(LAYOUTS_SINCE_KEY).and_then(utc) {
        return Some(rfc3339(t));
    }
    if doc.get_str("format") != Some(FORMAT) {
        return None;
    }
    let s = snaps.iter().find(|s| s.id == id)?;
    Some(rfc3339(s.time))
}

/// The UUID system.json names the machine of FOLDER by (bko-store's
/// `system-id`): FOLDER itself when it is one, `root-UUID`'s, else one made
/// from the name, always the same for the same name.
pub fn system_id(folder: &str) -> String {
    [folder, folder.strip_prefix("root-").unwrap_or("")]
        .into_iter()
        .find(|t| is_uuid(t))
        .map_or_else(|| uuid5(&NAMESPACE, folder.as_bytes()), str::to_lowercase)
}

fn is_uuid(t: &str) -> bool {
    t.len() == 36
        && t.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// RFC 4122's version 5 UUID of NAME in the namespace NS.
fn uuid5(ns: &[u8; 16], name: &[u8]) -> String {
    let h = sha1(&[ns, name].concat());
    let mut n = u128::from_be_bytes(std::array::from_fn(|i| h[i]));
    n = n & !(0xf << 76) | 5 << 76;
    n = n & !(3 << 62) | 2 << 62;
    let x = format!("{n:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &x[..8],
        &x[8..12],
        &x[12..16],
        &x[16..20],
        &x[20..]
    )
}

/// SHA-1 (FIPS 180-4), for `uuid5` alone: it guards nothing here.
#[allow(clippy::many_single_char_names, reason = "FIPS 180-4's names")]
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (t, b) in block.chunks_exact(4).enumerate() {
            w[t] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for t in 16..80 {
            w[t] = (w[t - 3] ^ w[t - 8] ^ w[t - 14] ^ w[t - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (t, w) in w.iter().enumerate() {
            let (f, k) = match t {
                0..=19 => ((b & c) | (!b & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6_u32),
            };
            let n = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, n);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0; 20];
    for (o, x) in out.chunks_exact_mut(4).zip(h) {
        o.copy_from_slice(&x.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    #[test]
    fn ids() {
        let u = "0B7E3C52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
        assert_eq!(system_id(u), u.to_lowercase());
        assert_eq!(system_id(&format!("root-{u}")), u.to_lowercase());
        // Python: uuid.uuid5(uuid.NAMESPACE_DNS, "python.org").
        let dns = 0x6ba7_b810_9dad_11d1_80b4_00c0_4fd4_30c8_u128.to_be_bytes();
        assert_eq!(
            uuid5(&dns, b"python.org"),
            "886313e1-3b8a-5372-9b90-0c9aee199e5d"
        );
        // FIPS 180's two-block example.
        let h = sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq");
        assert_eq!(h[..4], [0x84, 0x98, 0x3e, 0x44]);
    }

    #[test]
    fn a_system_json() {
        let layout = parse(
            r#"{"format":"bko-holt","schema":1,"keyboard":{"layout":"de"},"time":{"zone":"UTC"}}"#,
        )
        .unwrap();
        let s = System {
            folder: "root-5f3a",
            hostname: Some(""),
            sequence: 2,
            layouts_since: Some("2026-12-27T10:02:03.5+01:00"),
            ..System::default()
        };
        let v = parse(system_json(&s, layout.clone()).unwrap().trim()).unwrap();
        assert_eq!(v.get("layout"), Some(&layout));
        assert!(v.at(&["machine", "hostname"]).unwrap().is_null());
        assert!(v.at(&["keyboard", "at_setup"]).unwrap().is_null());
        assert_eq!(v.str_at(&["time", "zone"]), Some("UTC"));
        assert_eq!(v.get_str("layouts_since"), Some("2026-12-27T09:02:03Z"));

        let big = format!(
            r#"{{"format":"bko-holt","keyboard":{{"x":"{}"}}}}"#,
            "x".repeat(SECTION_MAX)
        );
        let v = parse(system_json(&s, parse(&big).unwrap()).unwrap().trim()).unwrap();
        assert!(v.get("keyboard").is_none(), "over the limit");

        assert!(system_json(&s, parse("{}").unwrap()).is_err());
        let bad = System {
            layouts_since: Some("soon"),
            ..s
        };
        assert!(system_json(&bad, layout).is_err());
    }

    #[test]
    fn since_when_layouts_are_in_the_snapshots() {
        use super::super::snaps::{
            self,
            tests::{listed, sid},
        };
        let snaps = snaps::parse(&listed(&[(1, "2026-12-27T10:02:03+01:00", &[], None)])).unwrap();
        let of = |doc: &str| layouts_since(&snaps, Some(&parse(doc).unwrap()), &sid(1));
        let own = r#"{"format":"backotter-system","layouts_since":"2026-12-01T00:00:00Z"}"#;
        assert_eq!(of(own).as_deref(), Some("2026-12-01T00:00:00Z"));
        let first = r#"{"format":"backotter-system"}"#;
        assert_eq!(of(first).as_deref(), Some("2026-12-27T09:02:03Z"));
        assert_eq!(of("{}"), None);
        assert_eq!(layouts_since(&snaps, None, &sid(1)), None);
    }
}
