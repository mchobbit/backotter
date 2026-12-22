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
//! One load makes anew gets the data offset and sector size of the opened
//! container (`geometry`): the mapping then has the size it had there, so
//! what was in it fits whatever the header said.

use super::Options;
use crate::json::{Obj, Value};

/// Why the dump couldn't read the metadata of the LUKS2 content C
/// (probe/luks.rs's `json_error`); None when it did, or for LUKS1.
pub(crate) fn unread(c: &Value) -> Option<String> {
    if c.get_str("type") != Some("crypto_LUKS") || c.get_str("version") == Some("1") {
        return None;
    }
    c.get("json_error")
        .filter(|e| !e.is_null())
        .map(|e| e.as_str().map_or_else(|| e.compact(), str::to_string))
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
    let sealed = |d: &Value| d.get_str("device") == Some(dev) && d.get("encrypted") == Some(&Value::Bool(true));
    if let Some(sc) = super::snapcore::of(v) {
        sc.get("partitions")
            .and_then(Value::as_array)
            .is_some_and(|p| p.iter().any(sealed))
            .then_some("Ubuntu Core")
    } else {
        super::gnomeos::of(v)
            .and_then(|g| g.get("root"))
            .is_some_and(sealed)
            .then_some("GNOME OS")
    }
}

/// Whether a container layout V's system seals (`sealed_system`) has a kept
/// header nothing can read (`KEPT_UNREAD`), so it isn't written back.
pub(crate) fn kept_unread(v: &Value) -> bool {
    let mut any = false;
    each_device(v, &mut |d| {
        any |= d.at(&["content", KEPT_UNREAD]).is_some()
            && d.get_str("name").is_some_and(|n| sealed_system(v, n).is_some());
    });
    any
}

/// The room for keyslots, past both metadata copies, a container made anew
/// needs: a passphrase's, a key file's and a temporary key's (258048 bytes
/// each for a 64-byte volume key).
const KEYSLOTS_ROOM: u64 = 1 << 20;

/// Whether cryptsetup makes a LUKS2 header of H bytes
/// (`--luks2-metadata-size`): 16 KiB to 4 MiB, a power of two.
pub(crate) fn header_size_ok(h: u64) -> bool {
    (16 << 10..=4 << 20).contains(&h) && h.is_power_of_two()
}

/// Where the data of the container on DEV (layout V) begins, and its sector
/// size, from what the dump says of the device and of the one mapping opened
/// on it: (offset, sector size), in bytes.  Err: why they can't be told so
/// that a container made with them surely holds what was in it.
pub(crate) fn geometry(v: &Value, dev: &str) -> Result<(u64, u64), String> {
    let size = |d: &Value| d.get("size_bytes").and_then(Value::as_u64);
    let on: Vec<&Value> = v
        .at(&["storage", "dm_devices"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| {
            d.get("slaves")
                .and_then(Value::as_array)
                .is_some_and(|s| s.iter().any(|x| x.as_str() == Some(dev)))
        })
        .collect();
    let device = super::layout::device_in(v, dev);
    let uuid = device.and_then(|d| d.str_at(&["content", "uuid"]));
    let [dm] = on[..] else {
        return Err("the dump doesn't have exactly one device opened on it".into());
    };
    let crypt = dm.str_at(&["dm", "target"]) == Some("crypt")
        && dm.str_at(&["dm", "crypt_type"]) == Some("LUKS2")
        && dm
            .str_at(&["dm", "luks_uuid"])
            .is_none_or(|u| uuid.is_some_and(|w| w.eq_ignore_ascii_case(u)));
    if !crypt {
        return Err("what the dump has opened on it isn't this LUKS2 container".into());
    }
    let (Some(whole), Some(inner)) = (device.and_then(size), size(dm)) else {
        return Err("the dump doesn't give the sizes of the device and the opened container".into());
    };
    let ss = dm
        .get("logical_sector_size")
        .and_then(Value::as_u64)
        .filter(|s| matches!(s, 512 | 1024 | 2048 | 4096))
        .ok_or("the dump doesn't give the opened container's sector size")?;
    let header = device
        .and_then(|d| d.at(&["content", "header_size"]))
        .and_then(Value::as_u64)
        .filter(|&h| header_size_ok(h))
        .unwrap_or(16 << 10);
    let least = header.saturating_mul(2).saturating_add(KEYSLOTS_ROOM);
    let off = whole.saturating_sub(inner);
    // cryptsetup takes a data offset of whole 4 KiB only.
    if off < least || off % 4096 != 0 || inner == 0 || inner % ss != 0 {
        return Err(format!(
            "the device has {whole} bytes and the opened container {inner}, which leaves no room for a header cryptsetup makes"
        ));
    }
    Ok((off, ss))
}

/// The layout V with what can be known of its unread containers: a kept
/// header's content read from its file (`--luks-header-dir`, or beside the
/// layout), another's `segments` from `geometry`.  A kept header whose file
/// is there and can't be read either gets `KEPT_UNREAD`, and with
/// --accept-luks-defaults is made anew: `storage.luks_headers` drops it (but
/// not a `sealed_system`'s own, which stays refused).
/// None when there is nothing to add, so any other dump's layout is as it
/// was, byte for byte.
pub(crate) fn completed(v: &Value, opts: &Options) -> Option<Value> {
    let mut found: Vec<(String, String, Value)> = Vec::new();
    each_device(v, &mut |d| {
        if let (Some(n), Some(c)) = (d.get_str("name"), d.get("content")) {
            if unread(c).is_some() {
                found.push((
                    n.to_string(),
                    super::unrecognised::called(d, n),
                    c.clone(),
                ));
            }
        }
    });
    let mut out: Option<Value> = None;
    let mut dropped: Vec<String> = Vec::new();
    for (dev, name, mut c) in found {
        if let Some(h) = crate::luksheader::kept(v, &dev) {
            let file = crate::luksheader::path_at_load(
                opts.luks_header_dir.as_deref(),
                &opts.layout,
                h.get_str("file").unwrap_or_default(),
            );
            // Not the file the dump kept, or not there: said in assemble.
            if crate::luksheader::check_file(&file, h).is_some() {
                continue;
            }
            match crate::luksheader::read_kept(&file, c.get_str("uuid")) {
                Ok(read) => c = read,
                Err(e) => {
                    c.put(KEPT_UNREAD, e);
                    let given = &opts.accept_luks_defaults;
                    if sealed_system(v, &dev).is_none() && (given.contains(&dev) || given.contains(&name)) {
                        dropped.push(dev.clone());
                    }
                }
            }
        }
        if unread(&c).is_some() && c.at(&["segments", "0"]).is_none() {
            if let Ok((off, ss)) = geometry(v, &dev) {
                let seg = Obj::new()
                    .set("id", "0")
                    .set("type", "crypt")
                    .set("offset", off.to_string())
                    .set("size", "dynamic")
                    .set("sector_size", ss)
                    .build();
                c.put("segments", Value::Arr(vec![seg]));
            }
        }
        set_content(out.get_or_insert_with(|| v.clone()), &dev, &c);
    }
    if !dropped.is_empty() {
        if let Some(all) = out
            .as_mut()
            .and_then(|o| o.at_mut(&["storage", "luks_headers"]))
            .and_then(Value::as_array_mut)
        {
            all.retain(|h| !dropped.iter().any(|d| h.get_str("device") == Some(d)));
        }
    }
    out
}

/// The sections of `storage` whose devices can hold a container.
const SECTIONS: [&str; 3] = ["disks", "md_arrays", "dm_devices"];

fn each_device<'a>(v: &'a Value, f: &mut dyn FnMut(&'a Value)) {
    for sec in SECTIONS {
        let devs = v.at(&["storage", sec]).and_then(Value::as_array);
        for d in devs.into_iter().flatten() {
            f(d);
            let parts = d.get("partitions").and_then(Value::as_array);
            for p in parts.into_iter().flatten() {
                f(p);
            }
        }
    }
}

fn set_content(v: &mut Value, dev: &str, c: &Value) {
    for sec in SECTIONS {
        let devs = v.at_mut(&["storage", sec]).and_then(Value::as_array_mut);
        for d in devs.into_iter().flatten() {
            if d.get_str("name") == Some(dev) {
                d.put("content", c.clone());
            }
            let parts = d.get_mut("partitions").and_then(Value::as_array_mut);
            for p in parts.into_iter().flatten() {
                if p.get_str("name") == Some(dev) {
                    p.put("content", c.clone());
                }
            }
        }
    }
}
