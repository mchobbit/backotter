//! LUKS2 containers whose header metadata the dump couldn't read (their
//! content has `json_error`, probe/luks.rs): what load can still know of
//! them, before any stage looks at the layout.
//!
//! A header the dump kept says it all itself: its file has the header's two
//! copies, and cryptsetup keeps a header only when one of them is whole
//! (`luksHeaderBackup` of a damaged first copy, 2.7.5: the file has the
//! second, and luksHeaderRestore takes it).  So the content is read again
//! from there, and everything after works as if the dump had read it.
//!
//! One that load makes anew gets the data offset and sector size of the opened
//! container (`geometry`): the mapping then has the size it had there, so
//! what was in it fits whatever the header said.

use super::{Options, gnomeos, snapcore};
use crate::json::{Obj, Value};

/// Why the dump couldn't read the metadata of the LUKS2 content C
/// (probe/luks.rs's `json_error`); None when it did, or for LUKS1.
pub(crate) fn unread(c: &Value) -> Option<String> {
    if c.get_str("type") != Some("crypto_LUKS") || c.get_str("version") == Some("1") {
        return None;
    }
    let why = c.get("json_error").filter(|e| !e.is_null())?;
    Some(why.as_str().map_or_else(|| why.compact(), str::to_string))
}

/// Content key: the dump kept this header, but the file's metadata can't be
/// read either (why).
pub(crate) const KEPT_UNREAD: &str = "kept_header_unread";

/// The system of layout V that opens its LUKS2 container on DEV (a kernel
/// name) with keys sealed to the volume key (a TPM's, the recovery key):
/// Ubuntu Core's encrypted partitions, GNOME OS's encrypted root.  Made anew
/// it would open with none of them, so --accept-luks-defaults doesn't make
/// it.  Another container there (a data disk's) is as on any system.
pub(crate) fn sealed_system(v: &Value, dev: &str) -> Option<&'static str> {
    // autorewritten
    let is_sealed =
        |d: &Value| d.get_str("device") == Some(dev) && d.get_bool("encrypted") == Some(true);
    if let Some(core) = snapcore::of(v) {
        let mut partitions = core.arr_at(&["partitions"]).iter();
        partitions.any(is_sealed).then_some("Ubuntu Core")
    } else {
        let root = gnomeos::of(v)?.get("root")?;
        is_sealed(root).then_some("GNOME OS")
    }
}

/// Whether a container that layout V's system seals (`sealed_system`) has a
/// kept header nothing can read (`KEPT_UNREAD`), so it isn't written back.
pub(crate) fn kept_unread(v: &Value) -> bool {
    let mut any = false;
    each_device(v, &mut |d| {
        any |= d.at(&["content", KEPT_UNREAD]).is_some()
            && d.get_str("name")
                .is_some_and(|dev| sealed_system(v, dev).is_some());
    });
    any
}

/// The room for keyslots, past both metadata copies, a container made anew
/// needs: a passphrase's, a key file's and a temporary key's (258048 bytes
/// each for a 64-byte volume key).
const KEYSLOTS_ROOM: u64 = 1 << 20;

/// The smallest LUKS2 header, and the one cryptsetup makes unasked.
const DEFAULT_HEADER: u64 = 16 << 10;

/// Whether cryptsetup makes a LUKS2 header of H bytes
/// (`--luks2-metadata-size`): 16 KiB to 4 MiB, a power of two.
pub(crate) fn header_size_ok(h: u64) -> bool {
    (DEFAULT_HEADER..=4 << 20).contains(&h) && h.is_power_of_two()
}

/// Where the data of the container on DEV (layout V) begins, and its sector
/// size, from what the dump says of the device and of the one mapping opened
/// on it: (offset, sector size), in bytes.  Err: why they can't be told so
/// that a container made with them surely holds what was in it.
pub(crate) fn geometry(v: &Value, dev: &str) -> Result<(u64, u64), String> {
    // autorewritten
    let is_on_dev = |dm: &&Value| {
        let mut slaves = dm.arr_at(&["slaves"]).iter();
        slaves.any(|s| s.as_str() == Some(dev))
    };
    let mappings = v.arr_at(&["storage", "dm_devices"]).iter();
    let [opened] = mappings.filter(is_on_dev).collect::<Vec<_>>()[..] else {
        return Err("the dump doesn't have exactly one device opened on it".into());
    };

    let device = super::layout::device_in(v, dev);
    let uuid = device.and_then(|d| d.str_at(&["content", "uuid"]));
    // Where the dump says which container the mapping opened, it must be
    // this one.
    let same_uuid = opened
        .str_at(&["dm", "luks_uuid"])
        .is_none_or(|u| uuid.is_some_and(|own| own.eq_ignore_ascii_case(u)));
    if opened.str_at(&["dm", "target"]) != Some("crypt")
        || opened.str_at(&["dm", "crypt_type"]) != Some("LUKS2")
        || !same_uuid
    {
        return Err("what the dump has opened on it isn't this LUKS2 container".into());
    }

    let size = |d: &Value| d.get_u64("size_bytes");
    let (Some(whole), Some(inner)) = (device.and_then(size), size(opened)) else {
        return Err(
            "the dump doesn't give the sizes of the device and the opened container".into(),
        );
    };
    let sector = opened
        .get_u64("logical_sector_size")
        .filter(|s| matches!(s, 512 | 1024 | 2048 | 4096))
        .ok_or("the dump doesn't give the opened container's sector size")?;

    // Without a size, or with one cryptsetup doesn't make, the new header
    // gets the default one.
    let header = device
        .and_then(|d| d.u64_at(&["content", "header_size"]))
        .filter(|&h| header_size_ok(h))
        .unwrap_or(DEFAULT_HEADER);
    let offset = whole.saturating_sub(inner);
    // cryptsetup takes a data offset of whole 4 KiB only.
    if offset < 2 * header + KEYSLOTS_ROOM
        || offset % 4096 != 0
        || inner == 0
        || inner % sector != 0
    {
        return Err(format!(
            "the device has {whole} bytes and the opened container {inner}, which leaves no room for a header cryptsetup makes"
        ));
    }
    Ok((offset, sector))
}

/// The layout V with what can be known of its unread containers: a kept
/// header's content read from its file (`--luks-header-dir`, or beside the
/// layout), another's `segments` from `geometry`.  A kept header whose file
/// is there and can't be read either gets `KEPT_UNREAD`, and with
/// --accept-luks-defaults is made anew: `storage.luks_headers` drops it (but
/// not a `sealed_system`'s own, which stays refused).
/// None when no container is unread, or only ones whose kept header's file
/// isn't there or isn't the one the dump kept: so any other dump's layout is
/// as it was, byte for byte.
pub(crate) fn completed(v: &Value, opts: &Options) -> Option<Value> {
    // autorewritten
    let mut found: Vec<(&Value, &str, &Value)> = Vec::new();
    each_device(v, &mut |d| {
        if let (Some(dev), Some(content)) = (d.get_str("name"), d.get("content")) {
            if unread(content).is_some() {
                found.push((d, dev, content));
            }
        }
    });
    let mut out: Option<Value> = None;
    for (device, dev, content) in found {
        let mut content = content.clone();
        let mut made_anew = false;
        if let Some(h) = crate::luksheader::kept(v, dev) {
            let file = crate::luksheader::path_at_load(
                opts.luks_header_dir.as_deref(),
                &opts.layout,
                h.get_str("file").unwrap_or_default(),
            );
            // Not the file the dump kept, or not there: said in assemble.
            if crate::luksheader::check_file(&file, h).is_some() {
                continue;
            }
            match crate::luksheader::read_kept(&file, content.get_str("uuid")) {
                Ok(read) => content = read,
                Err(why) => {
                    content.put(KEPT_UNREAD, why);
                    let name = super::unrecognised::called(device, dev);
                    let mut accepted = opts.accept_luks_defaults.iter();
                    made_anew = accepted.any(|a| *a == dev || *a == name)
                        && sealed_system(v, dev).is_none();
                }
            }
        }
        if unread(&content).is_some() && content.at(&["segments", "0"]).is_none() {
            if let Ok((offset, sector)) = geometry(v, dev) {
                let segment = Obj::new()
                    .set("id", "0")
                    .set("type", "crypt")
                    .set("offset", offset.to_string())
                    .set("size", "dynamic")
                    .set("sector_size", sector);
                content.put("segments", vec![segment]);
            }
        }
        let out = out.get_or_insert_with(|| v.clone());
        set_content(out, dev, &content);
        if made_anew {
            let headers = out.at_mut(&["storage", "luks_headers"]);
            if let Some(all) = headers.and_then(Value::as_array_mut) {
                all.retain(|h| h.get_str("device") != Some(dev));
            }
        }
    }
    out
}

/// The sections of `storage` whose devices can hold a container.
const SECTIONS: [&str; 3] = ["disks", "md_arrays", "dm_devices"];

/// Calls F with every device of `SECTIONS`, each before its partitions.
fn each_device<'a>(v: &'a Value, f: &mut dyn FnMut(&'a Value)) {
    for section in SECTIONS {
        for d in v.arr_at(&["storage", section]) {
            f(d);
            d.arr_at(&["partitions"]).iter().for_each(&mut *f);
        }
    }
}

/// Gives every device of `SECTIONS` named DEV, and every such partition, the
/// content C.
fn set_content(v: &mut Value, dev: &str, c: &Value) {
    // autorewritten
    let set = |d: &mut Value| {
        if d.get_str("name") == Some(dev) {
            d.put("content", c.clone());
        }
    };
    for section in SECTIONS {
        let devices = v.at_mut(&["storage", section]);
        for d in devices.and_then(Value::as_array_mut).into_iter().flatten() {
            set(d);
            let partitions = d.get_mut("partitions").and_then(Value::as_array_mut);
            partitions.into_iter().flatten().for_each(set);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse as json;
    use crate::luksheader::sample::{backup, json as metadata};

    /// V with CHANGES made, each `PATH = JSON`, one a line.
    fn with(v: &Value, changes: &str) -> Value {
        // autorewritten
        let mut v = v.clone();
        let changes = changes.replace("PART", "storage disks 0 partitions 0");
        let changes = changes.replace("OPENED", "storage dm_devices 1");
        for (path, to) in changes.lines().filter_map(|c| c.split_once(" = ")) {
            let path: Vec<&str> = path.split_whitespace().collect();
            let (key, parent) = path.split_last().unwrap();
            v.at_mut(parent).expect(to).put(key, json(to).expect(to));
        }
        v
    }

    /// An unread container on the partition sda1, of 32 MiB, opened as
    /// dm-0, of 24 MiB.
    fn small() -> Value {
        json(r#"{"boot": {}, "storage": {
            "disks": [{"name": "sda", "partitions": [{"name": "sda1", "size_bytes": 33554432, "content":
              {"type": "crypto_LUKS", "version": "2", "uuid": "0a0a-1", "header_size": 16384, "json_error": "bad"}}]}],
            "md_arrays": [{"name": "md0"}],
            "dm_devices": [{"name": "dm-9", "slaves": ["sda2"]},
              {"name": "dm-0", "slaves": ["sda1"], "size_bytes": 25165824, "logical_sector_size": 512,
               "dm": {"target": "crypt", "crypt_type": "LUKS2", "luks_uuid": "0A0A-1"}}]}}"#)
        .unwrap()
    }

    #[test]
    fn unread_says_why_for_luks2_only() {
        // autorewritten
        for (change, want) in [
            ("", Some("bad")),
            ("PART content version = null", Some("bad")),
            ("PART content json_error = [0, 1]", Some("[0,1]")),
            (r#"PART content json_error = """#, Some("")),
            ("PART content json_error = null", None),
            (r#"PART content version = "1""#, None),
            (r#"PART content type = "ext4""#, None),
        ] {
            let v = with(&small(), change);
            let c = v.at(&["storage", "disks", "0", "partitions", "0", "content"]);
            assert_eq!(c.and_then(unread).as_deref(), want, "{change}");
        }
    }

    #[test]
    fn a_sealed_system_is_known_by_its_encrypted_partitions() {
        // autorewritten
        let core = r#"boot snapcore = {"partitions": [{}, {"device": "sda1", "encrypted": true}]}"#;
        let gnome =
            r#"boot sysupdate = {"gnomeos": {"root": {"device": "sda1", "encrypted": true}}}"#;
        // Ubuntu Core's word alone counts where there is one.
        let both = format!("{gnome}\nboot snapcore = {{}}");
        let mut cases = vec![(String::new(), None), (both, None)];
        for (boot, system) in [(core, "Ubuntu Core"), (gnome, "GNOME OS")] {
            cases.push((boot.to_string(), Some(system)));
            cases.push((boot.replace("true", "false"), None));
            cases.push((boot.replace("true", "null"), None));
            cases.push((boot.replace("sda1", "sda2"), None));
        }
        for (boot, want) in cases {
            let v = with(&small(), &boot);
            assert_eq!(sealed_system(&v, "sda1"), want, "{boot}");
            assert!(!kept_unread(&v), "no header was kept: {boot}");
            let kept = "PART content kept_header_unread = null";
            assert_eq!(kept_unread(&with(&v, kept)), want.is_some(), "{boot}");
        }
    }

    #[test]
    fn geometry_is_known_or_why_not() {
        // autorewritten
        let not_one = Err("the dump doesn't have exactly one device opened on it");
        let not_this = Err("what the dump has opened on it isn't this LUKS2 container");
        let no_sizes =
            Err("the dump doesn't give the sizes of the device and the opened container");
        let no_sector = Err("the dump doesn't give the opened container's sector size");
        // The least offset: two header copies of 16 KiB and the keyslots' room.
        let least = (32 << 10) + (1 << 20);
        let at_least = "PART content header_size = null\nOPENED size_bytes = 32473088";
        for (change, want) in [
            ("", Ok((8 << 20, 512))),
            ("OPENED logical_sector_size = 1024", Ok((8 << 20, 1024))),
            ("OPENED logical_sector_size = 2048", Ok((8 << 20, 2048))),
            ("OPENED logical_sector_size = 8192", no_sector),
            (r#"OPENED slaves = ["sda2"]"#, not_one),
            (r#"storage dm_devices 0 slaves = ["sda3", "sda1"]"#, not_one),
            (r#"OPENED dm target = "linear""#, not_this),
            (r#"OPENED dm crypt_type = "LUKS1""#, not_this),
            (r#"OPENED dm luks_uuid = "0a0a-2""#, not_this),
            ("PART content uuid = null", not_this),
            ("OPENED dm luks_uuid = null", Ok((8 << 20, 512))),
            ("OPENED size_bytes = null", no_sizes),
            ("PART size_bytes = null", no_sizes),
            (at_least, Ok((least, 512))),
            ("PART content header_size = 2097152", Ok((8 << 20, 512))),
            // One cryptsetup doesn't make counts as 16 KiB.
            ("PART content header_size = 3932160", Ok((8 << 20, 512))),
        ] {
            let got = geometry(&with(&small(), change), "sda1");
            assert_eq!(got, want.map_err(str::to_string), "{change}");
        }
        // Nothing in it; more than the device; 4 KiB short of the least offset;
        // one not of whole 4 KiB; not whole sectors; no room for a big header.
        for (whole, inner, more) in [
            (33_554_432_u64, 0_u64, ""),
            (33_554_432, 67_108_864, ""),
            (33_554_432, 32_477_184, "PART content header_size = null"),
            (33_554_432, 25_165_312, ""),
            (33_553_920, 25_165_312, "OPENED logical_sector_size = 4096"),
            (33_554_432, 25_165_824, "PART content header_size = 4194304"),
        ] {
            let sizes = format!("PART size_bytes = {whole}\nOPENED size_bytes = {inner}\n{more}");
            let want = format!(
                "the device has {whole} bytes and the opened container {inner}, which leaves no room for a header cryptsetup makes"
            );
            let got = geometry(&with(&small(), &sizes), "sda1");
            assert_eq!(got, Err(want), "{sizes}");
        }
    }

    #[test]
    fn an_unread_container_gets_its_segment_wherever_it_is() {
        // autorewritten
        let opts = Options::new("l.json");
        let unread = r#"{"type": "crypto_LUKS", "json_error": "WHY"}"#;
        let segments = r#"[{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "sector_size": 512}]"#;
        let read = unread.replace('}', &format!(r#", "segments": {segments}}}"#));
        // On a partition; and on a disk, an array, a mapping of its name too:
        // then both get the later one's, a disk's partitions coming after it.
        for at in "disks 0 partitions 0,disks 0,md_arrays 0,dm_devices 0".split(',') {
            let later = if at == "disks 0" { "part" } else { "own" };
            let at = format!("storage {at}");
            let sda1 = format!("{at} name = \"sda1\"\n{at} size_bytes = 33554432");
            let v = with(&small(), &sda1);
            let v = with(&v, "OPENED dm luks_uuid = null");
            let [part, own] = ["part", "own"].map(|why| unread.replace("WHY", why));
            let v = with(&v, &format!("PART content = {part}\n{at} content = {own}"));
            let read = read.replace("WHY", later);
            let want = with(&v, &format!("{at} content = {read}\nPART content = {read}"));
            assert_eq!(completed(&v, &opts), Some(want), "{at}");
        }
        // One it has stays; one that can't be told isn't made up.
        for (change, some) in [
            (r#"PART content segments = [{"id": "7"}]"#, true),
            ("storage dm_devices = []", true),
            ("PART content json_error = null", false),
        ] {
            let v = with(&small(), change);
            assert_eq!(completed(&v, &opts), some.then_some(v), "{change}");
        }
    }

    #[test]
    fn a_kept_header_is_read_from_its_file_or_dropped_on_the_flag() {
        // autorewritten
        let dir = crate::testutil::TempDir::new("luksunread");
        let [good, other] =
            ["0a0a-1", "0b0b-2"].map(|u| backup(u, &metadata(4 << 20, 8_355_840), true));
        let sealed = r#"boot snapcore = {"partitions": [{"device": "sda1", "encrypted": true}]}"#;
        // Then: the offset, whether it is `KEPT_UNREAD`, the headers left.
        let told = Some("8388608");
        let kept = Some("the header in its file has another UUID");
        let closed = "storage dm_devices = []";
        let changed = r#"storage luks_headers 0 sha256 = "0""#;
        for (what, bytes, accept, change, want) in [
            ("read", &good, "sda1", "", Some((Some("4194304"), None, 2))),
            ("another file", &good, "sda1", changed, None),
            ("not accepted", &other, "sda", "", Some((told, kept, 2))),
            ("accepted", &other, "sda1", "", Some((told, kept, 1))),
            ("an LV", &other, "vg/lv", "", Some((told, kept, 1))),
            ("sealed", &other, "sda1", sealed, Some((told, kept, 2))),
            ("not opened", &other, "sda1", closed, Some((None, kept, 1))),
        ] {
            std::fs::write(dir.path().join("h.img"), bytes).unwrap();
            let sha = crate::bytes::sha256_hex(bytes);
            let kept = format!(r#"{{"device": "sda1", "file": "h.img", "sha256": "{sha}"}}"#);
            let v = with(&small(), &format!("storage luks_headers = [{kept}, {{}}]"));
            let v = with(&with(&v, r#"PART dm = {"vg": "vg", "lv": "lv"}"#), change);
            // (Beside the layout: the callers' tests give --luks-header-dir.)
            let mut opts = Options::new(&format!("{}/l.json", dir.path().display()));
            opts.accept_luks_defaults = vec![accept.to_string()];
            let got = completed(&v, &opts);
            let got = got.as_ref().map(|v| {
                let part = &v.arr_at(&["storage", "disks", "0", "partitions"])[0];
                let offset = part.str_at(&["content", "segments", "0", "offset"]);
                let left = v.arr_at(&["storage", "luks_headers"]).len();
                (offset, part.str_at(&["content", KEPT_UNREAD]), left)
            });
            assert_eq!(got, want, "{what}");
        }
        // One whose file is gone leaves the others theirs.
        let v = r#"storage luks_headers = [{"device": "sda1", "file": "gone"}]
            storage md_arrays 0 size_bytes = 33554432
            storage md_arrays 0 content = {"type": "crypto_LUKS", "json_error": "bad"}
            OPENED slaves = ["md0"]
            OPENED dm luks_uuid = null"#;
        let got = completed(&with(&small(), v), &Options::new("l.json")).unwrap();
        let md0 = &got.arr_at(&["storage", "md_arrays"])[0];
        assert_eq!(md0.str_at(&["content", "segments", "0", "offset"]), told);
    }
}
