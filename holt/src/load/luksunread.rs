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
