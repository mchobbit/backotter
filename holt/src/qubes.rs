//! Qubes OS in `bko-holt dump` (docs/design/qubes.md), and the generic
//! pieces it needed:
//!
//! - **storage.qubes**: the pools and volumes `/var/lib/qubes/qubes.xml`
//!   names, read from dom0's root, so the dump says which qube each LV is;
//! - **raw volumes**: which LVs a backup takes as their bytes (a sparse
//!   image file at `/.bko-holt/raw/VG/LV.img` in the backup's tree) rather
//!   than as a filesystem: Qubes's volumes, thin snapshots and their
//!   origins, and generally an LV holding a partition table or nothing
//!   bko-holt load can make (`raw_volumes`);
//! - **thin usage**: a thin pool's used data and metadata and each thin
//!   LV's mapped bytes, from `dmsetup status`, for load's fit by
//!   provisioned data;
//! - **inactive LVs**: thin, linear and striped ones activated read-only for
//!   the dump and let go after (`activate_inactive`; by the next dump where
//!   this one is killed: `leftovers`), each then a raw volume; those nothing
//!   read, which dump warns of and load refuses (`inactive_lvs`);
//! - **active LVs** with a filesystem that nothing mounts, or with what
//!   nothing has open (`unopened`), which dump warns of
//!   (`warn_unmounted_lvs`);
//! - **boot.xen**: the Xen hypervisor GRUB boots dom0 through.

use crate::json::{Obj, Value};
use crate::sys::{RUN_DIR, Sys};

/// Where Qubes keeps its qubes and their volumes.
pub(crate) const XML: &str = "/var/lib/qubes/qubes.xml";

/// The directory of the backup's tree that holds the raw volumes' images,
/// one per LV at `RAW_DIR/VG/LV.img`.
pub(crate) const RAW_DIR: &str = "/.bko-holt/raw";

/// The release os-release's ID gives Qubes.
pub(crate) const OS_ID: &str = "qubes";

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

// ---- qubes.xml ------------------------------------------------------------

/// One `<tag a="b">` (or `</tag>`, `<tag/>`) of an XML document, and the
/// text after it up to the next tag.
#[derive(Debug, Clone, PartialEq)]
struct Tag {
    name: String,
    close: bool,
    empty: bool,
    attrs: Vec<(String, String)>,
    text: String,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The document's tags in order (comments, declarations and CDATA left out).
fn tags(text: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map_or("", |j| &r[j + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let body = &rest[..end];
        rest = &rest[end + 1..];
        if body.starts_with('?') || body.starts_with('!') {
            continue;
        }
        let text_end = rest.find('<').unwrap_or(rest.len());
        let txt = unescape(rest[..text_end].trim());
        let close = body.starts_with('/');
        let empty = body.ends_with('/');
        let body = body.trim_start_matches('/').trim_end_matches('/');
        let name_end = body.find(char::is_whitespace).unwrap_or(body.len());
        let name = body[..name_end].to_string();
        let mut attrs = Vec::new();
        let mut a = &body[name_end..];
        while let Some(eq) = a.find('=') {
            let key = a[..eq].trim().to_string();
            let after = a[eq + 1..].trim_start();
            let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                break;
            };
            let Some(close_q) = after[1..].find(q) else {
                break;
            };
            attrs.push((key, unescape(&after[1..1 + close_q])));
            a = &after[close_q + 2..];
        }
        out.push(Tag {
            name,
            close,
            empty,
            attrs,
            text: txt,
        });
    }
    out
}

fn attr<'a>(t: &'a Tag, k: &str) -> Option<&'a str> {
    t.attrs
        .iter()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v.as_str())
}

/// qubes.xml as storage.qubes records it: its pools (name, driver, and for
/// LVM the volume group and thin pool) and every qube's volumes (qube,
/// its class, volume name, pool, vid, `revisions_to_keep`, size, and the
/// `snap_on_start/save_on_stop` flags).  Nothing else of the file.
pub(crate) fn parse_xml(text: &str) -> Value {
    let mut pools = Vec::new();
    let mut volumes = Vec::new();
    let all = tags(text);
    let mut i = 0;
    // The domain being read: its class, name, and volumes so far.
    let mut dom: Option<(Option<String>, Option<String>, Vec<Obj>)> = None;
    let mut depth_props = 0usize;
    while i < all.len() {
        let t = &all[i];
        match (t.name.as_str(), t.close) {
            ("pool", false) => {
                let mut o = Obj::new()
                    .set("name", attr(t, "name"))
                    .set("driver", attr(t, "driver"));
                for k in ["volume_group", "thin_pool", "dir_path", "revisions_to_keep"] {
                    o.put_some(k, attr(t, k));
                }
                pools.push(o.build());
            }
            ("domain", false) => {
                dom = Some((attr(t, "class").map(str::to_string), None, Vec::new()));
                depth_props = 0;
            }
            ("domain", true) => {
                if let Some((class, name, vols)) = dom.take() {
                    for v in vols {
                        let mut o = Obj::new()
                            .set("qube", name.clone())
                            .set("class", class.clone());
                        o.0.extend(v.0);
                        volumes.push(o.build());
                    }
                }
            }
            ("properties", false) if !t.empty => depth_props += 1,
            ("properties", true) => depth_props = depth_props.saturating_sub(1),
            ("property", false) if depth_props == 1 && attr(t, "name") == Some("name") => {
                if let Some(d) = dom.as_mut() {
                    if d.1.is_none() {
                        d.1 = Some(t.text.clone());
                    }
                }
            }
            ("volume", false) => {
                if let Some((_, _, vols)) = dom.as_mut() {
                    let flag = |k: &str| attr(t, k).map(|v| v.eq_ignore_ascii_case("true"));
                    vols.push(
                        Obj::new()
                            .set("volume", attr(t, "name"))
                            .set("pool", attr(t, "pool"))
                            .set("vid", attr(t, "vid"))
                            .set(
                                "revisions_to_keep",
                                attr(t, "revisions_to_keep").and_then(|v| v.parse::<u64>().ok()),
                            )
                            .set(
                                "size_bytes",
                                attr(t, "size").and_then(|v| v.parse::<u64>().ok()),
                            )
                            .set("snap_on_start", flag("snap_on_start"))
                            .set("save_on_stop", flag("save_on_stop"))
                            .set("rw", flag("rw")),
                    );
                }
            }
            _ => {}
        }
        i += 1;
    }
    Obj::new()
        .set("xml", XML)
        .set("pools", pools)
        .set("volumes", volumes)
        .build()
}

/// storage.qubes: qubes.xml read from the system's root, when it is Qubes's
/// dom0 (os-release ID=qubes) and the file is there.
pub(crate) fn read(sys: &Sys, os_id: Option<&str>) -> Option<Value> {
    if os_id != Some(OS_ID) {
        return None;
    }
    match sys.read(XML) {
        Some(t) => Some(parse_xml(&t)),
        None => {
            sys.warn(format!("Qubes OS: {XML} couldn't be read, so the dump doesn't say which qube each LV is; the LVs in its pools are still taken as raw volumes by the general rule"));
            None
        }
    }
}

/// The qube volume (qube, volume) LV `vg/lv` is, by its vid: the volume
/// itself, its -snap (while the qube runs) or one of its revisions
/// (`-TIMESTAMP-back`).
pub(crate) fn volume_of<'a>(qubes: &'a Value, vg: &str, lv: &str) -> Option<&'a Value> {
    qubes
        .get("volumes")
        .and_then(Value::as_array)?
        .iter()
        .find(|v| {
            let Some((vvg, base)) = s(v, "vid").and_then(|id| {
                id.split_once('/')
                    .map(|(a, b)| (a.to_string(), b.to_string()))
            }) else {
                return false;
            };
            if vvg != vg {
                return false;
            }
            if lv == base || lv == format!("{base}-snap") {
                return true;
            }
            lv.strip_prefix(&format!("{base}-"))
                .and_then(|r| r.strip_suffix("-back"))
                .is_some_and(|ts| !ts.is_empty() && ts.bytes().all(|b| b.is_ascii_digit()))
        })
}

// ---- raw volumes ----------------------------------------------------------

/// Content types bko-holt load makes (format's, or assemble's): an LV that
/// holds anything else, unmounted, is taken raw.
const MADE: [&str; 17] = [
    "ext2",
    "ext3",
    "ext4",
    "xfs",
    "btrfs",
    "f2fs",
    "vfat",
    "msdos",
    "swap",
    "bcachefs",
    "nilfs2",
    "jfs",
    "crypto_LUKS",
    "LVM2_member",
    "linux_raid_member",
    "zfs_member",
    "xfs_external_log",
];

/// The image path of VG/LV in the backup's tree.
pub(crate) fn image_path(vg: &str, lv: &str) -> String {
    format!("{RAW_DIR}/{vg}/{lv}.img")
}

/// The devices among DM (`storage.dm_devices`) that the kernel lists as
/// members of a mounted multi-device filesystem: btrfs's
/// `/sys/fs/btrfs/UUID/devices/NAME`, bcachefs's
/// `/sys/fs/bcachefs/UUID/dev-N/block` (a link to NAME's device).  Both are
/// there only while the filesystem is mounted, and name only the devices it
/// has open: a member mountinfo doesn't name is in use all the same
/// (immutable-1), and a thin snapshot of a member, which carries the same
/// UUID, isn't one.
pub(crate) fn mounted_fs_members(sys: &Sys, dm: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for d in dm {
        let (Some(name), Some(ty), Some(uuid)) = (
            s(d, "name"),
            d.at(&["content", "type"]).and_then(Value::as_str),
            d.at(&["content", "uuid"])
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty() && !u.contains('/')),
        ) else {
            continue;
        };
        let member = match ty {
            "btrfs" => sys.exists(&format!("/sys/fs/btrfs/{uuid}/devices/{name}")),
            "bcachefs" => {
                let dir = format!("/sys/fs/bcachefs/{uuid}");
                sys.list(&dir)
                    .iter()
                    .filter(|e| e.starts_with("dev-"))
                    .filter_map(|e| sys.readlink(&format!("{dir}/{e}/block")))
                    .any(|l| l.rsplit('/').next() == Some(name.as_str()))
            }
            _ => false,
        };
        if member {
            out.push(name);
        }
    }
    out
}

/// Whether holder H of an LV of volume group VG is something load makes
/// on it again (immutable-1; load/rawvol.rs `made_on_raw` refuses the
/// same on a raw volume): a LUKS container (`dm_json`'s crypt of type
/// LUKS*), an md array (one of MD), or an LV of another volume group, which
/// lies on it.  Anything else load doesn't make (a kpartx partition
/// mapping, a hand-made linear, dm-integrity, bcache, a plain dm-crypt:
/// load refuses one with a real key, and leaves a random-key one to
/// crypttab), so it writes the LV's image with nothing over it.
fn made_again(h: &str, vg: &str, dm: &[Value], md: &[Value]) -> bool {
    if md.iter().any(|m| s(m, "name").as_deref() == Some(h)) {
        return true;
    }
    let Some(x) = dm.iter().find(|x| s(x, "name").as_deref() == Some(h)) else {
        return false;
    };
    let at = |k: &str| x.at(&["dm", k]).and_then(Value::as_str);
    match at("target") {
        Some("crypt") => at("crypt_type").is_some_and(|t| t.starts_with("LUKS")),
        Some("lvm") => at("vg").is_some_and(|g| g != vg),
        _ => false,
    }
}

/// The LV devices among DM in use though nothing mounts them themselves
/// (immutable-1): one with a holder load makes on it again (`made_again`:
/// open whether or not what is on that is mounted), or a member of a
/// multi-device filesystem mounted through another of its devices
/// (`mounted_fs_members`).  Its image would be written under what load
/// makes on it, so it is no raw volume.  A holder load doesn't make keeps
/// the LV raw: its image is all that brings back what is on it.  MD:
/// `storage.md_arrays`.
pub(crate) fn stacked_in_use(sys: &Sys, dm: &[Value], md: &[Value]) -> Vec<String> {
    let mut out = mounted_fs_members(sys, dm);
    for d in dm {
        let (Some(name), Some("lvm"), Some(vg)) = (
            s(d, "name"),
            d.at(&["dm", "target"]).and_then(Value::as_str),
            d.at(&["dm", "vg"]).and_then(Value::as_str),
        ) else {
            continue;
        };
        let held = d
            .get("holders")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|h| made_again(h, vg, dm, md));
        if held && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Which LVs are raw volumes, and why: marks each such dm device with
/// `raw_volume` {image, why, qube, volume} and gives its backup source.
/// The rule, in order: a mounted LV never (its files are backed up), nor
/// one in use under what load makes on it (IN_USE, `stacked_in_use`: its
/// files, if mounted, are backed up through that); a
/// Qubes volatile volume never (made empty); a volume qubes.xml names
/// (its revisions and -snap too); a thin LV that is a snapshot, or the
/// origin of one; an LV holding a partition table; an LV holding nothing
/// bko-holt recognises, or a type load can't make; whatever it holds
/// but swap, one that was inactive until the dump activated it (ACTIVATED,
/// as `VG/LV`): nothing mounts it, so no backup of files has what is on it;
/// and a PV of a volume group of its own that this system has nothing of
/// in use (a guest's, straight on its disk: `inner_vgs`).
/// An unmounted filesystem load can make on an LV that was active stays a
/// filesystem (made empty, as before).  `activated` in a `raw_volume` says
/// the dump activated the LV, as whoever makes the backup must.
pub(crate) fn raw_volumes(
    dm: &mut [Value],
    lvm: &Value,
    qubes: Option<&Value>,
    activated: &[String],
    in_use: &[String],
) -> Vec<Value> {
    let vgs = lvm
        .get("volume_groups")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let lv_of = |vg: &str, lv: &str| -> Option<(Value, Value)> {
        let g = vgs.iter().find(|g| s(g, "name").as_deref() == Some(vg))?;
        let l = g
            .get("logical_volumes")
            .and_then(Value::as_array)?
            .iter()
            .find(|l| s(l, "name").as_deref() == Some(lv))?;
        Some((g.clone(), l.clone()))
    };
    let inner = inner_vgs(dm, &vgs);
    let mut sources = Vec::new();
    for d in dm.iter_mut() {
        if d.at(&["dm", "target"]).and_then(Value::as_str) != Some("lvm")
            || d.at(&["dm", "lv_layer"]).is_some_and(|x| !x.is_null())
        {
            continue;
        }
        let (Some(vg), Some(lv)) = (
            d.at(&["dm", "vg"])
                .and_then(Value::as_str)
                .map(str::to_string),
            d.at(&["dm", "lv"])
                .and_then(Value::as_str)
                .map(str::to_string),
        ) else {
            continue;
        };
        let Some((g, l)) = lv_of(&vg, &lv) else {
            continue;
        };
        let visible = l
            .get("status")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("VISIBLE")));
        if !visible
            || d.get("mounted_at")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
            || s(d, "name").is_some_and(|n| in_use.contains(&n))
        {
            continue;
        }
        let seg = l.at(&["segments", "0"]).cloned().unwrap_or(Value::Null);
        let thin = s(&seg, "type").as_deref() == Some("thin");
        let origin = thin.then(|| s(&seg, "origin")).flatten();
        let is_origin = thin
            && g.get("logical_volumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|o| {
                    o.at(&["segments", "0", "origin"]).and_then(Value::as_str) == Some(lv.as_str())
                });
        let q = qubes.and_then(|q| volume_of(q, &vg, &lv));
        let here = activated.contains(&format!("{vg}/{lv}"));
        let content_type = d
            .at(&["content", "type"])
            .and_then(Value::as_str)
            .map(str::to_string);
        let why = if q.is_some_and(|v| s(v, "volume").as_deref() == Some("volatile")) {
            None
        } else if let Some(v) = q {
            Some(format!(
                "qube {}'s {} volume, as qubes.xml names it",
                s(v, "qube").unwrap_or_default(),
                s(v, "volume").unwrap_or_default()
            ))
        } else if let Some(o) = &origin {
            Some(format!("a thin snapshot of {vg}/{o}"))
        } else if is_origin {
            Some("the origin of thin snapshots".to_string())
        } else if d.get("partition_table").is_some_and(|t| !t.is_null()) {
            Some("it holds a partition table (a disk image)".to_string())
        } else {
            match &content_type {
                None => Some("nothing bko-holt recognises is on it".to_string()),
                Some(t) if !MADE.contains(&t.as_str()) => {
                    Some(format!("it holds {t}, which bko-holt load can't make"))
                }
                Some(t) if here && t != "swap" => {
                    Some(format!("{WAS_INACTIVE}, so no backup of files has its {t}"))
                }
                Some(_) => s(d, "name")
                    .and_then(|n| inner.iter().find(|(d, _)| *d == n))
                    .map(|(_, g)| format!("the volume group {g} lies on it, with no LV of it active here (a guest's, as like as not)")),
            }
        };
        let Some(why) = why else { continue };
        let image = image_path(&vg, &lv);
        let skip = l
            .get("flags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .chain(
                l.get("status")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            )
            .any(|x| x.as_str() == Some("ACTIVATION_SKIP"));
        let mut r = Obj::new()
            .set("image", image.as_str())
            .set("why", why.as_str());
        if let Some(v) = q {
            r.put("qube", s(v, "qube"));
            r.put("volume", s(v, "volume"));
        }
        r.put_some("activated", here.then_some(true));
        // dm_json has no raw_volume, so it goes at the end.
        d.put("raw_volume", r.build());
        let source = format!("/dev/{vg}/{lv}");
        let note = format!(
            "a raw volume ({why}): the LV's bytes as a sparse image file at this path of the backup's tree, not a mount (e.g. `cp --sparse=always {source} TREE{image}`){}; load writes it back to {vg}/{lv}",
            if skip {
                "; it has activation skip: `lvchange -ay -K` it first"
            } else if here {
                "; it isn't normally active (dump activated it, read-only, to read it): `lvchange -ay` it first"
            } else {
                ""
            }
        );
        sources.push(
            Obj::new()
                .set("path", image.as_str())
                .set("from", Value::Null)
                .set("device", s(d, "name"))
                .set("fstype", "raw")
                .set("source", source.as_str())
                .set("subvol", Value::Null)
                .set("note", note)
                .build(),
        );
    }
    sources
}

/// Whether device D of `dm_devices` is LV L of volume group VG itself (not a
/// layer of it), by its UUID where the dump has both.
fn is_lv(d: &Value, vg: &str, l: &Value) -> bool {
    let dm = |k: &str| d.at(&["dm", k]).and_then(Value::as_str);
    d.at(&["dm", "lv_layer"]).is_none_or(Value::is_null)
        && match (l.get("id").and_then(Value::as_str), dm("lv_uuid")) {
            (Some(id), Some(u)) => id == u,
            _ => dm("vg") == Some(vg) && dm("lv") == l.get("name").and_then(Value::as_str),
        }
}

/// The LVs (as device names of DM) that are physical volumes of a volume
/// group among VGS lying on LVs alone, nothing of which is in use here: each
/// of its PVs is an LV, mounted nowhere and with nothing stacked on it, and
/// none of its own LVs is active.  Such a group is a guest's, whose disk the
/// LV is: its bytes are all the dump has of it.  With the group's name.
fn inner_vgs(dm: &[Value], vgs: &[Value]) -> Vec<(String, String)> {
    let list = |v: &Value, k: &str| -> Vec<Value> {
        v.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    // An LV as it is, with nothing on it.
    let idle = |n: &str| {
        dm.iter().any(|d| {
            s(d, "name").as_deref() == Some(n)
                && d.at(&["dm", "target"]).and_then(Value::as_str) == Some("lvm")
                && d.at(&["dm", "lv_layer"]).is_none_or(Value::is_null)
                && list(d, "mounted_at").is_empty()
        }) && !dm
            .iter()
            .any(|d| list(d, "slaves").iter().any(|x| x.as_str() == Some(n)))
    };
    let mut out = Vec::new();
    for g in vgs {
        let Some(name) = s(g, "name") else { continue };
        let pvs: Vec<String> = list(g, "physical_volumes")
            .iter()
            .map(|p| s(p, "device").unwrap_or_default())
            .collect();
        let active = list(g, "logical_volumes")
            .iter()
            .any(|l| dm.iter().any(|d| is_lv(d, &name, l)));
        if !active && pvs.iter().all(|p| idle(p)) {
            out.extend(pvs.into_iter().map(|p| (p, name.clone())));
        }
    }
    out
}

/// How the `why` of a raw volume begins that is one only because the dump
/// activated it.
pub(crate) const WAS_INACTIVE: &str = "it wasn't active";

/// Why the dump leaves an LV alone (`Activated::left`) that is active when
/// its turn comes.
const TAKEN: &str = "something else had activated them when the dump came to them (a guest's start, as like as not)";

/// Takes the raw mark off the devices NAMES, where only the dump's
/// activation gave it, and their entries off SOURCES: ABRoot's own (its
/// `init` and other root), which are backed up as files whether mounted or
/// not (`crate::abroot`).
pub(crate) fn unmark(dm: &mut [Value], sources: &mut Vec<Value>, names: &[String]) {
    for d in dm {
        let ours = s(d, "name").is_some_and(|n| names.contains(&n))
            && d.at(&["raw_volume", "why"])
                .and_then(Value::as_str)
                .is_some_and(|w| w.starts_with(WAS_INACTIVE));
        if !ours {
            continue;
        }
        let image = d
            .at(&["raw_volume", "image"])
            .and_then(Value::as_str)
            .map(str::to_string);
        sources.retain(|x| s(x, "path") != image);
        if let Value::Obj(o) = d {
            o.retain(|(k, _)| k != "raw_volume");
        }
    }
}

// ---- inactive LVs -----------------------------------------------------------

/// Whether LV `vg/lv` is a Qubes volatile volume (Qubes makes it again at
/// each start of its qube, so it is meant to be empty): one qubes.xml names
/// as that, or, on Qubes (`dom0`), one it doesn't name whose name is
/// `vm-QUBE-volatile`.
pub(crate) fn is_volatile(qubes: Option<&Value>, dom0: bool, vg: &str, lv: &str) -> bool {
    match qubes.and_then(|q| volume_of(q, vg, lv)) {
        Some(v) => s(v, "volume").as_deref() == Some("volatile"),
        None => dom0 && lv.starts_with("vm-") && lv.ends_with("-volatile"),
    }
}

/// A visible LV the dump has no device-mapper device of: it wasn't active,
/// so nothing read what it holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InactiveLv {
    pub(crate) vg: String,
    pub(crate) lv: String,
    pub(crate) bytes: u64,
    /// The first segment's type ("thin", "striped" for a linear one too, ...).
    pub(crate) kind: String,
    pub(crate) skip: bool,
    pub(crate) origin: Option<String>,
    /// A thin LV with an external origin, which load refuses to make.
    pub(crate) external: bool,
}

/// The visible LVs of storage.lvm without a device among `dm` (the dump's
/// `dm_devices`), but for those that hold nothing of their own (pools, and
/// the LV of a classic snapshot's link), those meant to be empty
/// (`is_volatile`), those the dump shows to be empty (no mapped bytes, or in
/// a pool with no data in use; LVM's metadata says neither, only `dmsetup
/// status` of active devices does), and those of a volume group that is
/// itself inside raw volumes, which come back with it.
pub(crate) fn inactive_lvs(
    lvm: &Value,
    dm: &[Value],
    qubes: Option<&Value>,
    dom0: bool,
) -> Vec<InactiveLv> {
    let list = |v: &Value, k: &str| -> Vec<Value> {
        v.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let has = |v: &Value, k: &str, w: &str| list(v, k).iter().any(|x| x.as_str() == Some(w));
    let mut out = Vec::new();
    for g in list(lvm, "volume_groups") {
        let Some(vg) = s(&g, "name") else { continue };
        let pvs = list(&g, "physical_volumes");
        if !pvs.is_empty()
            && pvs.iter().all(|p| {
                s(p, "device").is_some_and(|n| {
                    dm.iter().any(|d| {
                        s(d, "name").as_ref() == Some(&n)
                            && d.get("raw_volume").is_some_and(|r| !r.is_null())
                    })
                })
            })
        {
            continue;
        }
        let ext = g
            .get("extent_size_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let lvs = list(&g, "logical_volumes");
        for l in &lvs {
            let Some(lv) = s(l, "name") else { continue };
            let segs = list(l, "segments");
            let seg = segs.first().cloned().unwrap_or(Value::Null);
            let kind = s(&seg, "type").unwrap_or_default();
            if !has(l, "status", "VISIBLE")
                || matches!(
                    kind.as_str(),
                    "thin-pool" | "cache-pool" | "vdo-pool" | "snapshot"
                )
            {
                continue;
            }
            let found = dm.iter().any(|d| is_lv(d, &vg, l));
            if found || is_volatile(qubes, dom0, &vg, &lv) {
                continue;
            }
            let zero = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64) == Some(0);
            if kind == "thin"
                && (zero(l, "mapped_bytes")
                    || s(&seg, "thin_pool").is_some_and(|p| {
                        lvs.iter().any(|x| {
                            s(x, "name").as_ref() == Some(&p) && zero(x, "data_used_bytes")
                        })
                    }))
            {
                continue;
            }
            out.push(InactiveLv {
                bytes: segs
                    .iter()
                    .filter_map(|x| x.get("extent_count").and_then(Value::as_u64))
                    .sum::<u64>()
                    .saturating_mul(ext),
                skip: has(l, "flags", "ACTIVATION_SKIP") || has(l, "status", "ACTIVATION_SKIP"),
                origin: s(&seg, "origin"),
                external: s(&seg, "external_origin").is_some(),
                vg: vg.clone(),
                lv,
                kind,
            });
        }
    }
    out
}

/// `NAME (SIZE, thin)`, for a warning.
fn named(full: &str, bytes: u64, kind: &str, skip: bool) -> String {
    format!(
        "{full} ({}{}{})",
        crate::report::human(bytes),
        if kind == "thin" { ", thin" } else { "" },
        if skip { ", activation skip" } else { "" }
    )
}

/// The raw volumes the dump activated itself, said once: the backup must
/// hold their images, and they must be active when it is made too; and so
/// those another dump activated (`Activated::others`).  Not
/// those with activation skip that would be raw volumes anyway (a snapshot
/// of another LV, a qube's revision): their `backup_sources` notes say it.
pub(crate) fn warn_activated(sys: &Sys, dm: &[Value], activated: &Activated<'_>) {
    let (others, own): (Vec<_>, Vec<_>) = dm
        .iter()
        .filter(|d| d.at(&["raw_volume", "activated"]).is_some())
        .filter_map(|d| {
            let dm = |k: &str| d.at(&["dm", k]).and_then(Value::as_str);
            let full = format!("{}/{}", dm("vg")?, dm("lv")?);
            let why = d.at(&["raw_volume", "why"]).and_then(Value::as_str)?;
            let flagged = activated.skips.contains(&full)
                && (why.starts_with("qube ") || why.starts_with("a thin snapshot of "));
            (!flagged).then(|| {
                let bytes = d.get("size_bytes").and_then(Value::as_u64).unwrap_or(0);
                let other = activated.others.contains(&full);
                (other, named(&full, bytes, "", false))
            })
        })
        .partition(|(other, _)| *other);
    for (l, what) in [
        (
            own,
            "not active, so activated read-only for the dump and let go after it",
        ),
        (
            others,
            "activated by another dump, which still runs or didn't let them go",
        ),
    ] {
        if !l.is_empty() {
            let names: Vec<String> = l.into_iter().map(|(_, n)| n).collect();
            sys.warn(format!("LVM: {what}: {}: each is a raw volume, whose image the backup must hold at its path in storage.backup_sources, so it must be active when the backup is made too (lvchange -ay); a restore from a backup without it fails", names.join(", ")));
        }
    }
}

/// A warning per volume group (and per reason) naming its LVs whose content
/// the dump couldn't read because they aren't active (`inactive_lvs`), but
/// for those `activate_inactive` already warned of, and why it didn't
/// activate them.  REFUSED: the groups that load refuses the layout for
/// whatever it is given for their LVs (`load::unseen`), of which the dump warns
/// apart.
pub(crate) fn warn_inactive(
    sys: &Sys,
    inactive: &[InactiveLv],
    activated: &Activated<'_>,
    refused: &std::collections::BTreeSet<String>,
) {
    let mut by: std::collections::BTreeMap<(&str, Option<String>), Vec<&InactiveLv>> =
        std::collections::BTreeMap::new();
    for l in inactive {
        let full = format!("{}/{}", l.vg, l.lv);
        if activated.failed.contains(&full) {
            continue;
        }
        let why = activated.left.get(&full).cloned().or_else(|| {
            activated
                .listed
                .as_ref()
                .filter(|v| !v.contains(&l.vg))
                .map(|_| {
                    format!(
                        "lvs doesn't list volume group {} (another system's ID, a lock type, or LVM's devices file or filter)",
                        l.vg
                    )
                })
        });
        by.entry((&l.vg, why)).or_default().push(l);
    }
    for ((vg, why), ls) in by {
        let names: Vec<String> = ls
            .iter()
            .map(|l| named(&format!("{vg}/{}", l.lv), l.bytes, &l.kind, l.skip))
            .collect();
        let why = why
            .map(|w| format!("the dump left them alone, as {w}; "))
            .unwrap_or_default();
        if refused.contains(vg) {
            sys.warn(format!(
                "LVM: not active, so their content wasn't read and isn't in the backup: {}; {why}bko-holt load refuses this layout for volume group {vg} itself, whatever --accept-empty gives: another warning says why, and what to do",
                names.join(", ")
            ));
            continue;
        }
        let text = format!(
            "LVM: not active, so their content wasn't read and bko-holt load refuses this layout: {}; {why}activate them (lvchange -ay, with -K for activation skip) and dump again, remove what isn't needed, or give load --accept-empty VG/LV for what may come back empty",
            names.join(", ")
        );
        // (load's `unread`: another type is refused whatever it is given,
        // and so is one with an external origin.)
        let accept = ls
            .iter()
            .all(|l| matches!(l.kind.as_str(), "thin" | "striped") && !l.external)
            .then_some("--accept-empty");
        sys.warn_refused(text, accept);
    }
}

/// The devices of DM with what the dump couldn't look into, as nothing here
/// has it open: a closed LUKS container, a member of no md array of MD (one
/// that can't start has no size, so the dump doesn't have it), a PV of no
/// volume group of LVM, or a device of a ZFS pool that isn't imported (ZFS:
/// `zfs_section`'s).  Not a pool's with the name of an imported one, nor a
/// hot spare or cache device, whose label has no pool's GUID.  For `warn_unmounted_lvs`: load makes nothing
/// on such an LV (`closed_lv_note`) and refuses the dump for such a pool.
/// And of the LVs in TAKEN (`Activated::taken`: a guest activated them
/// while the dump ran, so it never read them), whatever they hold that is
/// no raw volume, nothing here has open, and isn't swap or a filesystem
/// (`warn_unmounted`'s): a container held by nothing here, a PV, an md
/// member, an XFS's external log; a device of a pool that isn't imported
/// (or a cache device's, which has no pool's GUID), not of one that is.
pub(crate) fn unopened<'a>(
    dm: &'a [Value],
    md: &[Value],
    lvm: &Value,
    zfs: &Value,
    taken: &[String],
) -> Vec<&'a Value> {
    let holds = |h: &Value| {
        let h = h.as_str().unwrap_or_default();
        !h.starts_with("md") || md.iter().any(|m| m.get_str("name") == Some(h))
    };
    let in_group = |d: &Value| {
        let groups = lvm.arr_at(&["volume_groups"]).iter();
        groups
            .flat_map(|g| g.arr_at(&["physical_volumes"]))
            .any(|p| p.get_str("device") == d.get_str("name"))
    };
    let pools = zfs.arr_at(&["tools", "imported_pools"]);
    let imported = |guid: &str, name: Option<&str>| {
        // (Where zpool or zfs fails, that is said, and load refuses the dump.)
        zfs.at(&["tools", "error"]).is_some()
            || pools.iter().any(|p| {
                let g = p.at(&["properties", "guid"]);
                let g = g.and_then(|g| {
                    g.as_str()
                        .map(str::to_string)
                        .or_else(|| g.as_u64().map(|n| n.to_string()))
                });
                g.as_deref() == Some(guid) || p.get_str("name") == name
            })
    };
    let took = |d: &Value| {
        let lv = || {
            Some(format!(
                "{}/{}",
                d.str_at(&["dm", "vg"])?,
                d.str_at(&["dm", "lv"])?
            ))
        };
        let of = |k: &str| d.str_at(&["content", k]);
        lv().is_some_and(|n| taken.contains(&n))
            && d.arr_at(&["holders"]).is_empty()
            && d.get("raw_volume").is_none_or(Value::is_null)
            && of("type").is_some_and(|t| {
                t != "swap"
                    && !crate::load::unbacked::FILLED.contains(&t)
                    && (t != "zfs_member" || of("uuid").is_none_or(|g| !imported(g, of("label"))))
            })
    };
    dm.iter()
        .filter(|d| {
            let of = |k: &str| d.str_at(&["content", k]);
            d.arr_at(&["mounted_at"]).is_empty()
                && (took(d)
                    || !d.arr_at(&["holders"]).iter().any(holds)
                        && match of("type") {
                            Some("crypto_LUKS" | "linux_raid_member") => true,
                            Some("LVM2_member") => !in_group(d),
                            Some("zfs_member") => {
                                of("uuid").is_some_and(|g| !imported(g, of("label")))
                            }
                            _ => false,
                        })
        })
        .collect()
}

/// One warning naming the LVs among UNMOUNTED, devices with a filesystem
/// that nothing had mounted and no backup source has (`crate::report`'s
/// `warn_unmounted`) or with what nothing had open (`unopened`), that were
/// active before the dump: a running container's or virtual machine's, or
/// one that was activated and not let go again.  Not a raw
/// volume, whose image the backup has; a layer of an LV (a pool's device
/// shows a thin LV's superblock); a classic snapshot, which sits on its
/// -cow, as it is its origin at another time; a Qubes volatile volume; one of
/// a volume group inside raw volumes, which comes back with them; or, with
/// --only-disk (ONLY), one of a volume group on none of those disks.  Nor one
/// with a device of a ZFS pool that isn't imported, for which load refuses the
/// dump: `crate::report::idle_pool_warnings` says that of the pool, and what to
/// do about it, also where --only-disk left its volume group out (the dump
/// still has its LVs, and so the pool's labels).  Where the backup is the
/// system's own partitions, mounting one gets it into none.
pub(crate) fn warn_unmounted_lvs(
    sys: &Sys,
    lvm: &Value,
    dm: &[Value],
    unmounted: &[&Value],
    only: &[String],
    qubes: Option<&Value>,
    dom0: bool,
) {
    let cow = |n: &Value| {
        dm.iter().any(|x| {
            x.get_str("name") == n.as_str() && x.str_at(&["dm", "lv_layer"]) == Some("cow")
        })
    };
    let raw = |pv: &Value| {
        dm.iter().any(|x| {
            x.get_str("name") == pv.get_str("device")
                && x.get("raw_volume").is_some_and(|r| !r.is_null())
        })
    };
    let names: Vec<String> = unmounted
        .iter()
        .filter_map(|d| {
            let of = |k: &str| d.str_at(&["dm", k]);
            let (vg, lv) = (of("vg")?, of("lv")?);
            let mut groups = lvm.arr_at(&["volume_groups"]).iter();
            // (A guest's group may have the same name.)
            let group = groups.find(|g| g.get_str("id") == of("vg_uuid"));
            let pvs = group.map_or(&[][..], |g| g.arr_at(&["physical_volumes"]));
            let kept = (pvs.is_empty() || !pvs.iter().all(raw))
                && of("lv_layer").is_none()
                && d.get("raw_volume").is_none_or(Value::is_null)
                && !d.arr_at(&["slaves"]).iter().any(cow)
                && !is_volatile(qubes, dom0, vg, lv);
            let ty = d.str_at(&["content", "type"]).unwrap_or_default();
            // (A cache device's label has no pool's GUID: load notes it.)
            let pool = ty == "zfs_member" && d.str_at(&["content", "uuid"]).is_some();
            (kept && !pool && (only.is_empty() || group.is_some())).then(|| {
                format!(
                    "{vg}/{lv} ({}, {ty})",
                    crate::report::human(d.get_u64("size_bytes").unwrap_or(0))
                )
            })
        })
        .collect();
    if !names.is_empty() {
        let todo = if crate::report::has_own_tree(sys) {
            format!("if one holds data, {}", crate::load::unbacked::ANOTHER_WAY)
        } else {
            "mount what is this system's own, then dump and back up again".into()
        };
        sys.warn(format!("LVM: active, but mounted nowhere here: {}: no backup of files has what is on them, and a restore makes them anew without it; {todo}; a guest's is backed up as an image if the guest is stopped and the volume isn't active (lvchange -an) when the dump is made, unless that dump says it left the volume alone (RAID, shared storage and others): back up such a one another way", names.join(", ")));
    }
}

// ---- thin usage -----------------------------------------------------------

/// `dmsetup status` of a thin-pool target: (metadata used, metadata total)
/// in 4 KiB blocks and (data used, data total) in the pool's chunks.
pub(crate) fn parse_pool_status(line: &str) -> Option<((u64, u64), (u64, u64))> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let at = f.iter().position(|w| *w == "thin-pool")?;
    let frac = |w: &str| -> Option<(u64, u64)> {
        let (a, b) = w.split_once('/')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    };
    Some((frac(f.get(at + 2)?)?, frac(f.get(at + 3)?)?))
}

/// `dmsetup status` of a thin target: its mapped sectors.
pub(crate) fn parse_thin_status(line: &str) -> Option<u64> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let at = f.iter().position(|w| *w == "thin")?;
    f.get(at + 1)?.parse().ok()
}

/// Bare `dmsetup status`, every device's line `NAME: STATUS`, as NAME to
/// STATUS.  Split at the first `": "`: a device-mapper name may hold a `:`
/// (an LVM one can't).  A name's first line is kept: a thin or thin-pool
/// target has one segment.
fn parse_all_status(out: &str) -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    for (name, status) in out.lines().filter_map(|l| l.split_once(": ")) {
        m.entry(name.to_string())
            .or_insert_with(|| status.to_string());
    }
    m
}

/// Adds `data_used_bytes` and `metadata_used_bytes` to each thin pool LV of
/// storage.lvm and `mapped_bytes` to each thin LV, from `dmsetup status` of
/// their device-mapper devices (the pool's -tpool layer).  One bare
/// `dmsetup status` for them all (a Qubes dom0 has a hundred thin LVs),
/// run at the first one, so a system without thin LVs runs none; when it
/// fails, `dmsetup status NAME` for each, as before (ext-audit 014).
pub(crate) fn thin_usage(sys: &Sys, lvm: &mut Value, dm: &[Value]) {
    let all = std::cell::OnceCell::new();
    let status = |name: &str| -> Option<String> {
        match all.get_or_init(|| {
            sys.run("dmsetup", &["status"])
                .map(|o| parse_all_status(&o))
        }) {
            Some(m) => m.get(name).cloned(),
            None => sys.run("dmsetup", &["status", name]),
        }
    };
    // By the LV's UUID (a pool's -tpool layer is named VG-POOL-tpool).
    let dm_name = |id: &str, layer: Option<&str>| -> Option<String> {
        dm.iter()
            .find(|d| {
                d.at(&["dm", "lv_uuid"]).and_then(Value::as_str) == Some(id)
                    && d.at(&["dm", "lv_layer"]).and_then(Value::as_str) == layer
            })
            .and_then(|d| {
                d.at(&["dm", "dm_name"])
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
    };
    // lvm_json's LVs have none of these keys, so each goes at the end.
    for g in lvm
        .get_mut("volume_groups")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        for l in g
            .get_mut("logical_volumes")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let id = s(l, "id").unwrap_or_default();
            let ty = l
                .at(&["segments", "0", "type"])
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let chunk = l
                .at(&["segments", "0", "chunk_size"])
                .and_then(Value::as_u64)
                .unwrap_or(0)
                * 512;
            if ty == "thin-pool" {
                let Some(n) = dm_name(&id, Some("tpool")) else {
                    continue;
                };
                if let Some(((mu, _), (du, _))) = status(&n).as_deref().and_then(parse_pool_status)
                {
                    l.put("data_used_bytes", Value::UInt(du * chunk));
                    l.put("metadata_used_bytes", Value::UInt(mu * 4096));
                }
            } else if ty == "thin" {
                let Some(n) = dm_name(&id, None) else {
                    continue;
                };
                if let Some(m) = status(&n).as_deref().and_then(parse_thin_status) {
                    l.put("mapped_bytes", Value::UInt(m * 512));
                }
            }
        }
    }
}

// ---- activating inactive LVs ------------------------------------------------

/// What `activate_inactive` asks lvs for, in `LvRow`'s order.
const LVS_FIELDS: &str =
    "vg_name,lv_name,lv_attr,lv_layout,pool_lv,origin,vg_attr,vg_lock_type,vg_systemid";

/// A visible LV, as lvs lists it.
#[derive(Debug, Clone)]
struct LvRow {
    vg: String,
    lv: String,
    attr: Vec<char>,
    layout: String,
    pool: String,
    origin: String,
    vg_attr: Vec<char>,
    lock: String,
    system_id: String,
}

impl LvRow {
    fn full(&self) -> String {
        format!("{}/{}", self.vg, self.lv)
    }
    /// No device-mapper device at all (`lv_attr`'s state): not one that is
    /// suspended, or that lvs can't tell.
    fn inactive(&self) -> bool {
        self.attr.get(4) == Some(&'-')
    }
    fn active(&self) -> bool {
        self.attr.get(4) == Some(&'a')
    }
    /// Something has its device open, or lvs can't tell.
    fn open(&self) -> bool {
        self.attr.get(5) != Some(&'-')
    }
    fn skip(&self) -> bool {
        self.attr.get(9) == Some(&'k')
    }
    fn is(&self, what: &str) -> bool {
        self.layout.split(',').any(|w| w == what)
    }
    fn thin(&self) -> bool {
        self.is("thin") && !self.is("pool") && self.attr.first() == Some(&'V')
    }
    /// Linear or striped, and nothing more (an origin of classic snapshots
    /// or an external one, and an LV under pvmove, have other letters).
    fn flat(&self) -> bool {
        matches!(self.layout.as_str(), "linear" | "striped") && self.attr.first() == Some(&'-')
    }
}

/// Every volume group's visible LVs; None where lvs doesn't run.
fn lvs_rows(sys: &Sys) -> Option<Vec<LvRow>> {
    let out = sys.run(
        "lvs",
        &["--noheadings", "--separator", "|", "-o", LVS_FIELDS],
    )?;
    Some(
        out.lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('|').map(str::trim).collect();
                let [vg, lv, attr, layout, pool, origin, vg_attr, lock, system_id] = f.as_slice()
                else {
                    return None;
                };
                Some(LvRow {
                    vg: (*vg).into(),
                    lv: (*lv).into(),
                    attr: attr.chars().collect(),
                    layout: (*layout).into(),
                    pool: (*pool).into(),
                    origin: (*origin).into(),
                    vg_attr: vg_attr.chars().collect(),
                    lock: (*lock).into(),
                    system_id: (*system_id).into(),
                })
            })
            .collect(),
    )
}

/// The volume groups Proxmox VE's storage.cfg gives as shared `lvm` storage
/// (VG, storage ID): LVs on a SAN that another node of the cluster may be
/// using, with no lock type of LVM's to say so.
fn pve_shared(cfg: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    // The section being read: its ID, its vgname, whether it's shared.
    let mut cur: Option<(String, Option<String>, bool)> = None;
    let mut end = |c: Option<(String, Option<String>, bool)>| {
        if let Some((id, Some(vg), true)) = c {
            out.push((vg, id));
        }
    };
    for l in cfg.lines() {
        if l.trim().is_empty() || l.trim_start().starts_with('#') {
            continue;
        }
        if !l.starts_with(char::is_whitespace) {
            end(cur.take());
            cur = l
                .split_once(':')
                .filter(|(ty, _)| ty.trim() == "lvm")
                .map(|(_, id)| (id.trim().to_string(), None, false));
            continue;
        }
        let Some(c) = cur.as_mut() else { continue };
        let mut w = l.split_whitespace();
        match (w.next(), w.next()) {
            (Some("vgname"), Some(v)) => c.1 = Some(v.to_string()),
            (Some("shared"), v) => c.2 = matches!(v, None | Some("1" | "yes" | "on" | "true")),
            _ => {}
        }
    }
    end(cur);
    out
}

/// Proxmox VE's word on shared volume groups: those its storage.cfg gives,
/// or None on a Proxmox whose /etc/pve isn't mounted (pve-cluster isn't
/// running), where nothing says.  Elsewhere, none.
fn pve_shared_vgs(sys: &Sys) -> Option<Vec<(String, String)>> {
    match sys.read("/etc/pve/storage.cfg") {
        Some(t) => Some(pve_shared(&t)),
        None if sys.exists("/var/lib/pve-cluster/config.db")
            && !sys.exists("/etc/pve/.version") =>
        {
            None
        }
        None => Some(Vec::new()),
    }
}

/// Why the LVs of a volume group with physical volumes PVS (paths) stay as
/// they are, by the devices those are on: one it can't find, one that lies
/// on a logical volume or a ZFS volume (a virtual machine's own volume
/// group, as like as not), or, with --only-disk (ONLY), none on a disk of
/// those.
fn pvs_why(
    devs: &[crate::blockdev::BlockDev],
    vg: &str,
    pvs: &[String],
    only: &[String],
) -> Option<String> {
    let find = |p: &str| {
        let node = p.strip_prefix("/dev/").unwrap_or(p);
        let mapped = node.strip_prefix("mapper/");
        devs.iter().find(|d| {
            d.name == node
                || (mapped.is_some() && d.dm_name.as_deref() == mapped)
                || d.udev.links.iter().any(|l| l == p)
        })
    };
    if pvs.is_empty() {
        return Some(format!(
            "what volume group {vg} is on couldn't be listed (pvs)"
        ));
    }
    let mut chosen = only.is_empty();
    for pv in pvs {
        let Some(d) = find(pv) else {
            return Some(format!(
                "volume group {vg}'s physical volume {pv} isn't a device here"
            ));
        };
        // Down its stack: slaves, and a partition's whole device.
        let mut todo = vec![d.name.clone()];
        let mut seen: Vec<String> = Vec::new();
        while let Some(n) = todo.pop() {
            if seen.contains(&n) {
                continue;
            }
            chosen |= only.contains(&n);
            let Some(d) = devs.iter().find(|d| d.name == n) else {
                seen.push(n);
                continue;
            };
            if d.dm_uuid.as_deref().is_some_and(|u| u.starts_with("LVM-")) {
                return Some(format!(
                    "volume group {vg} lies on the logical volume {}",
                    d.dm_name.as_deref().unwrap_or(&d.name)
                ));
            }
            if let Some(z) = d.udev.links.iter().find(|l| l.starts_with("/dev/zvol/")) {
                return Some(format!("volume group {vg} lies on the ZFS volume {z}"));
            }
            todo.extend(d.parent.iter().cloned());
            todo.extend(d.slaves.iter().cloned());
            seen.push(n);
        }
    }
    (!chosen).then(|| format!("no disk of volume group {vg} is one --only-disk names"))
}

/// Why the dump leaves the inactive LVs of ROW's volume group alone, if it
/// must, by what LVM says of the group.
fn vg_why(sys: &Sys, row: &LvRow) -> Option<String> {
    let vg = &row.vg;
    let at = |i: usize| row.vg_attr.get(i).copied().unwrap_or('-');
    let shared = "so they may be in use on another machine";
    if !row.lock.is_empty() && row.lock != "none" {
        return Some(format!(
            "volume group {vg} has the lock type {}, {shared}",
            row.lock
        ));
    }
    if matches!(at(5), 'c' | 's') {
        return Some(format!("volume group {vg} is a cluster's, {shared}"));
    }
    if at(2) == 'x' {
        return Some(format!("volume group {vg} is exported"));
    }
    if at(3) == 'p' {
        return Some(format!("volume group {vg} has a physical volume missing"));
    }
    if !row.system_id.is_empty() {
        let mine = sys
            .run("lvm", &["systemid"])
            .and_then(|o| o.split_once(':').map(|(_, v)| v.trim().to_string()));
        if mine.as_deref() != Some(row.system_id.as_str()) {
            return Some(format!(
                "volume group {vg} has the system ID {}, which isn't this system's",
                row.system_id
            ));
        }
    }
    None
}

/// Whether a dump would have an image of LV VG/LV, active now, were it
/// inactive: `activate_inactive` takes it then, and `raw_volumes` makes an
/// image of what that took.  PVS are its volume group's (paths).
pub(crate) fn imaged_once_inactive(sys: &Sys, vg: &str, lv: &str, pvs: &[String]) -> bool {
    let rows = lvs_rows(sys).unwrap_or_default();
    let Some(r) = rows.iter().find(|r| r.vg == vg && r.lv == lv) else {
        return false;
    };
    let plain = |o: &LvRow| o.vg == r.vg && o.lv == r.origin && o.is("thin");
    let takes = if r.thin() {
        r.origin.is_empty() || rows.iter().any(plain)
    } else {
        r.flat()
    };
    // (On a Proxmox whose /etc/pve isn't mounted only a thin one is surely
    // this machine's.)
    let own = pve_shared_vgs(sys).map_or(r.thin(), |s| !s.iter().any(|(v, _)| v == vg));
    takes
        && own
        && vg_why(sys, r).is_none()
        && pvs_why(&crate::blockdev::scan(sys), vg, pvs, &[]).is_none()
}

/// What failed in `activate_one`.
enum NotActivated {
    Lvchange,
    SetRo,
}

/// The device node of LV `VG/LV`.
fn node(full: &str) -> String {
    let (vg, lv) = full.split_once('/').unwrap_or((full, ""));
    format!("/dev/mapper/{}", crate::load::rawvol::mapper_name(vg, lv))
}

/// How many have the device of LV `VG/LV` open.  None where there is none,
/// as the LV isn't active, or where dmsetup can't say.
fn opens(sys: &Sys, full: &str) -> Option<u32> {
    let node = node(full);
    crate::load::release::dm_open_counts(sys)?
        .into_iter()
        .find(|(n, _)| format!("/dev/mapper/{n}") == node)
        .map(|(_, c)| c)
}

/// Whether something keeps LV `VG/LV`'s device open, as a guest does: udev
/// and its like look into a new one, and close it at once.
fn stays_open(sys: &Sys, full: &str) -> bool {
    (0..10).all(|_| {
        let open = opens(sys, full).is_some_and(|n| n > 0);
        if open {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        open
    })
}

/// Activates R read-only.  A linear or striped LV with a table that is
/// (`activation/read_only_volume_list`).  Not a thin one: LVM then loads
/// its pool's table read-only as well, which the kernel refuses ("thin-pool:
/// target type may not be included in a read-only table"; LVM 2.03.31,
/// Linux 7.2), so it is activated plainly and its device set read-only at
/// once, and let go again where that fails.  But not under a guest that has
/// opened it by then: it stays read-write, and LVM doesn't let it go while
/// it is open.
fn activate_one(sys: &Sys, r: &LvRow) -> Result<(), NotActivated> {
    let full = r.full();
    let cfg = format!("activation {{ read_only_volume_list = [ \"{full}\" ] }}");
    let mut a = vec!["--activate", "y"];
    if r.skip() {
        a.push("--ignoreactivationskip");
    }
    if !r.thin() {
        a.extend(["--config", &cfg]);
    }
    a.push(&full);
    let (failed, up) = if sys.run("lvchange", &a).is_none() {
        // One ended halfway (a Ctrl-C, the time limit) may have done it.
        let up = |l: Vec<LvRow>| l.iter().any(|x| x.active() && x.full() == full);
        (NotActivated::Lvchange, lvs_rows(sys).is_none_or(up))
    } else if r.thin()
        && !stays_open(sys, &full)
        // (A Ctrl-C ends that look too.  And it only has to be let go then.)
        && sys.stopped().is_none()
        && sys.run("blockdev", &["--setro", &node(&full)]).is_none()
    {
        (NotActivated::SetRo, true)
    } else {
        return Ok(());
    };
    // Where it can't be let go at once, it is active for the dump alone like
    // the others, and is let go with them.
    if up && sys.run("lvchange", &["--activate", "n", &full]).is_none() {
        return Ok(());
    }
    Err(failed)
}

/// The kernel's ID of this boot.
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";

/// The start of the name, in `RUN_DIR`, of a dump's record of the LVs it
/// activates; its pid and when it started follow.  It is there from before
/// the first of them is activated until they are let go, so one that a
/// killed dump left (SIGKILL, a second Ctrl-C) tells the next what to let go
/// (`leftovers`).
const RECORD: &str = "dump-lvs.";

/// Where this dump's record is.  Not by its pid alone: that may have been a
/// killed dump's, whose record is still there for an LV that stays.
fn record_path() -> String {
    let me = std::process::id();
    let start = crate::sys::process_start(me).unwrap_or_default();
    format!("{RUN_DIR}/{RECORD}{me}.{start}")
}

/// Writes this dump's record: LVS (`VG/LV`), the thin pools (VG, LV) they
/// bring up, and which process of which boot it is.
fn write_record(sys: &Sys, lvs: &[String], pools: &[(String, String)]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let me = std::process::id();
    let pools: Vec<String> = pools.iter().map(|(vg, p)| format!("{vg}/{p}")).collect();
    let v = Obj::new()
        .set("boot", sys.read_trim(BOOT_ID))
        .set("pid", me)
        .set("start", crate::sys::process_start(me))
        .set("lvs", lvs.to_vec())
        .set("pools", pools)
        .build();
    crate::load::exec::mkdir_private(&sys.p(RUN_DIR))?;
    // (Whole at any moment: it is written again while some are active.)
    let path = sys.p(&record_path());
    let new = path.with_extension("new");
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?
        .write_all((v.compact() + "\n").as_bytes())?;
    std::fs::rename(new, path)
}

/// Each record (`RECORD`) of this boot (another's says nothing), and whether
/// its dump still runs.  (Not where its pid is this process's own: that has
/// come round again.)
fn dump_records(sys: &Sys) -> Vec<(String, Value, bool)> {
    let boot = sys.read_trim(BOOT_ID);
    let mut records = Vec::new();
    for name in sys.list(RUN_DIR) {
        let path = format!("{RUN_DIR}/{name}");
        let Some(v) = name
            .strip_prefix(RECORD)
            .and_then(|_| sys.read(&path))
            .and_then(|t| crate::json::parse(&t).ok())
            .filter(|v| v.get_str("boot") == boot.as_deref())
        else {
            continue;
        };
        let live = v
            .get_u64("pid")
            .and_then(|p| u32::try_from(p).ok())
            .filter(|&p| p != std::process::id())
            .and_then(crate::sys::process_start)
            .is_some_and(|s| v.get_str("start") == Some(s.as_str()));
        records.push((path, v, live));
    }
    records
}

/// Lets go what a dump that was killed left active (`RECORD`), before this
/// one looks which LVs aren't: so it finds them as that dump did.  Only
/// those of ROWS that are as a dump holds them, read-only, and that nothing
/// has open.  ROWS are listed again after each record.
///
/// Gives those that stay though a dump activated them, raw volumes here
/// too: open ones; read-write ones (that dump was killed before it had set a
/// thin one read-only, or somebody activated it since); those of a dump
/// that still runs, which lets them go itself.  Not one that something has
/// open read-write: that is a guest's by now.  (Its record stays: it may
/// also be what `deactivate` set read-write, as something had it open.)
///
/// None on the rescue stick while a source is open: `source open` activated
/// its LVs, read-only as well, whatever a record from before says of them.
fn leftovers(sys: &Sys, rows: &mut Vec<LvRow>) -> Vec<String> {
    if sys.exists(crate::source::STATE) {
        return Vec::new();
    }
    let mut records = dump_records(sys);
    // What a running dump has activated isn't another's to let go.
    records.sort_by_key(|(_, _, live)| !live);
    let mut stay: Vec<String> = Vec::new();
    for (path, v, live) in &records {
        let list =
            |k: &str| -> Vec<&str> { v.arr_at(&[k]).iter().filter_map(Value::as_str).collect() };
        let lvs = list("lvs");
        let (mut idle, mut open, mut rw) = (Vec::new(), Vec::new(), Vec::new());
        let mut used = false;
        for r in rows.iter().filter(|r| r.active()) {
            let full = r.full();
            if !lvs.contains(&full.as_str()) || stay.contains(&full) {
                continue;
            }
            let ro = sys
                .run("blockdev", &["--getro", &node(&full)])
                .is_some_and(|o| o.trim() == "1");
            match (ro, r.open()) {
                (true, false) => idle.push(r),
                (true, true) => open.push(r),
                (false, false) => rw.push(r),
                (false, true) => used = true,
            }
        }
        let names = |l: &[&LvRow]| -> Vec<String> { l.iter().map(|r| r.full()).collect() };
        if *live {
            for l in [&idle, &open, &rw] {
                stay.extend(names(l));
            }
            continue;
        }
        let mut left: Vec<String> = Vec::new();
        for (l, why, so) in [
            (
                &open,
                "something has them open",
                "close what uses them (they are read-only, so a guest started since can't write to them)",
            ),
            (
                &rw,
                "they are read-write",
                "deactivate them (lvchange -an) if no guest needs them",
            ),
        ] {
            if !l.is_empty() {
                let l = names(l);
                sys.warn(format!("LVM: an earlier dump left these active, and this one doesn't let them go, as {why}: {}; {so}, then dump again", l.join(", ")));
                left.extend(l);
            }
        }
        let pools: Vec<(String, String)> = list("pools")
            .iter()
            .filter_map(|p| p.split_once('/'))
            .map(|(vg, p)| (vg.to_string(), p.to_string()))
            .collect();
        let off = names(&idle);
        idle.retain(|r| r.thin());
        left.extend(let_go(sys, &off, &names(&idle), &pools));
        if left.is_empty() && !used {
            let _ = std::fs::remove_file(sys.p(path));
        }
        stay.extend(left.into_iter().filter(|l| lvs.contains(&l.as_str())));
        if let Some(now) = lvs_rows(sys) {
            *rows = now;
        }
    }
    stay
}

/// The inactive LVs (stopped Proxmox guests', whose autoactivation is off;
/// those with activation skip, `k` in `lv_attr`; a qube's) activated
/// read-only (`activate_one`) so the dump can read
/// them; dropping the Activated lets them go again.  Only as root, and only
/// where lvs runs; only thin, linear and striped ones.  A list taken before
/// the first of them is activated, so a volume group that lies on one (a
/// virtual machine's) is never touched, nor is any other on an LV or a ZFS
/// volume.  Left alone too, as `Activated::left` says: what may be in use
/// on another machine (a lock type, a cluster's group, one Proxmox gives as
/// shared), an exported or partial group, another system's, with
/// --only-disk (ONLY), a group with no disk of those, and an LV that is
/// active when its turn comes: a guest's by then, or, if the record of a dump
/// that still runs names it, that dump's (`Activated::others`).  Not a Qubes
/// volatile volume, meant to be empty.
///
/// A thin LV brings its pool up with it, read-write, as any activation does
/// (`thin_check` runs), and a pool nothing else uses goes with the last LV
/// deactivated; one that doesn't is deactivated here.
///
/// While they are active, a stop signal is held back (`Sys::stopped`): the
/// dump ends by it once they are let go (`Activated::go_on`).
pub(crate) fn activate_inactive<'a>(
    sys: &'a Sys,
    only: &[String],
    qubes: Option<&Value>,
    dom0: bool,
) -> Activated<'a> {
    let mut act = Activated {
        sys,
        lvs: Vec::new(),
        skips: Vec::new(),
        thins: Vec::new(),
        failed: Vec::new(),
        left: std::collections::BTreeMap::new(),
        listed: None,
        pools: Vec::new(),
        others: Vec::new(),
        recorded: false,
        signals: None,
    };
    if !sys.privileged {
        return act;
    }
    let Some(mut rows) = lvs_rows(sys) else {
        return act;
    };
    act.others = leftovers(sys, &mut rows);
    act.listed = Some(rows.iter().map(|r| r.vg.clone()).collect());
    let mut wanted: Vec<&LvRow> = Vec::new();
    for r in rows
        .iter()
        .filter(|r| r.inactive() && !is_volatile(qubes, dom0, &r.vg, &r.lv))
    {
        let external = r.thin()
            && !r.origin.is_empty()
            && !rows
                .iter()
                .any(|o| o.vg == r.vg && o.lv == r.origin && o.is("thin"));
        if external {
            act.left.insert(
                r.full(),
                format!("{} has the external origin {}", r.full(), r.origin),
            );
        } else if r.thin() || r.flat() {
            wanted.push(r);
        } else if !r.is("pool") {
            act.left.insert(
                r.full(),
                "it activates only plain thin, linear and striped LVs".into(),
            );
        }
    }
    if wanted.is_empty() {
        return act;
    }
    let devs = crate::blockdev::scan(sys);
    let pvs: Vec<(String, String)> = sys
        .run(
            "pvs",
            &["--noheadings", "--separator", "|", "-o", "vg_name,pv_name"],
        )
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('|'))
        .map(|(v, p)| {
            let p = p.trim();
            let real = sys.readlink(p).unwrap_or_default();
            let node = real.rsplit('/').next().filter(|n| !n.is_empty());
            let dev = node.map_or_else(|| p.to_string(), |n| format!("/dev/{n}"));
            (v.trim().to_string(), dev)
        })
        .collect();
    let pve = pve_shared_vgs(sys);
    let mut whys: std::collections::BTreeMap<&str, Option<String>> =
        std::collections::BTreeMap::new();
    let mut now: Vec<&LvRow> = Vec::new();
    for r in wanted {
        let why = whys
            .entry(&r.vg)
            .or_insert_with(|| {
                let of: Vec<String> = pvs
                    .iter()
                    .filter(|(v, _)| *v == r.vg)
                    .map(|(_, p)| p.clone())
                    .collect();
                vg_why(sys, r)
                    .or_else(|| {
                        let (_, id) = pve.iter().flatten().find(|(v, _)| *v == r.vg)?;
                        Some(format!("volume group {} is Proxmox's shared storage {id} (/etc/pve/storage.cfg), so they may be in use on another machine", r.vg))
                    })
                    .or_else(|| pvs_why(&devs, &r.vg, &of, only))
            })
            .clone()
            // (A thin pool is never shared.)
            .or_else(|| {
                (pve.is_none() && !r.thin()).then(|| format!("this is Proxmox VE and /etc/pve isn't mounted, so nothing says whether volume group {} is shared with another machine", r.vg))
            });
        if let Some(w) = why {
            act.left.insert(r.full(), w);
            continue;
        }
        if r.thin()
            && rows
                .iter()
                .any(|p| p.vg == r.vg && p.lv == r.pool && p.inactive())
        {
            let pool = (r.vg.clone(), r.pool.clone());
            if !act.pools.contains(&pool) {
                act.pools.push(pool);
            }
        }
        now.push(r);
    }
    if now.is_empty() {
        return act;
    }
    act.signals = sys.hold_signals();
    let mut names: Vec<String> = now.iter().map(|r| r.full()).collect();
    act.record(&names);
    for r in now {
        let full = r.full();
        // The device of one that a guest has taken since they were listed
        // would be read-only under it.  (What is left is the moment between
        // this look and the lvchange.  A Ctrl-C ends the look too, which
        // says nothing then.)
        let active = opens(sys, &full).is_some();
        if sys.stopped().is_some() {
            break;
        }
        if active {
            names.retain(|n| *n != full);
            act.record(&names);
            let theirs = dump_records(sys).iter().any(|(_, v, live)| {
                let mut lvs = v.arr_at(&["lvs"]).iter();
                *live && lvs.any(|l| l.as_str() == Some(full.as_str()))
            });
            if theirs {
                act.others.push(full);
            } else {
                act.left.insert(full, TAKEN.into());
            }
            continue;
        }
        let opt = if r.skip() { "-ay -K" } else { "-ay" };
        let failed = match activate_one(sys, r) {
            Ok(()) => {
                if r.skip() {
                    act.skips.push(full.clone());
                }
                if r.thin() {
                    act.thins.push(full.clone());
                }
                act.lvs.push(full);
                continue;
            }
            Err(NotActivated::Lvchange) => format!("lvchange {opt} failed"),
            Err(NotActivated::SetRo) => "blockdev --setro failed".to_string(),
        };
        let what = if r.skip() {
            "has activation skip"
        } else {
            "isn't active"
        };
        sys.warn_refused(format!("{full} {what} and couldn't be activated read-only for the dump ({failed}): its content wasn't read, and bko-holt load refuses this layout without --accept-empty {full}"), Some("--accept-empty"));
        act.failed.push(full);
    }
    act
}

/// The LVs `activate_inactive` activated, deactivated by `let_go`, or when
/// dropped, by a panic's unwind too.  Let them go before taking
/// `sys.warnings()`, so the warnings of a deactivation that fails are kept.
#[must_use]
pub(crate) struct Activated<'a> {
    sys: &'a Sys,
    pub(crate) lvs: Vec<String>,
    /// Those of them with activation skip.
    skips: Vec<String>,
    /// The thin ones of them, whose devices were set read-only (but where
    /// something had them open).
    thins: Vec<String>,
    /// Those it couldn't activate (each warned of), as `VG/LV`.
    failed: Vec<String>,
    /// Those it left as they are, and why.
    left: std::collections::BTreeMap<String, String>,
    /// The volume groups lvs listed an LV of, where it ran.
    listed: Option<std::collections::BTreeSet<String>>,
    /// The thin pools (VG, LV) that weren't active, and that activating a
    /// thin LV brought up.
    pools: Vec<(String, String)>,
    /// LVs active for another dump alone, which aren't let go here
    /// (`leftovers`).
    others: Vec<String>,
    /// Whether this dump's record (`RECORD`) is written.
    recorded: bool,
    /// The stop signals, held back until the LVs are let go.
    signals: Option<Box<dyn std::any::Any>>,
}

impl Activated<'_> {
    /// Every LV that is active for a dump alone, as `VG/LV`, for
    /// `raw_volumes`.
    pub(crate) fn names(&self) -> Vec<String> {
        self.lvs.iter().chain(&self.others).cloned().collect()
    }

    /// Those it left to whatever activated them once they were listed (a
    /// guest's start: `TAKEN`), as `VG/LV`, for `unopened`.
    pub(crate) fn taken(&self) -> Vec<String> {
        let left = self.left.iter().filter(|(_, why)| *why == TAKEN);
        left.map(|(lv, _)| lv.clone()).collect()
    }

    /// Writes this dump's record (`RECORD`): LVS, active for it or about to
    /// be.
    fn record(&mut self, lvs: &[String]) {
        match write_record(self.sys, lvs, &self.pools) {
            Ok(()) => self.recorded = true,
            // (The one before is there still, whole, and names them all.)
            Err(_) if self.recorded => {}
            Err(e) => self.sys.warn(format!("{}: {e}: if this dump is killed, the LVs it activated stay active and read-only, and the next dump doesn't know them", record_path())),
        }
    }

    /// Between two steps of the dump: Err once a stop signal has come, as
    /// `let_go`'s.
    pub(crate) fn go_on(&mut self) -> Result<(), String> {
        match self.sys.stopped() {
            Some(_) => self.let_go(),
            None => Ok(()),
        }
    }

    /// Lets the LVs go (a second time does nothing) and the stop signals
    /// with them.  Err where one has come, for the dump to end by: what to
    /// say on the terminal.
    pub(crate) fn let_go(&mut self) -> Result<(), String> {
        let (lvs, pools) = (
            std::mem::take(&mut self.lvs),
            std::mem::take(&mut self.pools),
        );
        let stay = let_go(self.sys, &lvs, &self.thins, &pools);
        // (With one that stays, the record does, for the next dump.)
        if std::mem::take(&mut self.recorded) && stay.is_empty() {
            let _ = std::fs::remove_file(self.sys.p(&record_path()));
        }
        self.signals = None;
        let Some(sig) = self.sys.stopped() else {
            return Ok(());
        };
        let by = crate::sys::signal_name(sig);
        Err(if stay.is_empty() {
            format!("stopped by {by}: the logical volumes activated for the dump were let go")
        } else {
            format!(
                "stopped by {by}: these logical volumes, activated for the dump, stay active, as `lvchange -an` failed: {}",
                stay.join(", ")
            )
        })
    }
}

impl Drop for Activated<'_> {
    fn drop(&mut self) {
        let _ = self.let_go();
    }
}

/// Lets LVS go (`deactivate`), and those of POOLS (VG, LV) that stay up
/// then.  Gives those that stay.
fn let_go(sys: &Sys, lvs: &[String], thins: &[String], pools: &[(String, String)]) -> Vec<String> {
    let mut stay = deactivate(sys, lvs, thins);
    // A pool goes with its last thin LV.  One that didn't (its wrapper
    // was made), and that nothing has begun to use, is let go here.
    if pools.is_empty() {
        return stay;
    }
    // (Each, where lvs fails: LVM keeps one that is in use.)
    let rows = lvs_rows(sys);
    let left: Vec<String> = pools
        .iter()
        .filter(|(vg, p)| {
            let up = |r: &LvRow| r.vg == *vg && !r.inactive();
            rows.as_ref().is_none_or(|l| {
                l.iter().any(|r| up(r) && r.lv == *p) && !l.iter().any(|r| up(r) && r.pool == *p)
            })
        })
        .map(|(vg, p)| format!("{vg}/{p}"))
        .collect();
    stay.extend(deactivate(sys, &left, &[]));
    stay
}

/// Lets LVS go, and gives those that stay.  One of THINS that does
/// (something opened it since) is set read-write again: its device was only
/// read-only for the dump.
fn deactivate(sys: &Sys, lvs: &[String], thins: &[String]) -> Vec<String> {
    let mut stay = Vec::new();
    for full in lvs {
        let off = || sys.run("lvchange", &["--activate", "n", full]).is_some();
        // (A Ctrl-C ends the lvchange that runs too: once more, then, a
        // moment later, as a hang-up's second signal would end that as well.)
        let again = || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            off()
        };
        if off() || (sys.stopped().is_some() && again()) {
            continue;
        }
        sys.warn(format!(
            "{full}: activated for the dump, and `lvchange -an` failed after it"
        ));
        if thins.contains(full) && sys.run("blockdev", &["--setrw", &node(full)]).is_none() {
            sys.warn(format!(
                "{full}: its device stays read-only (blockdev --setrw failed)"
            ));
        }
        stay.push(full.clone());
    }
    stay
}

// ---- boot.xen ---------------------------------------------------------------

/// A shell variable's value as /etc/default/grub sets it: the last
/// assignment, quotes taken off.
pub(crate) fn default_grub_var(text: &str, var: &str) -> Option<String> {
    let mut found = None;
    for l in text.lines() {
        let l = l.trim();
        if let Some(v) = l.strip_prefix(&format!("{var}=")) {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
                .unwrap_or(v);
            found = Some(v.to_string());
        }
    }
    found
}

/// The menu entries of a grub.cfg that boot through Xen: each one's title,
/// its multiboot2 line (the hypervisor and its arguments) and its module2
/// lines (the dom0 kernel with its command line, the initramfs).
pub(crate) fn xen_entries(cfg: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut title: Option<String> = None;
    let mut mb: Option<String> = None;
    let mut mods: Vec<String> = Vec::new();
    let flush = |title: &mut Option<String>,
                 mb: &mut Option<String>,
                 mods: &mut Vec<String>,
                 out: &mut Vec<Value>| {
        if let Some(m) = mb.take() {
            out.push(
                Obj::new()
                    .set("title", title.clone())
                    .set("multiboot2", m)
                    .set("modules", std::mem::take(mods))
                    .build(),
            );
        }
        mods.clear();
        *title = None;
    };
    for l in cfg.lines() {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix("menuentry ") {
            flush(&mut title, &mut mb, &mut mods, &mut out);
            let q = rest.chars().next().filter(|c| *c == '\'' || *c == '"');
            title = Some(match q {
                Some(q) => rest[1..].split(q).next().unwrap_or("").to_string(),
                None => rest.split_whitespace().next().unwrap_or("").to_string(),
            });
        } else if let Some(rest) = t
            .strip_prefix("multiboot2")
            .filter(|r| r.starts_with(char::is_whitespace))
        {
            mb = Some(rest.trim().to_string());
        } else if let Some(rest) = t
            .strip_prefix("module2")
            .filter(|r| r.starts_with(char::is_whitespace))
        {
            mods.push(rest.trim().to_string());
        }
    }
    flush(&mut title, &mut mb, &mut mods, &mut out);
    out
}

/// boot.xen: present when /boot holds a Xen hypervisor (xen-VERSION.gz):
/// the versions there (newest last), `GRUB_CMDLINE_XEN_DEFAULT` and
/// `GRUB_CMDLINE_LINUX` from /etc/default/grub, whether GRUB's `20_linux_xen`
/// is installed, and grub.cfg's Xen entries.
pub(crate) fn xen_json(sys: &Sys) -> Option<Value> {
    let mut gz: Vec<String> = sys
        .list("/boot")
        .into_iter()
        .filter(|n| n.starts_with("xen-") && n.ends_with(".gz"))
        .collect();
    if gz.is_empty() {
        return None;
    }
    gz.sort_by(|a, b| crate::sys::natural_cmp(a, b));
    let versions: Vec<String> = gz
        .iter()
        .map(|n| {
            n.trim_start_matches("xen-")
                .trim_end_matches(".gz")
                .to_string()
        })
        .collect();
    let dg = sys.read("/etc/default/grub").unwrap_or_default();
    let cfg = [
        "/boot/grub2/grub.cfg",
        "/boot/efi/EFI/qubes/grub.cfg",
        "/boot/grub/grub.cfg",
    ]
    .iter()
    .find_map(|p| sys.read(p).map(|t| (*p, t)));
    Some(
        Obj::new()
            .set("version", versions.last().cloned())
            .set("versions", versions)
            .set(
                "hypervisors",
                gz.iter().map(|n| format!("/boot/{n}")).collect::<Vec<_>>(),
            )
            .set(
                "grub_d_20_linux_xen",
                sys.is_file("/etc/grub.d/20_linux_xen"),
            )
            .set(
                "cmdline_xen_default",
                default_grub_var(&dg, "GRUB_CMDLINE_XEN_DEFAULT"),
            )
            .set("cmdline_linux", default_grub_var(&dg, "GRUB_CMDLINE_LINUX"))
            .set("grub_cfg", cfg.as_ref().map(|(p, _)| *p))
            .set(
                "entries",
                cfg.map(|(_, t)| xen_entries(&t)).unwrap_or_default(),
            )
            .build(),
    )
}

/// boot with `xen` added, when there is one.
pub(crate) fn add_to_boot(boot: Value, xen: Option<Value>) -> Value {
    match (boot, xen) {
        (Value::Obj(mut o), Some(x)) => {
            o.retain(|(k, _)| k != "xen");
            o.push(("xen".into(), x));
            Value::Obj(o)
        }
        (b, _) => b,
    }
}

/// os.product for Qubes: "Qubes OS 4.3".
pub(crate) fn product(os_id: Option<&str>, version_id: Option<&str>) -> Option<String> {
    (os_id == Some(OS_ID)).then(|| format!("Qubes OS {}", version_id.unwrap_or("?")))
}

#[cfg(test)]
pub(crate) mod sample {
    use crate::sys::{FakeRunner, Runner};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// `activate_inactive`'s two listings.
    pub(crate) const LVS: &str = "lvs --noheadings --separator | -o vg_name,lv_name,lv_attr,lv_layout,pool_lv,origin,vg_attr,vg_lock_type,vg_systemid";
    pub(crate) const PVS: &str = "pvs --noheadings --separator | -o vg_name,pv_name";

    /// A line of `LVS`'s output, of a plain volume group.
    pub(crate) fn lvs(
        vg: &str,
        lv: &str,
        attr: &str,
        layout: &str,
        pool: &str,
        origin: &str,
    ) -> String {
        format!("  {vg}|{lv}|{attr}|{layout}|{pool}|{origin}|wz--n-||\n")
    }

    /// After which command which LV (`VG/LV`) is active, and whether its
    /// device is open and read-only.
    type Change = (String, String, bool, bool);

    /// LVM with a state: lvs lists its LVs, and lvchange and blockdev
    /// change them, across the dumps that share it.  Any other command is
    /// FAKE's, whose `calls` and `stop_at` count for all.
    #[derive(Default)]
    pub(crate) struct Lvm {
        pub(crate) fake: FakeRunner,
        /// `VG/LV`, `lv_attr`, and whether its device is read-only.
        pub(crate) lvs: Rc<RefCell<Vec<(String, String, bool)>>>,
        /// Commands that fail, once each: an activation though it was done,
        /// any other before it does anything.
        pub(crate) fails: Rc<RefCell<Vec<String>>>,
        /// The dump's record, which must name an LV before it is activated.
        pub(crate) record: Option<std::path::PathBuf>,
        /// What others do meanwhile, one after the other.
        pub(crate) meanwhile: Rc<RefCell<Vec<Change>>>,
    }

    /// The signals `Lvm` holds: given back when dropped, as `calls` says.
    struct Held(Rc<RefCell<Vec<String>>>);

    impl Drop for Held {
        fn drop(&mut self) {
            self.0.borrow_mut().push("signals back".into());
        }
    }

    impl Lvm {
        /// `meanwhile`'s next, if it comes after the last command.
        fn meantime(&self) {
            let mut next = self.meanwhile.borrow_mut();
            if next.first().map(|m| &m.0) != self.fake.calls.borrow().last() || next.is_empty() {
                return;
            }
            let (_, full, open, ro) = next.remove(0);
            let mut all = self.lvs.borrow_mut();
            let i = all.iter().position(|(n, ..)| *n == full).unwrap();
            let thin = all[i].1.starts_with('V');
            for (_, attr, _) in all.iter_mut().filter(|l| thin && l.1.starts_with('t')) {
                attr.replace_range(4..5, "a");
            }
            all[i].1.replace_range(4..6, if open { "ao" } else { "a-" });
            all[i].2 = ro;
        }

        /// The active LVs.
        pub(crate) fn active(&self) -> Vec<String> {
            self.lvs
                .borrow()
                .iter()
                .filter(|(_, attr, _)| &attr[4..5] == "a")
                .map(|(full, ..)| full.clone())
                .collect()
        }
    }

    impl Runner for Lvm {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            self.meantime();
            let canned = self.fake.run(prog, args);
            let line = format!("{prog} {}", args.join(" "));
            let mut fails = self.fails.borrow_mut();
            let at = fails.iter().position(|c| *c == line);
            let fail = at.map(|i| fails.remove(i)).is_some();
            if fail && !args.contains(&"y") {
                return None;
            }
            let mut all = self.lvs.borrow_mut();
            let pool = all.iter().position(|(_, attr, _)| attr.starts_with('t'));
            match (prog, args) {
                ("lvs", _) => Some(
                    all.iter()
                        .map(|(full, attr, _)| {
                            let (vg, lv) = full.split_once('/').unwrap();
                            let (layout, of) = match &attr[..1] {
                                "V" => (
                                    "thin,sparse",
                                    pool.and_then(|p| all[p].0.split_once('/'))
                                        .map_or("", |x| x.1),
                                ),
                                "t" => ("thin,pool", ""),
                                _ => ("linear", ""),
                            };
                            lvs(vg, lv, attr, layout, of, "")
                        })
                        .collect(),
                ),
                ("lvchange", ["--activate", to, .., full]) => {
                    let i = all.iter().position(|(n, ..)| n == full)?;
                    if *to == "n" {
                        // (Its pool stays up: that is for the dump to see.)
                        if &all[i].1[5..6] == "o" {
                            return None;
                        }
                        all[i].1.replace_range(4..5, "-");
                        return Some(String::new());
                    }
                    if let Some(p) = &self.record {
                        let text = std::fs::read_to_string(p).unwrap_or_default();
                        assert!(text.contains(&format!("\"{full}\"")), "{line}: {text:?}");
                    }
                    if let Some(p) = pool.filter(|_| all[i].1.starts_with('V')) {
                        all[p].1.replace_range(4..5, "a");
                    }
                    all[i].1.replace_range(4..5, "a");
                    all[i].2 = args.contains(&"--config");
                    (!fail).then(String::new)
                }
                ("dmsetup", ["info", ..]) => Some(
                    all.iter()
                        .filter(|(_, attr, _)| &attr[4..5] == "a")
                        .map(|(full, attr, _)| {
                            let node = super::node(full);
                            let name = node.rsplit('/').next().unwrap();
                            format!("{name}:{}\n", u8::from(&attr[5..6] == "o"))
                        })
                        .collect(),
                ),
                ("blockdev", [what, node]) => {
                    let (_, _, ro) = all
                        .iter_mut()
                        .find(|(full, attr, _)| &attr[4..5] == "a" && super::node(full) == *node)?;
                    match *what {
                        "--getro" => Some(format!("{}\n", u8::from(*ro))),
                        to => {
                            *ro = to == "--setro";
                            Some(String::new())
                        }
                    }
                }
                _ => canned,
            }
        }

        fn run_code(&self, prog: &str, args: &[&str]) -> Option<(String, i32)> {
            self.fake.run_code(prog, args)
        }

        fn installed(&self, prog: &str) -> bool {
            self.fake.installed(prog)
        }

        fn hold_signals(&self) -> Option<Box<dyn std::any::Any>> {
            self.fake.calls.borrow_mut().push("signals held".into());
            Some(Box::new(Held(self.fake.calls.clone())))
        }

        fn stopped(&self) -> Option<i32> {
            self.fake.stopped()
        }
    }

    /// qubes.xml as Qubes 4.3.2 writes it (shortened to three qubes; its
    /// layout from the Q0/Q1 guest).
    pub(crate) const XML: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<qubes version="3.0">
  <properties>
    <property name="default_template">fedora-44-xfce</property>
  </properties>
  <labels><label id="label-1" color="0xcc0000">red</label></labels>
  <pools>
    <pool dir_path="/var/lib/qubes" driver="file" name="varlibqubes" revisions_to_keep="1"/>
    <pool dir_path="/var/lib/qubes/vm-kernels" driver="linux-kernel" name="linux-kernel"/>
    <pool driver="lvm_thin" name="vm-pool" thin_pool="vm-pool" volume_group="qubes_dom0" revisions_to_keep="2"/>
  </pools>
  <domains>
    <domain id="domain-1" class="TemplateVM">
      <properties>
        <property name="label">black</property>
        <property name="name">fedora-44-xfce</property>
      </properties>
      <features><feature name="os">Linux</feature></features>
      <volume-config>
        <volume name="root" pool="vm-pool" vid="qubes_dom0/vm-fedora-44-xfce-root" revisions_to_keep="2" rw="True" save_on_stop="True" size="21474836480" snap_on_start="False"/>
        <volume name="private" pool="vm-pool" vid="qubes_dom0/vm-fedora-44-xfce-private" revisions_to_keep="2" rw="True" save_on_stop="True" size="2147483648" snap_on_start="False"/>
        <volume name="volatile" pool="vm-pool" vid="qubes_dom0/vm-fedora-44-xfce-volatile" rw="True" size="10737418240"/>
        <volume name="kernel" pool="linux-kernel" vid="6.18.51-1.qubes.fc41" rw="False"/>
      </volume-config>
    </domain>
    <domain id="domain-2" class="AppVM">
      <properties>
        <property name="name">work</property>
        <property name="template">fedora-44-xfce</property>
      </properties>
      <volume-config>
        <volume name="root" pool="vm-pool" vid="qubes_dom0/vm-work-root" rw="False" snap_on_start="True" source="qubes_dom0/vm-fedora-44-xfce-root"/>
        <volume name="private" pool="vm-pool" vid="qubes_dom0/vm-work-private" revisions_to_keep="2" rw="True" save_on_stop="True" size="2147483648"/>
        <volume name="volatile" pool="vm-pool" vid="qubes_dom0/vm-work-volatile" rw="True" size="10737418240"/>
      </volume-config>
    </domain>
    <domain id="domain-0" class="AdminVM">
      <properties><property name="name">dom0</property></properties>
    </domain>
  </domains>
</qubes>
"#;

    /// Qubes 4.3's grub.cfg Xen entry (the Q0 guest's, shortened).
    pub(crate) const GRUB_CFG: &str = r"### BEGIN /etc/grub.d/20_linux_xen ###
menuentry 'Qubes, with Xen hypervisor' --class qubes --class gnu-linux --class gnu --class os --class xen $menuentry_id_option 'xen-gnulinux-simple-ab' {
	insmod part_gpt
	echo	'Loading Xen 4.19.5 ...'
	multiboot2	/xen-4.19.5.gz placeholder console=com1 com1=115200,8n1 dom0_mem=min:1024M dom0_mem=max:4096M ucode=scan smt=off gnttab_max_frames=2048 gnttab_max_maptrack_frames=4096 ${xen_rm_opts}
	echo	'Loading Linux 6.18.51-1.qubes.fc41.x86_64 ...'
	module2	/vmlinuz-6.18.51-1.qubes.fc41.x86_64 placeholder root=/dev/mapper/qubes_dom0-root ro rd.luks.uuid=luks-bc000000-0000-4000-8000-000000000003 rd.lvm.lv=qubes_dom0/root rd.lvm.lv=qubes_dom0/swap console=hvc0 initcall_blacklist=print_s5_reset_status_mmio
	echo	'Loading initial ramdisk ...'
	module2 --nounzip   /initramfs-6.18.51-1.qubes.fc41.x86_64.img
}
### END /etc/grub.d/20_linux_xen ###
";

    pub(crate) const DEFAULT_GRUB: &str = r#"GRUB_TIMEOUT=5
GRUB_DISTRIBUTOR="$(sed 's, release .*$,,g' /etc/system-release)"
GRUB_CMDLINE_LINUX="rd.luks.uuid=luks-bc000000-0000-4000-8000-000000000003 rd.lvm.lv=qubes_dom0/root rd.lvm.lv=qubes_dom0/swap plymouth.ignore-serial-consoles console=hvc0 initcall_blacklist=print_s5_reset_status_mmio"
GRUB_CMDLINE_XEN_DEFAULT="console=none dom0_mem=min:1024M dom0_mem=max:4096M ucode=scan smt=off gnttab_max_frames=2048 gnttab_max_maptrack_frames=4096"
GRUB_CMDLINE_XEN_DEFAULT="console=com1 com1=115200,8n1 dom0_mem=min:1024M dom0_mem=max:4096M ucode=scan smt=off gnttab_max_frames=2048 gnttab_max_maptrack_frames=4096"
GRUB_TERMINAL="serial console"
"#;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qubes_xml() {
        let q = parse_xml(sample::XML);
        let pools = q.get("pools").and_then(Value::as_array).unwrap();
        assert_eq!(pools.len(), 3);
        assert_eq!(s(&pools[2], "volume_group").as_deref(), Some("qubes_dom0"));
        assert_eq!(s(&pools[2], "thin_pool").as_deref(), Some("vm-pool"));
        assert_eq!(s(&pools[2], "driver").as_deref(), Some("lvm_thin"));
        let vols = q.get("volumes").and_then(Value::as_array).unwrap();
        assert_eq!(vols.len(), 7);
        assert_eq!(s(&vols[0], "qube").as_deref(), Some("fedora-44-xfce"));
        assert_eq!(s(&vols[0], "class").as_deref(), Some("TemplateVM"));
        assert_eq!(
            vols[0].get("size_bytes").and_then(Value::as_u64),
            Some(20 << 30)
        );
        assert_eq!(
            vols[0].get("save_on_stop").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(s(&vols[4], "qube").as_deref(), Some("work"));
        assert_eq!(
            vols[4].get("snap_on_start").and_then(Value::as_bool),
            Some(true)
        );
        // The label property and the global default_template aren't names.
        assert!(
            vols.iter()
                .all(|v| s(v, "qube").as_deref() != Some("black"))
        );
        // By LV name: the volume, its revisions, its -snap.
        assert_eq!(
            volume_of(&q, "qubes_dom0", "vm-work-private")
                .and_then(|v| s(v, "volume"))
                .as_deref(),
            Some("private")
        );
        assert!(volume_of(&q, "qubes_dom0", "vm-work-private-1794670270-back").is_some());
        assert!(volume_of(&q, "qubes_dom0", "vm-work-private-snap").is_some());
        assert!(volume_of(&q, "qubes_dom0", "vm-work-private-x-back").is_none());
        assert!(volume_of(&q, "other", "vm-work-private").is_none());
        assert!(volume_of(&q, "qubes_dom0", "root").is_none());
        // Escapes and comments.
        let q = parse_xml(
            "<!-- <domain> --><domains><domain class=\"AppVM\"><properties><property name=\"name\">a&amp;b</property></properties><volume-config><volume name='private' vid='vg/vm-a-private'/></volume-config></domain></domains>",
        );
        assert_eq!(
            q.at(&["volumes", "0", "qube"]).and_then(Value::as_str),
            Some("a&b")
        );
    }

    /// What counts as an LV nothing read: a visible one without a device;
    /// not a pool, a hidden LV, a classic snapshot's link, one with a device
    /// (by its UUID, or by name in a dump without one), an empty thin LV,
    /// nor the LVs of a group that lies in a raw volume.
    #[test]
    fn inactive() {
        let lvm = crate::json::parse(
            r#"{"volume_groups": [
            {"name": "vg", "extent_size_bytes": 4194304,
             "physical_volumes": [{"name": "pv0", "device": "sda1"}],
             "logical_volumes": [
              {"name": "pool", "id": "p", "status": ["VISIBLE"], "data_used_bytes": 65536, "segments": [{"type": "thin-pool"}]},
              {"name": "pool_tdata", "id": "d", "status": ["READ"], "segments": [{"type": "striped"}]},
              {"name": "cpool", "id": "c", "status": ["VISIBLE"], "segments": [{"type": "cache-pool"}]},
              {"name": "snapshot0", "id": "s0", "status": ["VISIBLE"], "segments": [{"type": "snapshot"}]},
              {"name": "idle", "id": "i", "status": ["VISIBLE"], "segments": [{"type": "thin", "thin_pool": "pool", "extent_count": 256}]},
              {"name": "snap", "id": "n", "status": ["VISIBLE"], "flags": ["ACTIVATION_SKIP"], "segments": [{"type": "thin", "thin_pool": "pool", "origin": "idle", "extent_count": 256}]},
              {"name": "fresh", "id": "f", "status": ["VISIBLE"], "mapped_bytes": 0, "segments": [{"type": "thin", "thin_pool": "pool", "extent_count": 1}]},
              {"name": "none", "id": "o", "status": ["VISIBLE"], "segments": [{"type": "thin", "thin_pool": "empty", "extent_count": 1}]},
              {"name": "empty", "id": "e", "status": ["VISIBLE"], "data_used_bytes": 0, "segments": [{"type": "thin-pool"}]},
              {"name": "lin", "id": "l", "status": ["VISIBLE"], "segments": [{"type": "striped", "extent_count": 2}, {"type": "striped", "extent_count": 3}]},
              {"name": "up", "id": "u", "status": ["VISIBLE"], "segments": [{"type": "striped", "extent_count": 2}]},
              {"name": "old", "id": "w", "status": ["VISIBLE"], "segments": [{"type": "striped", "extent_count": 2}]},
              {"name": "vm-x-volatile", "id": "v", "status": ["VISIBLE"], "segments": [{"type": "thin", "thin_pool": "pool", "extent_count": 1}]}
             ]},
            {"name": "guest", "extent_size_bytes": 4194304,
             "physical_volumes": [{"name": "pv0", "device": "dm-4"}],
             "logical_volumes": [{"name": "root", "id": "g", "status": ["VISIBLE"], "segments": [{"type": "striped", "extent_count": 2}]}]}
            ]}"#,
        )
        .unwrap();
        let dms = crate::json::parse(
            r#"[
            {"name": "dm-1", "dm": {"vg": "vg", "lv": "up", "lv_uuid": "u"}},
            {"name": "dm-2", "dm": {"vg": "vg", "lv": "old"}},
            {"name": "dm-3", "dm": {"vg": "vg", "lv": "lin", "lv_uuid": "other"}},
            {"name": "dm-5", "dm": {"vg": "vg", "lv": "idle", "lv_uuid": "i", "lv_layer": "real"}},
            {"name": "dm-4", "dm": {"vg": "vg", "lv": "disk", "lv_uuid": "k"}, "raw_volume": {"image": "x"}}
            ]"#,
        )
        .unwrap();
        let dm = dms.as_array().unwrap();
        let names = |dom0: bool| -> Vec<String> {
            inactive_lvs(&lvm, dm, None, dom0)
                .iter()
                .map(|l| format!("{}/{} {} {} {}", l.vg, l.lv, l.kind, l.bytes >> 20, l.skip))
                .collect()
        };
        let mut want = vec![
            "vg/idle thin 1024 false",
            "vg/snap thin 1024 true",
            "vg/lin striped 20 false",
        ];
        assert_eq!(names(true), want);
        // The name alone, on a system that isn't Qubes, says nothing.
        want.push("vg/vm-x-volatile thin 4 false");
        assert_eq!(names(false), want);
    }

    /// qubes.xml's word on a volatile volume before the name's.
    #[test]
    fn volatile_volumes() {
        let q = parse_xml(
            "<domains><domain class=\"AppVM\"><properties><property name=\"name\">a</property></properties><volume-config><volume name='volatile' vid='vg/vm-a-volatile'/><volume name='private' vid='vg/vm-b-volatile'/></volume-config></domain></domains>",
        );
        assert!(is_volatile(Some(&q), false, "vg", "vm-a-volatile"));
        assert!(!is_volatile(Some(&q), true, "vg", "vm-b-volatile"));
        assert!(is_volatile(Some(&q), true, "vg", "vm-gone-volatile"));
        assert!(is_volatile(None, true, "vg", "vm-a-volatile"));
        assert!(!is_volatile(None, false, "vg", "vm-a-volatile"));
        assert!(!is_volatile(None, true, "vg", "scratch-volatile"));
    }

    #[test]
    fn xen_boot() {
        let e = xen_entries(sample::GRUB_CFG);
        assert_eq!(e.len(), 1);
        assert_eq!(
            s(&e[0], "title").as_deref(),
            Some("Qubes, with Xen hypervisor")
        );
        assert!(
            s(&e[0], "multiboot2")
                .unwrap()
                .starts_with("/xen-4.19.5.gz placeholder console=com1")
        );
        let m = e[0].get("modules").and_then(Value::as_array).unwrap();
        assert_eq!(m.len(), 2);
        assert!(
            m[0].as_str()
                .unwrap()
                .contains("rd.luks.uuid=luks-bc000000-0000-4000-8000-000000000003")
        );
        assert_eq!(
            m[1].as_str(),
            Some("--nounzip   /initramfs-6.18.51-1.qubes.fc41.x86_64.img")
        );
        // The last assignment wins (the guest's %post replaces console=none).
        assert!(
            default_grub_var(sample::DEFAULT_GRUB, "GRUB_CMDLINE_XEN_DEFAULT")
                .unwrap()
                .starts_with("console=com1 ")
        );
        assert!(
            default_grub_var(sample::DEFAULT_GRUB, "GRUB_CMDLINE_LINUX")
                .unwrap()
                .contains("rd.lvm.lv=qubes_dom0/root")
        );
        assert_eq!(default_grub_var("", "X"), None);
        assert_eq!(
            product(Some("qubes"), Some("4.3")).as_deref(),
            Some("Qubes OS 4.3")
        );
        assert_eq!(product(Some("fedora"), Some("44")), None);
    }

    /// A system of one disk whose partition sda1 is VG vg's PV, with
    /// RUNNER's answers (pvs answered with vg on sda1).
    fn lvm_sys(
        tag: &str,
        runner: crate::sys::FakeRunner,
        root: bool,
    ) -> (crate::testutil::Tree, Sys) {
        let t = crate::testutil::Tree::new(tag);
        let img = vec![0u8; 1 << 20];
        t.disk("sda", "8:0", &img, 512)
            .partition("sda", "sda1", "8:1", 1, 64, 512, &img)
            .disk("sdb", "8:16", &img, 512);
        let mut runner = runner;
        runner
            .answers
            .entry(sample::PVS.into())
            .or_insert_with(|| "  vg|/dev/sda1\n".into());
        let s = Sys::new(t.root(), Box::new(runner), root);
        (t, s)
    }

    /// The lvchange that activates FULL: a thin LV's has no list.
    fn on(full: &str, skip: bool, thin: bool) -> String {
        format!(
            "lvchange --activate y {}{}{full}",
            if skip { "--ignoreactivationskip " } else { "" },
            if thin {
                String::new()
            } else {
                format!("--config activation {{ read_only_volume_list = [ \"{full}\" ] }} ")
            }
        )
    }

    #[test]
    fn activated_until_dropped() {
        use crate::sys::FakeRunner;
        let failed = vec!["vg/lv: activated for the dump, and `lvchange -an` failed after it"];
        // Skipped and inactive (k at 9, no a at 4): activated, and
        // deactivated when the Activated goes.
        let r = || {
            FakeRunner::default()
                .with(
                    sample::LVS,
                    &(sample::lvs("vg", "lv", "Vwi---tz-k", "thin,sparse", "p", "")
                        + &sample::lvs("vg", "on", "Vwi-a-tz-k", "thin,sparse", "p", "")
                        + &sample::lvs("vg", "p", "twi-aotz--", "thin,pool", "", "")),
                )
                .with(&on("vg/lv", true, true), "")
                .with("blockdev --setro /dev/mapper/vg-lv", "")
                .with("blockdev --setrw /dev/mapper/vg-lv", "")
        };
        let (_t, s) = lvm_sys(
            "qubes-activated-1",
            r().with("lvchange --activate n vg/lv", ""),
            true,
        );
        drop(activate_inactive(&s, &[], None, false));
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
        // The -an fails: said at the drop, not before.
        let r2 = r();
        let calls = r2.calls.clone();
        let (_t, s) = lvm_sys("qubes-activated-2", r2, true);
        let a = activate_inactive(&s, &[], None, false);
        assert_eq!(a.lvs, vec!["vg/lv"]);
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
        drop(a);
        assert_eq!(s.warnings(), failed);
        assert!(
            calls
                .borrow()
                .iter()
                .any(|c| c == "blockdev --setrw /dev/mapper/vg-lv")
        );
        // A panic while it is held: the unwind deactivates too.
        let (_t, s) = lvm_sys("qubes-activated-3", r(), true);
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _a = activate_inactive(&s, &[], None, false);
            panic!("in the dump");
        }));
        assert!(got.is_err());
        assert_eq!(s.warnings(), failed);
        // The -an fails and the device can't be set read-write: said.
        let mut no_rw = r();
        no_rw.answers.retain(|k, _| !k.contains("--setrw"));
        let (_t, s) = lvm_sys("qubes-activated-5", no_rw, true);
        drop(activate_inactive(&s, &[], None, false));
        assert_eq!(s.warnings()[0], failed[0]);
        assert_eq!(
            s.warnings()[1],
            "vg/lv: its device stays read-only (blockdev --setrw failed)"
        );
        // The device can't be set read-only: let go at once, as failed.
        let mut no_ro = r().with("lvchange --activate n vg/lv", "");
        no_ro.answers.retain(|k, _| !k.contains("--setro"));
        let calls = no_ro.calls.clone();
        let (_t, s) = lvm_sys("qubes-activated-6", no_ro, true);
        let a = activate_inactive(&s, &[], None, false);
        assert!(a.lvs.is_empty() && a.thins.is_empty());
        assert_eq!(a.failed, vec!["vg/lv"]);
        drop(a);
        assert_eq!(
            calls
                .borrow()
                .iter()
                .filter(|c| c.as_str() == "lvchange --activate n vg/lv")
                .count(),
            1
        );
        assert_eq!(
            s.warnings(),
            vec![
                "vg/lv has activation skip and couldn't be activated read-only for the dump (blockdev --setro failed): its content wasn't read, and bko-holt load refuses this layout without --accept-empty vg/lv"
            ]
        );
        // Not root: nothing activated, nothing to let go.
        let (_t, s) = lvm_sys("qubes-activated-4", r(), false);
        drop(activate_inactive(&s, &[], None, false));
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }

    /// A system (`lvm_sys`) whose LVM is LVS (`sample::Lvm`), of boot b1,
    /// with FILES in the run directory.  With it, its LVM.
    fn state_sys(
        tag: &str,
        lvs: &[(&str, &str, bool)],
        files: &[(&str, String)],
    ) -> (crate::testutil::Tree, sample::Lvm) {
        let (t, _) = lvm_sys(tag, crate::sys::FakeRunner::default(), true);
        t.file(BOOT_ID, "b1\n");
        for (name, text) in files {
            t.file(&format!("{RUN_DIR}/{name}"), text);
        }
        let lvs = lvs
            .iter()
            .map(|(n, a, ro)| ((*n).to_string(), (*a).to_string(), *ro))
            .collect();
        let lvm = sample::Lvm {
            lvs: std::rc::Rc::new(std::cell::RefCell::new(lvs)),
            ..Default::default()
        };
        (t, lvm)
    }

    /// The next process on T with LVM's state: a runner of its own (its
    /// calls, and the one its Ctrl-C comes with).
    fn next_sys(t: &crate::testutil::Tree, lvm: &sample::Lvm, stop_at: Option<String>) -> Sys {
        let fake = crate::sys::FakeRunner {
            stop_at,
            calls: lvm.fake.calls.clone(),
            ..Default::default()
        }
        .with(sample::PVS, "  vg|/dev/sda1\n");
        let lvm = sample::Lvm {
            fake,
            lvs: lvm.lvs.clone(),
            fails: lvm.fails.clone(),
            record: Some(t.p(&record_path())),
            meanwhile: lvm.meanwhile.clone(),
        };
        Sys::new(t.root(), Box::new(lvm), true)
    }

    /// The records in T's run directory, by name.
    fn records(t: &crate::testutil::Tree) -> Vec<(String, Value)> {
        let mut all: Vec<(String, Value)> = std::fs::read_dir(t.p(RUN_DIR))
            .into_iter()
            .flatten()
            .map(|e| {
                let e = e.unwrap();
                let v = std::fs::read_to_string(e.path()).unwrap();
                (
                    e.file_name().into_string().unwrap(),
                    crate::json::parse(&v).unwrap_or(Value::Null),
                )
            })
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    /// The look at what is active and open.
    const LOOK: &str = "dmsetup info -c --noheadings --separator : -o name,open";

    /// Two stopped guests' LVs and their pool, as Proxmox leaves them.
    const STOPPED: [(&str, &str, bool); 3] = [
        ("vg/a", "Vwi---tz--", false),
        ("vg/lin", "-wi-------", false),
        ("vg/pool", "twi---tz--", false),
    ];

    /// A dump that is killed (its `Activated` never dropped) leaves its LVs
    /// active and its record; the next lets them go by it and reads them as
    /// that one did, and leaves neither.  The stop signals are held back
    /// from before the first is activated until the last is let go.
    #[test]
    fn the_next_dump_lets_go_what_a_killed_one_left() {
        use std::os::unix::fs::PermissionsExt;
        let (t, lvm) = state_sys("qubes-killed-1", &STOPPED, &[]);
        let s = next_sys(&t, &lvm, None);
        std::mem::forget(activate_inactive(&s, &[], None, false));
        assert_eq!(lvm.active(), ["vg/a", "vg/lin", "vg/pool"]);
        let rec = records(&t);
        assert_eq!(rec.len(), 1);
        let name = format!("dump-lvs.{}.", std::process::id());
        assert!(rec[0].0.starts_with(&name), "{}", rec[0].0);
        let of = |k: &str| rec[0].1.get(k).map(Value::compact).unwrap();
        assert_eq!(of("lvs"), r#"["vg/a","vg/lin"]"#);
        assert_eq!(of("pools"), r#"["vg/pool"]"#);
        assert_eq!(of("boot"), r#""b1""#);
        assert_eq!(of("pid"), std::process::id().to_string());
        assert_eq!(
            rec[0].1.get_str("start"),
            crate::sys::process_start(std::process::id()).as_deref()
        );
        for (path, mode) in [(record_path().as_str(), 0o600), (RUN_DIR, 0o700)] {
            let m = std::fs::metadata(t.p(path)).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, mode, "{path}");
        }

        // The next: they go, pool and all, before it looks at anything.
        lvm.fake.calls.borrow_mut().clear();
        let s = next_sys(&t, &lvm, None);
        let a = activate_inactive(&s, &[], None, false);
        let calls: Vec<String> = lvm
            .fake
            .calls
            .borrow()
            .iter()
            .filter(|c| !c.starts_with("lvs ") && !c.starts_with("pvs "))
            .cloned()
            .collect();
        assert_eq!(
            calls,
            [
                "blockdev --getro /dev/mapper/vg-a".to_string(),
                "blockdev --getro /dev/mapper/vg-lin".to_string(),
                "lvchange --activate n vg/a".to_string(),
                "lvchange --activate n vg/lin".to_string(),
                "lvchange --activate n vg/pool".to_string(),
                "signals held".to_string(),
                LOOK.to_string(),
                on("vg/a", false, true),
                LOOK.to_string(),
                "blockdev --setro /dev/mapper/vg-a".to_string(),
                LOOK.to_string(),
                on("vg/lin", false, false),
            ]
        );
        assert_eq!(a.names(), ["vg/a", "vg/lin"]);
        assert_eq!((&a.lvs, a.others.len()), (&a.names(), 0));
        drop(a);
        let calls = lvm.fake.calls.borrow().clone();
        assert_eq!(
            calls[calls.len() - 2..],
            ["lvchange --activate n vg/pool", "signals back"]
        );
        assert!(lvm.active().is_empty(), "{:?}", lvm.active());
        assert!(records(&t).is_empty());
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());

        // With nothing else to activate (another disk's --only-disk), too.
        let s = next_sys(&t, &lvm, None);
        std::mem::forget(activate_inactive(&s, &[], None, false));
        let s = next_sys(&t, &lvm, None);
        let a = activate_inactive(&s, &["sdb".to_string()], None, false);
        assert!(a.names().is_empty());
        assert!(lvm.active().is_empty() && records(&t).is_empty());
    }

    /// What of a record isn't let go, and so is raw here too and said: what
    /// something has open, what is read-write (its dump was killed before it
    /// set it read-only, or somebody activated it since), and what LVM
    /// doesn't let go; not what is open and read-write, a guest's by now.
    /// What a running dump has activated is raw here too, and its own.  And
    /// which records say nothing.
    #[test]
    fn leftovers_that_stay() {
        // (A process that runs as long as this one.)
        let other = std::os::unix::process::parent_id();
        let start = crate::sys::process_start(other);
        let rec = |boot: &str, pid: u32, start: &str, lvs: &str| {
            format!(
                r#"{{"boot":"{boot}","pid":{pid},"start":"{start}","lvs":[{lvs}],"pools":["vg/pool"]}}"#
            )
        };
        let live = |lvs: &str| rec("b1", other, start.as_deref().unwrap_or_default(), lvs);
        // (A pid that has come round again started at another time.)
        let dead = |lvs: &str| rec("b1", other, "x", lvs);
        // The LVs left, then: `names`, what is active before the drop and
        // after it, the warnings, the records left.
        let case = |tag: &str, lvs: &[(&str, &str, bool)], files: &[(&str, String)], fail: &str| {
            let (t, lvm) = state_sys(tag, lvs, files);
            lvm.fails.borrow_mut().push(fail.to_string());
            let s = next_sys(&t, &lvm, None);
            let a = activate_inactive(&s, &[], None, false);
            let (names, own) = (a.names(), a.lvs.clone());
            drop(a);
            let left: Vec<String> = records(&t).into_iter().map(|r| r.0).collect();
            (names, own, lvm.active(), s.warnings(), left)
        };
        let up = |a: &'static str, ro: bool| {
            [
                ("vg/a", a, ro),
                ("vg/lin", "-wi-a-----", true),
                ("vg/pool", "twi-aotz--", false),
            ]
        };
        let both = r#""vg/a","vg/lin""#;
        let open = "LVM: an earlier dump left these active, and this one doesn't let them go, as something has them open: vg/a; close what uses them (they are read-only, so a guest started since can't write to them), then dump again";
        let rw = "LVM: an earlier dump left these active, and this one doesn't let them go, as they are read-write: vg/a; deactivate them (lvchange -an) if no guest needs them, then dump again";

        let failed = "vg/a: activated for the dump, and `lvchange -an` failed after it";

        // One that isn't let go is raw as the other, stays and is said, and
        // so does its record.  (The other isn't taken for active by a second
        // record once the first has let it go.)
        for (tag, attr, ro, says) in [
            ("qubes-stay-1", "Vwi-aotz--", true, open),
            ("qubes-stay-2", "Vwi-a-tz--", false, rw),
            ("qubes-stay-11", "Vwi-a-tz--", true, failed),
        ] {
            let files = [
                ("dump-lvs.x7", dead(both)),
                ("dump-lvs.x8", dead(r#""vg/lin""#)),
            ];
            let off = "lvchange --activate n vg/a";
            let (names, own, active, w, left) = case(tag, &up(attr, ro), &files, off);
            assert_eq!(names, ["vg/lin", "vg/a"], "{tag}");
            assert_eq!(own, ["vg/lin"], "{tag}");
            assert_eq!(active, ["vg/a", "vg/pool"], "{tag}");
            assert_eq!(w, [says], "{tag}");
            assert_eq!(left, ["dump-lvs.x7"], "{tag}");
        }

        // Open and read-write: a guest's since, not one of the dump's.  But
        // its record stays, and it is one again when nothing has it open.
        let files = [("dump-lvs.x7", dead(both))];
        let (t, lvm) = state_sys("qubes-stay-3", &up("Vwi-aotz--", false), &files);
        let names = || {
            let s = next_sys(&t, &lvm, None);
            let names = activate_inactive(&s, &[], None, false).names();
            (names.join(" "), s.warnings().join(" "))
        };
        assert_eq!(names(), ("vg/lin".into(), String::new()));
        assert_eq!(lvm.active(), ["vg/a", "vg/pool"]);
        lvm.lvs.borrow_mut()[0].1.replace_range(5..6, "-");
        assert_eq!(names(), ("vg/lin vg/a".into(), rw.into()));
        // (Let go by hand; so nothing has the pool open either.)
        lvm.lvs.borrow_mut()[0].1.replace_range(4..5, "-");
        lvm.lvs.borrow_mut()[2].1.replace_range(5..6, "-");
        assert_eq!(names(), ("vg/a vg/lin".into(), String::new()));
        assert!(records(&t).is_empty());

        // The killed dump's pid is this one's by now: its record stays beside
        // this one's own, and tells the next dump the same.
        let me = std::process::id();
        let (own, began) = (record_path(), crate::sys::process_start(me));
        let old = own
            .strip_suffix(began.as_deref().unwrap_or_default())
            .map_or(own.clone(), |o| format!("{o}x"));
        let old = old.rsplit('/').next().unwrap();
        let files = [(old, rec("b1", me, "x", both))];
        let (t, lvm) = state_sys("qubes-stay-13", &up("Vwi-aotz--", true), &files);
        for dump in 1..3 {
            let s = next_sys(&t, &lvm, None);
            let a = activate_inactive(&s, &[], None, false);
            assert_eq!(a.names(), ["vg/lin", "vg/a"], "dump {dump}");
            assert_eq!(records(&t).len(), 2, "dump {dump}");
            drop(a);
            assert_eq!(s.warnings(), [open], "dump {dump}");
            assert_eq!(records(&t).len(), 1, "dump {dump}");
        }

        // A dump that still runs: raw here too, and its own to let go, also
        // one it hasn't set read-only yet; another's record of the same LV
        // doesn't change that.  (Haiku's ps can't say when a process began.)
        for (tag, ro, files) in [
            ("qubes-stay-4", true, vec![("dump-lvs.x9", live(both))]),
            ("qubes-stay-5", false, vec![("dump-lvs.x9", live(both))]),
            (
                "qubes-stay-6",
                true,
                vec![("dump-lvs.x7", dead(both)), ("dump-lvs.x9", live(both))],
            ),
        ] {
            if start.is_none() {
                continue;
            }
            let (names, own, active, w, left) = case(tag, &up("Vwi-a-tz--", ro), &files, "");
            assert_eq!(names.len(), 2, "{tag}: {names:?}");
            assert!(own.is_empty() && w.is_empty(), "{tag}: {own:?} {w:?}");
            assert_eq!(active, ["vg/a", "vg/lin", "vg/pool"], "{tag}");
            assert_eq!(left, ["dump-lvs.x9"], "{tag}");
        }

        // And one that such a dump activates only after this one has listed
        // them, and hasn't set read-only yet: not a guest's.
        if start.is_some() {
            let files = [("dump-lvs.x9", live(both))];
            let (t, lvm) = state_sys("qubes-stay-14", &STOPPED, &files);
            let then = ("signals held".into(), "vg/a".into(), false, false);
            lvm.meanwhile.borrow_mut().push(then);
            let s = next_sys(&t, &lvm, None);
            let a = activate_inactive(&s, &[], None, false);
            assert_eq!(a.names(), ["vg/lin", "vg/a"]);
            assert!(a.left.is_empty(), "{:?}", a.left);
            drop(a);
            assert_eq!(lvm.active(), ["vg/a", "vg/pool"]);
            assert!(!lvm.lvs.borrow()[0].2);
            assert_eq!(records(&t).len(), 1);
            assert!(s.warnings().is_empty(), "{:?}", s.warnings());
        }

        // Another boot's, one cut short, no record, and one from before a
        // source was opened on the stick, whose LVs are read-only as well.
        for (tag, name, text, source) in [
            (
                "qubes-stay-7",
                "dump-lvs.x7",
                rec("b0", other, "x", both),
                false,
            ),
            (
                "qubes-stay-8",
                "dump-lvs.x7",
                dead(both)[..40].to_string(),
                false,
            ),
            ("qubes-stay-9", "load.lock", dead(both), false),
            ("qubes-stay-12", "dump-lvs.x7", dead(both), true),
        ] {
            let mut files = vec![(name, text.clone())];
            files.extend(source.then(|| ("source.json", "{}".to_string())));
            let (names, _, active, w, left) = case(tag, &up("Vwi-a-tz--", true), &files, "");
            assert!(names.is_empty() && w.is_empty(), "{tag}: {names:?} {w:?}");
            assert_eq!(active.len(), 3, "{tag}");
            assert_eq!(left.len(), files.len(), "{tag}: {left:?}");
        }

        // Not root: no command is run, and the record is left as it is.
        let files = [("dump-lvs.x7", dead(both))];
        let (t, lvm) = state_sys("qubes-stay-10", &up("Vwi-a-tz--", true), &files);
        let (calls, active) = (lvm.fake.calls.clone(), lvm.lvs.clone());
        let s = Sys::new(t.root(), Box::new(lvm), false);
        drop(activate_inactive(&s, &[], None, false));
        assert!(calls.borrow().is_empty(), "{calls:?}");
        assert_eq!(active.borrow()[0].1, "Vwi-a-tz--");
        assert_eq!(records(&t).len(), 1);
    }

    /// A guest that is started once the LVs are listed: its LV is active when
    /// the dump comes to it, and is left as any running guest's: not
    /// read-only, not let go, and not in the record.  Or it opens one that
    /// the dump has just activated: that is the dump's, but read-write.
    #[test]
    fn what_a_guest_takes_meanwhile_is_left_to_it() {
        let set = "blockdev --setro /dev/mapper/vg-a";
        // The LV, and after which command it is active, open or read-only.
        for (tag, lv, after, open, ro) in [
            ("qubes-taken-1", "vg/a", "signals held", true, false),
            ("qubes-taken-2", "vg/lin", "signals held", true, false),
            ("qubes-taken-3", "vg/lin", set, false, false),
            // (LVM's own permission: a template of Proxmox's.)
            ("qubes-taken-4", "vg/lin", set, false, true),
        ] {
            let (t, lvm) = state_sys(tag, &STOPPED, &[]);
            let then = (after.to_string(), lv.to_string(), open, ro);
            lvm.meanwhile.borrow_mut().push(then);
            let s = next_sys(&t, &lvm, None);
            let act = activate_inactive(&s, &[], None, false);
            let own = if lv == "vg/a" { "vg/lin" } else { "vg/a" };
            assert_eq!(act.names(), [own], "{tag}");
            assert!(act.left.contains_key(lv), "{tag}");
            let rec = records(&t);
            let lvs = rec[0].1.get("lvs").map(Value::compact).unwrap();
            assert_eq!(rec.len(), 1, "{tag}");
            assert_eq!(lvs, format!("[\"{own}\"]"), "{tag}");
            drop(act);
            assert!(records(&t).is_empty(), "{tag}");
            assert!(s.warnings().is_empty(), "{tag}: {:?}", s.warnings());
            // It is as the guest had it, and no command was given it.
            let all = lvm.lvs.borrow();
            let (_, attr, now_ro) = all.iter().find(|l| l.0 == lv).unwrap();
            let state = if open { "ao" } else { "a-" };
            assert_eq!((&attr[4..6], *now_ro), (state, ro), "{tag}");
            let calls = lvm.fake.calls.borrow();
            let on_it = |c: &String| c.ends_with(lv) || c.ends_with(&node(lv));
            assert!(!calls.iter().any(on_it), "{tag}: {calls:?}");
        }
        // Udev has a new device open too, but only for a moment.
        for (tag, guest) in [("qubes-taken-5", true), ("qubes-taken-6", false)] {
            let (t, lvm) = state_sys(tag, &STOPPED, &[]);
            let a = || "vg/a".to_string();
            let mut then = vec![(on("vg/a", false, true), a(), true, false)];
            then.extend((!guest).then(|| (LOOK.to_string(), a(), false, false)));
            lvm.meanwhile.borrow_mut().extend(then);
            let s = next_sys(&t, &lvm, None);
            let act = activate_inactive(&s, &[], None, false);
            assert_eq!(act.names(), ["vg/a", "vg/lin"], "{tag}");
            assert_eq!(lvm.lvs.borrow()[0].2, !guest, "{tag}");
            drop(act);
            assert_eq!(lvm.active().is_empty(), !guest, "{tag}");
            assert_eq!(records(&t).is_empty(), !guest, "{tag}");
            assert_eq!(s.warnings().is_empty(), !guest, "{tag}");
            assert!(!lvm.lvs.borrow()[0].2 || !guest, "{tag}");
        }
        // The record can't be written again: the one before does.
        let (t, lvm) = state_sys("qubes-taken-7", &STOPPED, &[]);
        let s = next_sys(&t, &lvm, None);
        let mut act = activate_inactive(&s, &[], None, false);
        let new = t.p(&record_path()).with_extension("new");
        std::fs::create_dir(&new).unwrap();
        act.record(&[]);
        std::fs::remove_dir(new).unwrap();
        assert!(records(&t)[0].1.compact().contains("vg/lin"));
        drop(act);
        assert!(records(&t).is_empty());
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }

    /// An activation that fails though it was done (it was ended halfway, or
    /// the device can't be set read-only) is undone at once.  Where that
    /// fails too, the LV is one of those activated, raw as they are and let
    /// go with them.
    #[test]
    fn a_failed_activation_is_undone() {
        for (tag, lv, fail) in [
            ("qubes-undo-1", "vg/a", on("vg/a", false, true)),
            ("qubes-undo-2", "vg/lin", on("vg/lin", false, false)),
            (
                "qubes-undo-3",
                "vg/a",
                "blockdev --setro /dev/mapper/vg-a".to_string(),
            ),
        ] {
            let (t, lvm) = state_sys(tag, &STOPPED, &[]);
            lvm.fails.borrow_mut().push(fail.clone());
            let s = next_sys(&t, &lvm, None);
            let a = activate_inactive(&s, &[], None, false);
            assert_eq!(a.failed, [lv], "{tag}");
            assert!(!a.names().contains(&lv.to_string()), "{tag}");
            assert!(!lvm.active().contains(&lv.to_string()), "{tag}");
            drop(a);
            assert_eq!(s.warnings().len(), 1, "{tag}: {:?}", s.warnings());
            assert!(lvm.active().is_empty() && records(&t).is_empty(), "{tag}");

            let undo = format!("lvchange --activate n {lv}");
            lvm.fails.borrow_mut().extend([fail, undo]);
            let s = next_sys(&t, &lvm, None);
            let a = activate_inactive(&s, &[], None, false);
            assert_eq!(a.names(), ["vg/a", "vg/lin"], "{tag}");
            assert!(a.failed.is_empty(), "{tag}: {:?}", a.failed);
            drop(a);
            assert!(s.warnings().is_empty(), "{tag}: {:?}", s.warnings());
            assert!(lvm.active().is_empty() && records(&t).is_empty(), "{tag}");
        }
    }

    /// A Ctrl-C: no further LV is activated, those that are go before the
    /// dump ends, and what it ends by says so.  The record is there from
    /// before the first until then.
    #[test]
    fn a_stop_lets_go() {
        let gone =
            "stopped by SIGINT: the logical volumes activated for the dump were let go".to_string();
        // It comes before the first is activated; then ends the look at that
        // one, which says nothing of a guest then; then with the first; and
        // so again, where the first try to let that one go is ended too.
        let (first, off) = (on("vg/a", false, true), "lvchange --activate n vg/a");
        let look = || LOOK.to_string();
        for (tag, at, lvs, fails) in [
            ("qubes-stop-1", sample::PVS.to_string(), vec![], None),
            ("qubes-stop-6", look(), vec![], Some(look())),
            ("qubes-stop-2", first.clone(), vec!["vg/a"], None),
            ("qubes-stop-4", first, vec!["vg/a"], Some(off.to_string())),
        ] {
            let (t, lvm) = state_sys(tag, &STOPPED, &[]);
            lvm.fails.borrow_mut().extend(fails);
            let s = next_sys(&t, &lvm, Some(at));
            let mut a = activate_inactive(&s, &[], None, false);
            assert_eq!(a.lvs, lvs, "{tag}");
            assert_eq!(records(&t).len(), 1, "{tag}");
            assert_eq!(a.go_on(), Err(gone.clone()), "{tag}");
            assert!(lvm.active().is_empty(), "{tag}: {:?}", lvm.active());
            assert!(records(&t).is_empty(), "{tag}");
            // Nor is a device set read-only once it has come.
            let calls = lvm.fake.calls.borrow().join("\n");
            assert!(!calls.contains("--setro"), "{tag}: {calls}");
            // Once is enough: nothing more is run.
            let n = lvm.fake.calls.borrow().len();
            assert_eq!(a.let_go(), Err(gone.clone()), "{tag}");
            drop(a);
            assert_eq!(lvm.fake.calls.borrow().len(), n, "{tag}");
            assert!(s.warnings().is_empty(), "{tag}: {:?}", s.warnings());
        }
        // It comes only as they are let go, and ends that lvchange: once
        // more, but not at once (a hang-up's second signal is on its way).
        let (t, lvm) = state_sys("qubes-stop-5", &STOPPED, &[]);
        lvm.fails.borrow_mut().push(off.to_string());
        let s = next_sys(&t, &lvm, Some(off.to_string()));
        let mut a = activate_inactive(&s, &[], None, false);
        assert_eq!(a.go_on(), Ok(()));
        let t0 = std::time::Instant::now();
        assert_eq!(a.let_go(), Err(gone));
        assert!(t0.elapsed().as_millis() >= 100);
        drop(a);
        assert!(lvm.active().is_empty() && records(&t).is_empty());
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
        // None came: the dump goes on, and ends as ever.
        let (t, lvm) = state_sys("qubes-stop-3", &STOPPED, &[]);
        let s = next_sys(&t, &lvm, None);
        let mut a = activate_inactive(&s, &[], None, false);
        assert_eq!(a.go_on(), Ok(()));
        assert_eq!(lvm.active().len(), 3);
        assert_eq!(a.let_go(), Ok(()));
        assert!(lvm.active().is_empty() && records(&t).is_empty());
        // Something opened one meanwhile: named, and still recorded.
        lvm.fake.calls.borrow_mut().clear();
        let s = next_sys(&t, &lvm, Some(on("vg/lin", false, false)));
        let mut a = activate_inactive(&s, &[], None, false);
        lvm.lvs.borrow_mut()[1].1.replace_range(5..6, "o");
        assert_eq!(
            a.go_on(),
            Err("stopped by SIGINT: these logical volumes, activated for the dump, stay active, as `lvchange -an` failed: vg/lin".into())
        );
        drop(a);
        assert_eq!(lvm.active(), ["vg/lin"]);
        assert_eq!(records(&t).len(), 1);
    }

    /// Plain thin, linear and striped LVs are activated too, one by one,
    /// and what is neither is left, each with its reason.  A pool that was
    /// down goes down again, and stays up when something began to use it.
    #[test]
    fn activates_plain_ones() {
        use crate::sys::FakeRunner;
        let rows = |pool: &str, other: &str| {
            [
                ("pool", pool, "thin,pool", "", ""),
                ("vm-100-disk-0", "Vwi---tz--", "thin,sparse", "pool", ""),
                ("vm-101-disk-0", other, "thin,sparse", "pool", ""),
                ("lin", "-wi-------", "linear", "", ""),
                ("str", "-wi-------", "striped", "", ""),
                ("bad", "-wi-------", "linear", "", ""),
                ("sus", "-wi-s-----", "linear", "", ""),
                ("up", "-wi-ao----", "linear", "", ""),
                ("ext", "ori-------", "linear", "", ""),
                ("of-ext", "Vwi---tz--", "thin,sparse", "pool", "ext"),
                ("r1", "rwi---r---", "raid,raid1", "", ""),
                ("c", "Cwi---C---", "cache", "", ""),
                ("vd", "vwi---v---", "vdo", "", ""),
                ("orig", "owi-------", "linear", "", ""),
                ("snap", "swi---s---", "linear", "", "orig"),
                ("part", "-wi-----p-", "linear", "", ""),
            ]
            .iter()
            .map(|(n, a, l, p, o)| sample::lvs("vg", n, a, l, p, o))
            .collect::<String>()
        };
        let runner = |rows: &str| {
            let mut r = FakeRunner::default()
                .with(sample::LVS, rows)
                .with("blockdev --setro /dev/mapper/vg-vm--100--disk--0", "");
            for l in ["vm-100-disk-0", "lin", "str", "part"] {
                r = r
                    .with(&on(&format!("vg/{l}"), false, l.starts_with("vm-")), "")
                    .with(&format!("lvchange --activate n vg/{l}"), "");
            }
            r
        };
        let r = runner(&rows("twi---tz--", "Vwi-a-tz--"));
        let calls = r.calls.clone();
        let (_t, s) = lvm_sys("qubes-plain-1", r, true);
        let a = activate_inactive(&s, &[], None, false);
        assert_eq!(
            a.lvs,
            vec!["vg/vm-100-disk-0", "vg/lin", "vg/str", "vg/part"]
        );
        assert_eq!(a.failed, vec!["vg/bad"]);
        assert_eq!(
            a.left.keys().map(String::as_str).collect::<Vec<_>>(),
            vec![
                "vg/c",
                "vg/ext",
                "vg/of-ext",
                "vg/orig",
                "vg/r1",
                "vg/snap",
                "vg/vd"
            ]
        );
        assert_eq!(a.left["vg/of-ext"], "vg/of-ext has the external origin ext");
        assert_eq!(
            s.warnings(),
            vec![
                "vg/bad isn't active and couldn't be activated read-only for the dump (lvchange -ay failed): its content wasn't read, and bko-holt load refuses this layout without --accept-empty vg/bad"
            ]
        );
        drop(a);
        // Neither the one that failed nor the pool is touched: lvs lists
        // both as down.
        let off: Vec<String> = calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with("lvchange --activate n"))
            .cloned()
            .collect();
        assert_eq!(
            off,
            vec![
                "lvchange --activate n vg/vm-100-disk-0",
                "lvchange --activate n vg/lin",
                "lvchange --activate n vg/str",
                "lvchange --activate n vg/part"
            ]
        );
        assert_eq!(s.warnings().len(), 1, "{:?}", s.warnings());
        // lvs at the drop: the pool is up, and nothing in it is.  (Where it
        // fails, LVM is asked all the same.)
        let pool = |tag: &str, other: Option<&str>| {
            let mut r = FakeRunner::default().with("lvchange --activate n vg/pool", "");
            if let Some(other) = other {
                r = r.with(sample::LVS, &rows("twi-a-tz--", other));
            }
            let calls = r.calls.clone();
            let (_t, s) = lvm_sys(tag, r, true);
            drop(Activated {
                sys: &s,
                lvs: vec![],
                skips: vec![],
                thins: vec![],
                failed: vec![],
                left: std::collections::BTreeMap::new(),
                listed: None,
                pools: vec![("vg".into(), "pool".into())],
                others: vec![],
                recorded: false,
                signals: None,
            });
            assert!(s.warnings().is_empty(), "{:?}", s.warnings());
            calls
                .borrow()
                .iter()
                .any(|c| c == "lvchange --activate n vg/pool")
        };
        assert!(pool("qubes-plain-2", Some("Vwi---tz--")));
        assert!(!pool("qubes-plain-3", Some("Vwi-a-tz--")));
        assert!(pool("qubes-plain-5", None));
        // A volatile volume of Qubes isn't activated.
        let q = parse_xml(
            "<domains><domain class=\"AppVM\"><properties><property name=\"name\">a</property></properties><volume-config><volume name='volatile' vid='vg/vol'/></volume-config></domain></domains>",
        );
        let (_t, s) = lvm_sys(
            "qubes-plain-4",
            FakeRunner::default().with(
                sample::LVS,
                &sample::lvs("vg", "vol", "Vwi---tz--", "thin,sparse", "pool", ""),
            ),
            true,
        );
        let a = activate_inactive(&s, &[], Some(&q), true);
        assert!(a.lvs.is_empty() && a.left.is_empty() && s.warnings().is_empty());
    }

    /// The volume groups whose inactive LVs stay as they are, and why.
    #[test]
    fn left_alone() {
        use crate::sys::FakeRunner;
        let row = |vg_attr: &str, lock: &str, id: &str| {
            format!("  vg|lv|-wi-------|linear|||{vg_attr}|{lock}|{id}\n")
        };
        let why = |tag: &str, row: &str, pvs: Option<&str>, only: &[&str], cfg: Option<&str>| {
            let mut r = FakeRunner::default()
                .with(sample::LVS, row)
                .with(&on("vg/lv", false, false), "")
                .with("lvchange --activate n vg/lv", "")
                .with("lvm systemid", "  system ID: here\n");
            if let Some(p) = pvs {
                r = r.with(sample::PVS, p);
            }
            let (t, s) = lvm_sys(tag, r, true);
            // dm-3: a guest's disk vg/disk with PV; dm-4: LUKS on sda1.
            t.disk("dm-3", "253:3", &[0u8; 4096], 512)
                .file("/sys/block/dm-3/dm/name", "vg0-disk\n")
                .file("/sys/block/dm-3/dm/uuid", "LVM-aaaa\n")
                .file("/sys/block/dm-3/slaves/sda1", "")
                .disk("dm-4", "253:4", &[0u8; 4096], 512)
                .file("/sys/block/dm-4/dm/name", "luks-x\n")
                .file("/sys/block/dm-4/dm/uuid", "CRYPT-LUKS2-x\n")
                .file("/sys/block/dm-4/slaves/sda1", "")
                .disk("dm-5", "253:5", &[0u8; 4096], 512)
                .file("/sys/block/dm-5/dm/name", "luks-in-vm\n")
                .file("/sys/block/dm-5/dm/uuid", "CRYPT-LUKS2-y\n")
                .file("/sys/block/dm-5/slaves/dm-3", "")
                .disk("zd0", "230:0", &[0u8; 4096], 512)
                .file("/run/udev/data/b230:0", "S:zvol/rpool/data/vm-1-disk-0\n");
            match cfg {
                Some("") => {
                    t.file("/var/lib/pve-cluster/config.db", "");
                }
                Some(c) => {
                    t.file("/etc/pve/storage.cfg", c);
                }
                None => {}
            }
            let only: Vec<String> = only.iter().map(ToString::to_string).collect();
            let a = activate_inactive(&s, &only, None, false);
            let left = a.left.get("vg/lv").cloned();
            assert_eq!(a.lvs.is_empty(), left.is_some());
            drop(a);
            assert!(s.warnings().is_empty(), "{:?}", s.warnings());
            left
        };
        let plain = row("wz--n-", "", "");
        for (tag, row, want) in [
            ("ql-1", plain.clone(), None),
            ("ql-2", row("wz--n-", "none", "here"), None),
            (
                "ql-3",
                row("wz--ns", "sanlock", ""),
                Some(
                    "volume group vg has the lock type sanlock, so they may be in use on another machine",
                ),
            ),
            (
                "ql-4",
                row("wz--nc", "", ""),
                Some("volume group vg is a cluster's, so they may be in use on another machine"),
            ),
            (
                "ql-5",
                row("wzx-n-", "", ""),
                Some("volume group vg is exported"),
            ),
            (
                "ql-6",
                row("wz-pn-", "", ""),
                Some("volume group vg has a physical volume missing"),
            ),
            (
                "ql-7",
                row("wz--n-", "", "there"),
                Some("volume group vg has the system ID there, which isn't this system's"),
            ),
        ] {
            assert_eq!(why(tag, &row, None, &[], None).as_deref(), want, "{tag}");
        }
        for (tag, pvs, only, want) in [
            ("ql-10", "  vg|/dev/mapper/luks-x\n", &["sda"][..], None),
            ("ql-11", "  vg|/dev/sda1\n  vg|/dev/sdb\n", &["sdb"], None),
            (
                "ql-12",
                "  vg|/dev/mapper/luks-x\n",
                &["sdb"],
                Some("no disk of volume group vg is one --only-disk names"),
            ),
            (
                "ql-13",
                "  vg|/dev/mapper/vg0-disk\n",
                &[],
                Some("volume group vg lies on the logical volume vg0-disk"),
            ),
            (
                "ql-14",
                "  vg|/dev/mapper/luks-in-vm\n",
                &["sda"],
                Some("volume group vg lies on the logical volume vg0-disk"),
            ),
            (
                "ql-15",
                "  vg|/dev/zd0\n",
                &[],
                Some("volume group vg lies on the ZFS volume /dev/zvol/rpool/data/vm-1-disk-0"),
            ),
            (
                "ql-16",
                "  vg|/dev/sdz\n",
                &[],
                Some("volume group vg's physical volume /dev/sdz isn't a device here"),
            ),
            (
                "ql-17",
                "  other|/dev/sda1\n",
                &[],
                Some("what volume group vg is on couldn't be listed (pvs)"),
            ),
        ] {
            assert_eq!(
                why(tag, &plain, Some(pvs), only, None).as_deref(),
                want,
                "{tag}"
            );
        }
        let cfg = "dir: local\n\tpath /var/lib/vz\n\nlvm: san\n\tvgname vg\n\tcontent images\n\tshared 1\n";
        assert_eq!(
            why("ql-20", &plain, None, &[], Some(cfg)).as_deref(),
            Some(
                "volume group vg is Proxmox's shared storage san (/etc/pve/storage.cfg), so they may be in use on another machine"
            )
        );
        assert_eq!(
            why("ql-21", &plain, None, &[], Some("lvm: l\n\tvgname vg\n")),
            None
        );
        assert!(
            why("ql-22", &plain, None, &[], Some(""))
                .unwrap()
                .starts_with("this is Proxmox VE and /etc/pve isn't mounted")
        );
    }

    #[test]
    fn pve_storage_cfg() {
        let cfg = "lvm: a\n\tvgname v1\n\tshared 1\n\nlvmthin: b\n\tvgname v2\n\tthinpool p\n# lvm: x\nlvm: c\n\tvgname v3\n\tshared 0\n\nnfs: n\n\tshared 1\nlvm: d\n\tshared\n\tvgname v4\n";
        assert_eq!(
            pve_shared(cfg),
            vec![("v1".into(), "a".into()), ("v4".into(), "d".into())]
        );
        assert!(pve_shared("").is_empty());
    }

    /// A warning per group and reason, with the group's reason in it: one
    /// lvs doesn't list, a shared one; and the raw volumes the dump
    /// activated, but for those with activation skip that are raw anyway,
    /// and those another dump did.
    #[test]
    fn inactive_warnings() {
        let t = crate::testutil::Tree::new("qubes-inactive-warn");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
        let l = |vg: &str, lv: &str| InactiveLv {
            vg: vg.into(),
            lv: lv.into(),
            bytes: 1 << 30,
            kind: "striped".into(),
            skip: false,
            origin: None,
            external: false,
        };
        let a = Activated {
            sys: &s,
            lvs: vec![],
            skips: vec!["vg/rev".into()],
            thins: vec![],
            failed: vec!["vg/f".into()],
            left: [("san/d".to_string(), "R".to_string())].into(),
            listed: Some(["san".to_string(), "vg".to_string()].into()),
            pools: vec![],
            others: vec!["vg/o".into()],
            recorded: false,
            signals: None,
        };
        let none = std::collections::BTreeSet::new();
        warn_inactive(
            &s,
            &[l("vg", "f"), l("vg", "x"), l("san", "d"), l("far", "y")],
            &a,
            &none,
        );
        let w = s.warnings();
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(w[0].contains("far/y (1 GiB); the dump left them alone, as lvs doesn't list volume group far (another system's ID"), "{w:?}");
        assert!(
            w[1].contains("san/d (1 GiB); the dump left them alone, as R; activate them"),
            "{w:?}"
        );
        assert!(w[2].contains("vg/x (1 GiB); activate them"), "{w:?}");
        // Load takes --accept-empty for these, not for a RAID one, one with
        // an external origin, or a list with either.
        let mut raid = l("vg", "r");
        raid.kind = "raid1".into();
        warn_inactive(&s, &[l("vg", "x"), raid], &a, &none);
        let mut ext = l("vg", "e");
        (ext.kind, ext.external) = ("thin".into(), true);
        warn_inactive(&s, &[ext], &a, &none);
        let r = s.restore_refused().unwrap();
        let accept: Vec<Option<&str>> = r.iter().map(|x| x.get_str("accept")).collect();
        let e = Some("--accept-empty");
        assert_eq!(accept, [e, e, e, None, None]);
        let dms = crate::json::parse(
            r#"[{"size_bytes": 1073741824, "dm": {"vg": "vg", "lv": "a"}, "raw_volume": {"why": "it wasn't active, so no backup of files has its ext4", "activated": true}},
                {"size_bytes": 1073741824, "dm": {"vg": "vg", "lv": "rev"}, "raw_volume": {"why": "a thin snapshot of vg/a", "activated": true}},
                {"size_bytes": 1073741824, "dm": {"vg": "vg", "lv": "o"}, "raw_volume": {"why": "it wasn't active, so no backup of files has its xfs", "activated": true}},
                {"size_bytes": 1073741824, "dm": {"vg": "vg", "lv": "b"}, "raw_volume": {"why": "the origin of thin snapshots"}}]"#,
        )
        .unwrap();
        warn_activated(&s, dms.as_array().unwrap(), &a);
        let each = "each is a raw volume, whose image the backup must hold at its path in storage.backup_sources, so it must be active when the backup is made too (lvchange -ay); a restore from a backup without it fails";
        assert_eq!(
            s.warnings()[5..],
            [
                format!(
                    "LVM: not active, so activated read-only for the dump and let go after it: vg/a (1 GiB): {each}"
                ),
                format!(
                    "LVM: activated by another dump, which still runs or didn't let them go: vg/o (1 GiB): {each}"
                ),
            ]
        );
    }

    /// The LVs with a filesystem nothing mounts, in one warning: not a raw
    /// volume, a layer of one, a classic snapshot, a volatile volume of
    /// Qubes, one of a group in raw volumes alone (a guest's, which may have
    /// the name of the host's), nor, with --only-disk, one of a group on none
    /// of those disks.  Where the dump isn't root, it has no group's
    /// metadata, and names them all the same, but none with --only-disk.
    #[test]
    fn unmounted_lvs_are_named() {
        let t = crate::testutil::Tree::new("qubes-unmounted-warn");
        let lvm = crate::json::parse(
            r#"{"volume_groups": [
              {"name": "vg", "id": "a guest's", "physical_volumes": [{"device": "dm-6"}]},
              {"name": "vg", "id": "vg", "physical_volumes": [{"device": "sda1"}]},
              {"name": "half", "id": "half", "physical_volumes": [{"device": "dm-6"}, {"device": "sda2"}]},
              {"name": "in", "id": "in", "physical_volumes": [{"device": "dm-6"}]}]}"#,
        )
        .unwrap();
        let dm = |vg: &str, lv: &str, more: &str| {
            crate::json::parse(&format!(
                r#"{{"size_bytes": 1073741824, "content": {{"type": "ext4"}}, "dm": {{"target": "lvm", "vg": "{vg}", "vg_uuid": "{vg}", "lv": "{lv}"{more}}}"#
            ))
            .unwrap()
        };
        let dms = [
            dm("vg", "ct", "}"),
            dm("vg", "old", r#"}, "slaves": ["dm-3"]"#),
            dm("far", "data", "}"),
            dm("half", "h", "}"),
            dm("vg", "old", r#", "lv_layer": "real"}, "name": "dm-3""#),
            dm("vg", "snap", r#", "lv_layer": "cow"}, "name": "dm-4""#),
            dm("vg", "snap", r#"}, "slaves": ["dm-3", "dm-4"]"#),
            dm(
                "vg",
                "raw",
                r#"}, "raw_volume": {"image": "x"}, "name": "dm-6""#,
            ),
            dm("vg", "vm-x-volatile", "}"),
            dm("in", "root", "}"),
        ];
        let all: Vec<&Value> = dms.iter().collect();
        let warned = |lvm: &Value, lvs: &[&Value], only: &[String]| {
            let runner = Box::new(crate::sys::FakeRunner::default());
            let s = Sys::new(t.root(), runner, true);
            warn_unmounted_lvs(&s, lvm, &dms, lvs, only, None, true);
            s.warnings()
        };
        let says = |names: &str| {
            [format!(
                "LVM: active, but mounted nowhere here: {names}: no backup of files has what is on them, and a restore makes them anew without it; mount what is this system's own, then dump and back up again; a guest's is backed up as an image if the guest is stopped and the volume isn't active (lvchange -an) when the dump is made, unless that dump says it left the volume alone (RAID, shared storage and others): back up such a one another way"
            )]
        };
        let sda = ["sda".to_string()];
        assert_eq!(warned(&lvm, &all[4..], &[]), Vec::<String>::new());
        let own = "vg/ct (1 GiB, ext4), vg/old (1 GiB, ext4)";
        let named = format!("{own}, far/data (1 GiB, ext4), half/h (1 GiB, ext4)");
        assert_eq!(warned(&lvm, &all, &[]), says(&named));
        assert_eq!(
            warned(&Value::Null, &all, &[]),
            says(&format!("{named}, in/root (1 GiB, ext4)"))
        );
        assert_eq!(
            warned(&lvm, &all, &sda),
            says(&format!("{own}, half/h (1 GiB, ext4)"))
        );
        assert!(warned(&Value::Null, &all, &sda).is_empty());
    }

    /// A dump with DMS, LVM, and in ZFS (its section) the labels of the pool
    /// tank, GUID 2, on the device `pool`.
    fn pool_dump(dms: &[Value], lvm: &Value, zfs: Value) -> Value {
        let p = |j: &str| crate::json::parse(j).unwrap();
        let mut zfs = zfs;
        let label =
            r#"[{"name": "tank", "pool_guid": "2", "state": 0, "member_devices": ["pool"]}]"#;
        zfs.put("pools_from_labels", p(label));
        let storage = Obj::new()
            .set("dm_devices", dms.to_vec())
            .set("lvm", lvm.clone())
            .set("zfs", zfs);
        Obj::new().set("storage", storage).build()
    }

    /// The warning W of the pool of `pool_dump`, on LV: that load refuses the
    /// dump, and to leave a guest's pool alone.
    fn says_pool(w: &str, lv: &str) {
        assert!(
            w.starts_with("ZFS: the ZFS pool tank (GUID 2) on pool"),
            "{w}"
        );
        for x in [
            " isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump",
            &format!("if a virtual machine uses {lv}, don't import the pool here"),
        ] {
            assert!(w.contains(x), "{x}: {w}");
        }
    }

    /// What nothing here has open, straight on an LV, is named with them; a
    /// device of a pool that isn't imported in the warning of that pool alone,
    /// which says that load refuses the dump.  Not a
    /// container that is open, a member of a running array, a PV of a group
    /// the dump has, a device of an imported pool, by its GUID (as text or
    /// a number) or its name (then `Here::stale_pool` of report/zfs.rs says
    /// it), or whose label has no pool, nor a mounted one with an old label;
    /// and no pool's where zpool or zfs fails.
    #[test]
    fn unopened_lvs_are_named() {
        let p = |j: &str| crate::json::parse(j).unwrap();
        let md = [p(r#"{"name": "md0"}"#)];
        let lvm = p(
            r#"{"volume_groups": [{"id": "in", "physical_volumes": [{"device": "sda1"}, {"device": "pv"}]}]}"#,
        );
        let zfs = |error: &str| {
            p(&format!(
                r#"{{"tools": {{"imported_pools": [{{"name": "rpool", "properties": {{"guid": "1"}}}}]{error}}}}}"#
            ))
        };
        // (zpool's guid may be read as a number.)
        let number =
            p(r#"{"tools": {"imported_pools": [{"name": "rpool", "properties": {"guid": 1}}]}}"#);
        let dms = [
            ("luks", "crypto_LUKS", ""),
            ("open", "crypto_LUKS", r#""holders": ["dm-9"],"#),
            ("half", "linux_raid_member", r#""holders": ["md127"],"#),
            ("run", "linux_raid_member", r#""holders": ["md0"],"#),
            ("lone", "LVM2_member", ""),
            ("pv", "LVM2_member", ""),
            ("pool", r#"zfs_member", "uuid": "2", "label": "tank"#, ""),
            ("own", r#"zfs_member", "uuid": "1", "label": "was"#, ""),
            ("old", r#"zfs_member", "uuid": "3", "label": "rpool"#, ""),
            ("cache", "zfs_member", ""),
            (
                "ext4",
                r#"zfs_member", "uuid": "4", "label": "gone"#,
                r#""mounted_at": ["/srv"],"#,
            ),
            ("log", "xfs_external_log", ""),
            ("swap", "swap", ""),
        ]
        .map(|(lv, content, more)| {
            p(&format!(
                r#"{{"name": "{lv}", "size_bytes": 1073741824, "content": {{"type": "{content}"}}, {more} "dm": {{"vg": "vg", "lv": "{lv}"}}}}"#
            ))
        });
        let names = |zfs: &Value| -> Vec<String> {
            let found = unopened(&dms, &md, &lvm, zfs, &[]);
            found.iter().map(|d| s(d, "name").unwrap()).collect()
        };
        assert_eq!(names(&zfs("")), ["luks", "half", "lone", "pool"]);
        assert_eq!(names(&number), ["luks", "half", "lone", "pool"]);
        assert_eq!(names(&zfs(r#", "error": "x""#)), ["luks", "half", "lone"]);
        let t = crate::testutil::Tree::new("qubes-unopened-warn");
        let runner = Box::new(crate::sys::FakeRunner::default());
        let sys = Sys::new(t.root(), runner, true);
        let found = unopened(&dms, &md, &lvm, &zfs(""), &[]);
        warn_unmounted_lvs(&sys, &lvm, &dms, &found, &[], None, false);
        let w = sys.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("LVM: active, but mounted nowhere here: vg/luks (1 GiB, crypto_LUKS), vg/half (1 GiB, linux_raid_member), vg/lone (1 GiB, LVM2_member): no backup of files has what is on them, and a restore makes them anew without it; "), "{w:?}");
        assert!(!w[0].contains("refuses"), "{w:?}");
        assert!(sys.restore_refused().is_none());
        crate::report::idle_pool_warnings(&sys, None, &pool_dump(&dms, &lvm, zfs("")));
        let w = sys.warnings();
        assert_eq!(w.len(), 2, "{w:?}");
        says_pool(&w[1], "vg/pool");
        // (load's refusal has no option that answers it.)
        let r = sys
            .restore_refused()
            .map(|r| crate::json::Value::from(r).compact());
        assert!(
            r.as_deref()
                .is_some_and(|r| r.starts_with(r#"[{"text":"ZFS: the ZFS pool tank "#)
                    && r.ends_with(r#","accept":null}]"#)),
            "{r:?}"
        );
        // Without a pool's: no word of a refusal.
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let found = unopened(&dms, &md, &lvm, &zfs(r#", "error": "x""#), &[]);
        warn_unmounted_lvs(&sys, &lvm, &dms, &found, &[], None, false);
        assert_eq!(sys.warnings().len(), 1, "{:?}", sys.warnings());
        assert!(sys.restore_refused().is_none());
    }

    /// With --only-disk, an LV of a volume group on none of those disks
    /// isn't named as one with what no backup has (load makes nothing of
    /// its group), but a pool that isn't imported with a device on it is
    /// said all the same: the dump has the LV and the pool's labels, and
    /// load refuses the dump for that pool.
    #[test]
    fn a_pool_on_a_left_out_group_is_said_with_only_disk() {
        let p = |j: &str| crate::json::parse(j).unwrap();
        let lvm =
            p(r#"{"volume_groups": [{"id": "kept", "physical_volumes": [{"device": "sda1"}]}]}"#);
        let dms = [
            ("pool", r#"zfs_member", "uuid": "2", "label": "tank"#),
            ("luks", "crypto_LUKS"),
        ]
        .map(|(lv, content)| {
            p(&format!(
                r#"{{"name": "{lv}", "size_bytes": 1073741824, "content": {{"type": "{content}"}}, "dm": {{"vg": "out", "lv": "{lv}", "vg_uuid": "gone"}}}}"#
            ))
        });
        let all: Vec<&Value> = dms.iter().collect();
        let t = crate::testutil::Tree::new("qubes-only-pool");
        let v = pool_dump(&dms, &lvm, p(r#"{"tools": {"imported_pools": []}}"#));
        let warned = |only: &[String]| {
            let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
            warn_unmounted_lvs(&sys, &lvm, &dms, &all, only, None, false);
            crate::report::idle_pool_warnings(&sys, None, &v);
            (sys.warnings(), sys.restore_refused().is_some())
        };
        let (w, refused) = warned(&["sda".to_string()]);
        assert_eq!(w.len(), 1, "{w:?}");
        says_pool(&w[0], "out/pool");
        assert!(refused);
        let (w, refused) = warned(&[]);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(
            w[0].starts_with(
                "LVM: active, but mounted nowhere here: out/luks (1 GiB, crypto_LUKS): "
            ),
            "{w:?}"
        );
        says_pool(&w[1], "out/pool");
        assert!(refused);
    }

    /// What a guest activated while the dump ran (`TAKEN`), which the dump
    /// never read, is named with them whatever it holds, as 18492c79's own
    /// warning named it: also a PV of a group the dump has, an XFS's
    /// external log, a cache device's, a type no raw mark was given.  Not
    /// swap or a filesystem (`warn_unmounted`'s), a raw volume, one in use
    /// here, a mounted one, a device of an imported pool, nor one that was
    /// left for another reason or not at all.
    #[test]
    fn what_a_guest_took_is_named_whatever_it_holds() {
        let taken = [
            "luks", "pv", "log", "cache", "ntfs", "own", "ct", "swap", "raw", "open", "iso",
        ]
        .map(|n| format!("vg/{n}"));
        let lvs = taken.each_ref().map(|n| (&n[..], "-wi-------", false));
        let (t, lvm) = state_sys("qubes-taken-9", &lvs, &[]);
        let mut after = "signals held";
        for n in &taken {
            let then = (after.to_string(), n.clone(), true, false);
            lvm.meanwhile.borrow_mut().push(then);
            after = LOOK;
        }
        let s = next_sys(&t, &lvm, None);
        let mut act = activate_inactive(&s, &[], None, false);
        assert_eq!((act.names().len(), act.taken().len()), (0, taken.len()));
        act.left.insert("vg/raid".into(), "R".into());
        assert_eq!(act.taken().len(), taken.len());
        let p = |j: &str| crate::json::parse(j).unwrap();
        let group = p(
            r#"{"volume_groups": [{"id": "in", "physical_volumes": [{"device": "pv"}, {"device": "raid"}, {"device": "up"}]}]}"#,
        );
        let zfs =
            p(r#"{"tools": {"imported_pools": [{"name": "rpool", "properties": {"guid": "1"}}]}}"#);
        let dms = [
            ("luks", "crypto_LUKS", ""),
            ("pv", "LVM2_member", ""),
            ("log", "xfs_external_log", ""),
            ("cache", "zfs_member", ""),
            ("ntfs", "ntfs", ""),
            ("own", r#"zfs_member", "uuid": "1", "label": "rpool"#, ""),
            ("ct", "ext4", ""),
            ("swap", "swap", ""),
            ("raw", "iso9660", r#""raw_volume": {"image": "x"},"#),
            ("open", "LVM2_member", r#""holders": ["dm-9"],"#),
            ("iso", "iso9660", r#""mounted_at": ["/mnt"],"#),
            ("raid", "LVM2_member", ""),
            ("up", "LVM2_member", ""),
        ]
        .map(|(lv, content, more)| {
            p(&format!(
                r#"{{"name": "{lv}", "size_bytes": 1073741824, "content": {{"type": "{content}"}}, {more} "dm": {{"vg": "vg", "lv": "{lv}"}}}}"#
            ))
        });
        let found = unopened(&dms, &[], &group, &zfs, &act.taken());
        let names: Vec<&str> = found.iter().filter_map(|d| d.get_str("name")).collect();
        assert_eq!(names, ["luks", "pv", "log", "cache", "ntfs"]);
        // Without TAKEN, the container alone.
        let found = unopened(&dms, &[], &group, &zfs, &[]);
        let names: Vec<&str> = found.iter().filter_map(|d| d.get_str("name")).collect();
        assert_eq!(names, ["luks"]);
        // One warning; a cache device's is no pool's for load to refuse.
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let found = unopened(&dms, &[], &group, &zfs, &act.taken());
        warn_unmounted_lvs(&sys, &group, &dms, &found, &[], None, false);
        let w = sys.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("LVM: active, but mounted nowhere here: vg/luks (1 GiB, crypto_LUKS), vg/pv (1 GiB, LVM2_member), vg/log (1 GiB, xfs_external_log), vg/cache (1 GiB, zfs_member), vg/ntfs (1 GiB, ntfs): "), "{w:?}");
        assert!(sys.restore_refused().is_none());
    }

    /// What the dump activated is raw whatever it holds, but swap; an active
    /// LV's unmounted filesystem isn't; `unmark` takes ABRoot's back.
    #[test]
    fn activated_are_raw() {
        let lvm = crate::json::parse(
            r#"{"volume_groups": [{"name": "vg", "logical_volumes": [
              {"name": "ct", "status": ["VISIBLE"], "segments": [{"type": "thin", "thin_pool": "p"}]},
              {"name": "lin", "status": ["VISIBLE"], "segments": [{"type": "striped"}]},
              {"name": "sw", "status": ["VISIBLE"], "segments": [{"type": "striped"}]},
              {"name": "up", "status": ["VISIBLE"], "segments": [{"type": "striped"}]},
              {"name": "pv", "status": ["VISIBLE"], "flags": ["ACTIVATION_SKIP"], "segments": [{"type": "striped"}]}
            ]}]}"#,
        )
        .unwrap();
        let dm = |n: &str, lv: &str, ty: &str| {
            format!(
                r#"{{"name": "{n}", "dm": {{"target": "lvm", "vg": "vg", "lv": "{lv}"}}, "content": {{"type": "{ty}"}}, "mounted_at": []}}"#
            )
        };
        let mut dms = crate::json::parse(&format!(
            "[{}, {}, {}, {}, {}]",
            dm("dm-0", "ct", "ext4"),
            dm("dm-1", "lin", "xfs"),
            dm("dm-2", "sw", "swap"),
            dm("dm-3", "up", "ext4"),
            dm("dm-4", "pv", "LVM2_member")
        ))
        .unwrap();
        let act: Vec<String> = ["vg/ct", "vg/lin", "vg/sw", "vg/pv"]
            .map(String::from)
            .to_vec();
        let Value::Arr(a) = &mut dms else {
            unreachable!()
        };
        let mut src = raw_volumes(a, &lvm, None, &act, &[]);
        assert_eq!(
            a[0].get("raw_volume").map(Value::compact).as_deref(),
            Some(
                r#"{"image":"/.bko-holt/raw/vg/ct.img","why":"it wasn't active, so no backup of files has its ext4","activated":true}"#
            )
        );
        let raw: Vec<bool> = a.iter().map(|d| d.get("raw_volume").is_some()).collect();
        assert_eq!(raw, vec![true, true, false, false, true]);
        let note = |i: usize| s(&src[i], "note").unwrap();
        assert!(note(0).contains("(dump activated it, read-only, to read it): `lvchange -ay` it first; load writes it back to vg/ct"), "{}", note(0));
        assert!(note(2).contains("it has activation skip: `lvchange -ay -K` it first"));
        unmark(a, &mut src, &["dm-1".into(), "dm-3".into()]);
        assert!(a[1].get("raw_volume").is_none() && a[0].get("raw_volume").is_some());
        assert_eq!(src.len(), 2);
        // `activated` is there only where it's true.
        let mut one = crate::json::parse(&format!("[{}]", dm("dm-9", "up", "bogus"))).unwrap();
        let Value::Arr(one) = &mut one else {
            unreachable!()
        };
        raw_volumes(one, &lvm, None, &act, &[]);
        assert!(one[0].at(&["raw_volume", "why"]).is_some());
        assert!(one[0].at(&["raw_volume", "activated"]).is_none());
    }

    /// immutable-1: a thin origin or snapshot that something load makes
    /// again uses (a holder: a LUKS mapping, open with or without its
    /// filesystem mounted, an md array, an LV of a group on it; or a member
    /// the kernel lists of a mounted btrfs or bcachefs) is no raw volume.
    /// One nothing uses stays raw: a btrfs member whose filesystem nothing
    /// mounts, and a thin snapshot of a mounted btrfs, which has its UUID
    /// but isn't one of its devices.  So does one under a holder load
    /// doesn't make (audit b1 review): a kpartx partition mapping on a disk
    /// image, dm-integrity, a plain dm-crypt, bcache; were it no raw volume,
    /// load would make it empty and lose what is on it.
    #[test]
    fn in_use_under_a_stack_is_no_raw_volume() {
        let mut lvs = String::new();
        for i in 1..=9 {
            lvs += &format!(
                r#"{{"name": "o{i}", "status": ["VISIBLE"], "segments": [{{"type": "thin", "thin_pool": "p"}}]}},
                   {{"name": "s{i}", "status": ["VISIBLE"], "segments": [{{"type": "thin", "thin_pool": "p", "origin": "o{i}"}}]}},"#
            );
        }
        let lvm = crate::json::parse(&format!(
            r#"{{"volume_groups": [{{"name": "vg", "logical_volumes": [{}]}}]}}"#,
            lvs.trim_end_matches(',')
        ))
        .unwrap();
        let dm = |n: &str, lv: &str, content: &str, holders: &str| {
            format!(
                r#"{{"name": "{n}", "holders": [{holders}], "dm": {{"target": "lvm", "vg": "vg", "lv": "{lv}"}}, "content": {content}, "mounted_at": []}}"#
            )
        };
        let above = |n: &str, dm: &str| {
            format!(
                r#"{{"name": "{n}", "holders": [], "dm": {dm}, "content": null, "mounted_at": []}}"#
            )
        };
        let luks = r#"{"type": "crypto_LUKS", "uuid": "9b0e5c11-0000-4000-8000-0000000000da"}"#;
        let fs = |t: &str, u: &str| format!(r#"{{"type": "{t}", "uuid": "{u}"}}"#);
        let gpt = r#"null, "partition_table": {"type": "gpt"}"#;
        let list = [
            // A LUKS container open on the origin: its snapshot is idle.
            dm("dm-0", "o1", luks, r#""dm-20""#),
            dm("dm-1", "s1", luks, ""),
            // A btrfs mounted through vda1 and the origin: the snapshot
            // has its UUID, but isn't a device of it.
            dm("dm-2", "o2", &fs("btrfs", "b1"), ""),
            dm("dm-3", "s2", &fs("btrfs", "b1"), ""),
            // A btrfs nothing mounts.
            dm("dm-4", "o3", &fs("btrfs", "b2"), ""),
            // An md array on the snapshot.
            dm("dm-5", "s3", r#"{"type": "linux_raid_member"}"#, r#""md1""#),
            dm("dm-6", "o4", &fs("ext4", "e"), ""),
            dm("dm-7", "s4", &fs("ext4", "e"), ""),
            // A bcachefs whose other member is mounted.
            dm("dm-8", "o5", &fs("bcachefs", "c1"), ""),
            dm("dm-9", "s5", &fs("bcachefs", "c1"), ""),
            // A disk image with kpartx's mapping of its partition 2.
            dm("dm-10", "o6", gpt, r#""dm-21""#),
            // dm-integrity, a plain dm-crypt and bcache on origins.
            dm("dm-11", "o7", r#"{"type": "DM_integrity"}"#, r#""dm-22""#),
            dm("dm-12", "o8", "null", r#""dm-23""#),
            dm("dm-13", "o9", r#"{"type": "bcache"}"#, r#""bcache0""#),
            // An LV of group g2, which lies on the snapshot.
            dm("dm-14", "s9", r#"{"type": "LVM2_member"}"#, r#""dm-24""#),
            above(
                "dm-20",
                r#"{"target": "crypt", "crypt_type": "LUKS2", "dm_name": "data"}"#,
            ),
            above("dm-21", r#"{"target": "partition", "dm_name": "vg-o6p2"}"#),
            above("dm-22", r#"{"target": "integrity", "dm_name": "int"}"#),
            above(
                "dm-23",
                r#"{"target": "crypt", "crypt_type": "PLAIN", "dm_name": "pl"}"#,
            ),
            above("dm-24", r#"{"target": "lvm", "vg": "g2", "lv": "inner"}"#),
        ];
        let mut dms = crate::json::parse(&format!("[{}]", list.join(", "))).unwrap();
        let md = crate::json::parse(r#"[{"name": "md1", "md": {"level": "raid1"}}]"#).unwrap();
        let t = crate::testutil::Tree::new("qubes-in-use");
        t.file("/sys/fs/btrfs/b1/devices/vda1", "")
            .file("/sys/fs/btrfs/b1/devices/dm-2", "")
            .symlink(
                "/sys/fs/bcachefs/c1/dev-0/block",
                "../../../../devices/virtual/block/dm-8",
            )
            .symlink(
                "/sys/fs/bcachefs/c1/dev-1/block",
                "../../../../devices/pci0000:00/0000:00:05.0/virtio2/block/vdb",
            );
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let Value::Arr(a) = &mut dms else {
            unreachable!()
        };
        assert_eq!(mounted_fs_members(&sys, a), ["dm-2", "dm-8"]);
        let Value::Arr(md) = &md else { unreachable!() };
        let in_use = stacked_in_use(&sys, a, md);
        assert_eq!(in_use, ["dm-2", "dm-8", "dm-0", "dm-5", "dm-14"]);
        let src = raw_volumes(a, &lvm, None, &[], &in_use);
        let raw: Vec<&str> = a
            .iter()
            .filter(|d| d.get("raw_volume").is_some())
            .filter_map(|d| d.at(&["dm", "lv"]).and_then(Value::as_str))
            .collect();
        assert_eq!(
            raw,
            ["s1", "s2", "o3", "o4", "s4", "s5", "o6", "o7", "o8", "o9"],
            "{a:?}"
        );
        assert_eq!(
            a[1].at(&["raw_volume", "why"]).and_then(Value::as_str),
            Some("a thin snapshot of vg/o1")
        );
        assert_eq!(
            a[10].at(&["raw_volume", "why"]).and_then(Value::as_str),
            Some("the origin of thin snapshots")
        );
        assert_eq!(src.len(), 10);
        assert!(
            src.iter()
                .all(|x| s(x, "device").as_deref() != Some("dm-0"))
        );
        // Without the holders and the members, as before: all raw.
        let mut again = dms.clone();
        let Value::Arr(b) = &mut again else {
            unreachable!()
        };
        for d in b.iter_mut() {
            if let Value::Obj(o) = d {
                o.retain(|(k, _)| k != "raw_volume" && k != "holders");
            }
        }
        raw_volumes(b, &lvm, None, &[], &[]);
        assert!(
            b.iter()
                .filter(
                    |d| d.at(&["dm", "target"]).and_then(Value::as_str) == Some("lvm")
                        && d.at(&["dm", "vg"]).and_then(Value::as_str) == Some("vg")
                )
                .all(|d| d.get("raw_volume").is_some())
        );
    }

    #[test]
    fn dmsetup_status() {
        assert_eq!(
            parse_pool_status(
                "0 72302592 thin-pool 3 228/9216 3800/564800 - rw discard_passdown queue_if_no_space - 1024"
            ),
            Some(((228, 9216), (3800, 564_800)))
        );
        assert_eq!(
            parse_thin_status("0 41943040 thin 2097152 41943039"),
            Some(2_097_152)
        );
        assert_eq!(parse_thin_status("0 41943040 thin Fail"), None);
        assert_eq!(parse_pool_status("0 8 linear"), None);
    }

    /// `dmsetup status` runs only when there is a thin or thin-pool LV,
    /// once for them all (ext-audit 014).
    #[test]
    fn thin_usage_runs_dmsetup_once_or_never() {
        use crate::sys::FakeRunner;
        let lv = |name: &str, id: &str, ty: &str| {
            crate::json::parse(&format!(
                r#"{{"name":"{name}","id":"{id}","segments":[{{"type":"{ty}","chunk_size":128}}]}}"#
            ))
            .unwrap()
        };
        let dm = |name: &str, id: &str, layer: Option<&str>| {
            let layer = layer.map_or("null".to_string(), |l| format!("\"{l}\""));
            crate::json::parse(&format!(
                r#"{{"dm":{{"dm_name":"{name}","lv_uuid":"{id}","lv_layer":{layer}}}}}"#
            ))
            .unwrap()
        };
        let lvm = |lvs: Vec<Value>| {
            Obj::new()
                .set(
                    "volume_groups",
                    vec![Obj::new().set("logical_volumes", lvs).build()],
                )
                .build()
        };
        let bulk = "vg-pool-tpool: 0 2048 thin-pool 1 10/100 20/200 - rw - 1024\n\
                    vg-pool: 0 2048 linear\n\
                    vg-thin1: 0 1024 thin 300 1023\n\
                    luks-1234: 0 4096 crypt\n";
        // A plain LV (and a pool's dm layer with no pool LV): no dmsetup.
        let r = FakeRunner::default().with("dmsetup status", bulk);
        let calls = r.calls.clone();
        let sys = Sys::new("/nonexistent", Box::new(r), true);
        let mut v = lvm(vec![lv("root", "R", "linear")]);
        thin_usage(
            &sys,
            &mut v,
            &[
                dm("vg-root", "R", None),
                dm("vg-pool-tpool", "P", Some("tpool")),
            ],
        );
        assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
        assert!(
            v.at(&["volume_groups", "0", "logical_volumes", "0", "mapped_bytes"])
                .is_none()
        );
        // A pool and a thin LV: one bare dmsetup status, nothing per name.
        let r = FakeRunner::default().with("dmsetup status", bulk);
        let calls = r.calls.clone();
        let sys = Sys::new("/nonexistent", Box::new(r), true);
        let mut v = lvm(vec![lv("pool", "P", "thin-pool"), lv("thin1", "T", "thin")]);
        let dms = [
            dm("vg-pool-tpool", "P", Some("tpool")),
            dm("vg-thin1", "T", None),
        ];
        thin_usage(&sys, &mut v, &dms);
        assert_eq!(*calls.borrow(), vec!["dmsetup status"]);
        let at = |i: &str, k: &str| {
            v.at(&["volume_groups", "0", "logical_volumes", i, k])
                .and_then(Value::as_u64)
        };
        assert_eq!(at("0", "data_used_bytes"), Some(20 * 128 * 512));
        assert_eq!(at("0", "metadata_used_bytes"), Some(10 * 4096));
        assert_eq!(at("1", "mapped_bytes"), Some(300 * 512));
    }

    /// Bare `dmsetup status`: split at `": "`, the first line of a name kept.
    #[test]
    fn all_status_lines() {
        let m = parse_all_status(
            "a:b: 0 8 linear\nvg-thin: 0 8 thin 4 7\nvg-thin: 8 8 thin 9 7\nNo devices found\n",
        );
        assert_eq!(m.get("a:b").map(String::as_str), Some("0 8 linear"));
        assert_eq!(m.get("vg-thin").map(String::as_str), Some("0 8 thin 4 7"));
        assert_eq!(m.len(), 2);
    }
}
