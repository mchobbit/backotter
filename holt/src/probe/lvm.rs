//! LVM2 physical volumes: the PV label and header, and the volume group's
//! metadata text from the PV's metadata area, parsed into JSON.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, le32, le64, sub};
use crate::json::{Obj, Value};
pub use crate::lvmtext::{parse_config, vg_summary};

const LABEL_ID: &[u8] = b"LABELONE";
const LVM2_TYPE: &[u8] = b"LVM2 001";
const MDA_MAGIC: &[u8] = b" LVM2 x[5A%r0N*>";
const MDA_HEADER_SIZE: u64 = 512;
/// The longest metadata text read: a damaged size must not ask for more.
const MAX_METADATA: u64 = 16 << 20;

/// What `metadata_error` says of a PV with nothing wrong: one in no volume
/// group, and one whose group keeps its metadata on other PVs.
const EMPTY: &str = "metadata area is empty (PV not in a volume group)";
const IGNORED: &str = "metadata area is ignored";

/// An LVM UUID (32 characters) in LVM's 6-4-4-4-4-4-6 grouping; any other
/// text as it is.
pub fn format_uuid(raw: &str) -> String {
    // autorewritten
    if raw.len() != 32 || !raw.is_ascii() {
        return raw.to_string();
    }
    let mut rest = raw;
    let groups = [6, 4, 4, 4, 4, 4, 6].map(|len| {
        let (group, after) = rest.split_at(len);
        rest = after;
        group
    });
    groups.join("-")
}

/// What `thin_pool_own` asks of a device-mapper device of an LVM LV: its
/// layer (`lv_layer`, what follows the VG's and the LV's UUID in its dm
/// UUID: tdata, tmeta, tpool, pool, real, cow, cdata...), its volume group
/// (its UUID or its name, one spelling for every device a caller gives),
/// and its holders' kernel names.
pub(crate) struct LvDev<'a> {
    pub layer: Option<&'a str>,
    pub vg: Option<&'a str>,
    pub holders: Vec<&'a str>,
}

impl LvDev<'_> {
    /// Whether the layer alone says that this is a thin pool's own.
    fn has_pool_layer(&self) -> bool {
        matches!(self.layer, Some("tdata" | "tmeta" | "tpool" | "pool"))
    }
}

/// Whether device NAME is one of a thin pool's own devices: its data and
/// metadata LVs (`_tdata`, `_tmeta`), its `-tpool`, the visible pool LV
/// (by their layer), or an LV of the pool's volume group that only they
/// hold, and so on down: a raid1's images and metadata LVs under a pool
/// LV that is raid1 (`_rimage_N`, `_rmeta_N`), a mirror's (`_mimage_N`,
/// `_mlog`), a cache's (`_corig`, the cache pool's `_cdata` and `_cmeta`).
/// lvm2 gives those no layer of their own (its `build_dm_uuid` leaves the
/// raid and mirror images unmarked), and an image holds a copy of the
/// pool's data, so it shows the superblock of the thin LV written first
/// into the pool too (audit D2, raid1 thin pools).  DEV gives what a
/// device is, None for one that is no LVM LV's (a partition, a crypt
/// mapping, an md array, one the caller doesn't know).  A device without
/// holders, or with one that isn't the pool's, is no pool's own: the LVs
/// on the pool (its thin LVs) and an LV of another volume group.
pub(crate) fn thin_pool_own<'a>(name: &str, dev: &dyn Fn(&str) -> Option<LvDev<'a>>) -> bool {
    // autorewritten
    // lvm2 stacks a few layers at most (a cache pool's raid1 data under a
    // cached pool's data); deeper is a loop in a damaged dump.
    const MAX_DEPTH: u32 = 8;

    fn own<'a>(d: &LvDev<'a>, dev: &dyn Fn(&str) -> Option<LvDev<'a>>, depth: u32) -> bool {
        let held_by_own = |holder: &&str| {
            dev(holder).is_some_and(|h| h.vg == d.vg && own(&h, dev, depth.saturating_add(1)))
        };
        d.has_pool_layer()
            || (depth < MAX_DEPTH
                && d.vg.is_some()
                && !d.holders.is_empty()
                && d.holders.iter().all(held_by_own))
    }
    dev(name).is_some_and(|d| own(&d, dev, 0))
}

/// `thin_pool_own` of device D of a dump (an entry of storage's device
/// lists); FIND gives the dump's device by its name.  By D's layer alone
/// where it has no name.
pub(crate) fn thin_pool_own_in<'a>(d: &'a Value, find: &dyn Fn(&str) -> Option<&'a Value>) -> bool {
    // autorewritten
    /// X as an LVM LV's device: one with a layer or of dm's target "lvm".
    fn view(x: &Value) -> Option<LvDev<'_>> {
        // autorewritten
        let dm = x.get("dm")?;
        let layer = dm.get_str("lv_layer");
        if layer.is_none() && dm.get_str("target") != Some("lvm") {
            return None;
        }
        let vg = dm.get("vg_uuid").or_else(|| dm.get("vg"));
        let holders = x.arr_at(&["holders"]).iter();
        Some(LvDev {
            layer,
            vg: vg.and_then(Value::as_str),
            holders: holders.filter_map(Value::as_str).collect(),
        })
    }
    let Some(name) = d.get_str("name") else {
        return view(d).is_some_and(|x| x.has_pool_layer());
    };
    thin_pool_own(name, &|n| {
        let x = if n == name { Some(d) } else { find(n) };
        x.and_then(view)
    })
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autoreviewed: original kept
    let head = src.read_exact_at(0, 2048)?;
    let (sector, label) = (0..4)
        .map(|s| (s, sub(&head, s * 512, 512)))
        .find(|(_, l)| sub(l, 0, 8) == LABEL_ID)?;
    if sub(label, 24, 8) != LVM2_TYPE {
        return None;
    }
    let ph_off = le32(label, 20) as usize;
    let ph = sub(
        &head,
        sector * 512 + ph_off,
        2048 - (sector * 512 + ph_off).min(2048),
    );
    let pv_uuid = crate::bytes::cstr(sub(ph, 0, 32));
    let dev_size = le64(ph, 32);
    // Two lists of (offset, size), each ended by a zero entry: data areas,
    // then metadata areas.
    let mut o = 40;
    let mut lists: [Vec<(u64, u64)>; 2] = [vec![], vec![]];
    for list in &mut lists {
        while o + 16 <= ph.len() {
            let (off, size) = (le64(ph, o), le64(ph, o + 8));
            o += 16;
            if off == 0 && size == 0 {
                break;
            }
            list.push((off, size));
            if list.len() > 8 {
                break;
            }
        }
    }
    let [data_areas, mdas] = lists;
    let mut d = Obj::new()
        .set("label_sector", sector)
        .set("device_size", dev_size)
        .set("data_area_offset", data_areas.first().map(|a| a.0))
        .set(
            "metadata_areas",
            mdas.iter()
                .map(|(o, s)| Obj::new().set("offset", *o).set("size", *s).build())
                .collect::<Vec<_>>(),
        );
    let mut extra = None;
    let mut unread = false;
    for &(off, size) in &mdas {
        let vg = read_metadata(src, off, size)
            .and_then(|text| parse_config(&text))
            .and_then(|cfg| {
                vg_summary(&cfg).ok_or_else(|| "no volume group in the metadata text".into())
            });
        match vg {
            Ok(vg) => {
                d.put("vg_name", vg.get("name").cloned().unwrap_or(Value::Null));
                d.put("vg_uuid", vg.get("id").cloned().unwrap_or(Value::Null));
                extra = Some(vg);
                break;
            }
            // An area that can't be read stays said after an empty or
            // ignored one.
            Err(e) => {
                let normal = e == EMPTY || e == IGNORED;
                if !(normal && unread) {
                    d.put("metadata_error", e);
                }
                unread |= !normal;
            }
        }
    }
    if mdas.is_empty() {
        d.put("vg_name", Value::Null);
    }
    Some(Content {
        kind: "LVM2_member".into(),
        usage: "raid",
        uuid: Some(format_uuid(&pv_uuid)),
        label: None,
        version: Some("LVM2 001".into()),
        details: d,
        extra,
    })
}

/// The current metadata text from the metadata area at OFF, which the PV
/// header says is SIZE bytes long (0: it doesn't say).
fn read_metadata(src: &dyn ByteSource, off: u64, size: u64) -> Result<String, String> {
    // autorewritten
    let header = src
        .read_exact_at(off, MDA_HEADER_SIZE as usize)
        .ok_or("metadata area unreadable")?;
    if sub(&header, 4, 16) != MDA_MAGIC {
        return Err("no metadata area header".into());
    }
    let area_size = le64(&header, 32);
    let (text_at, text_size) = (le64(&header, 40), le64(&header, 48));
    let ignored = le32(&header, 60) & 1 != 0;
    if text_at == 0 || text_size == 0 {
        return Err(EMPTY.into());
    }
    if ignored {
        return Err(IGNORED.into());
    }
    let in_range = text_size <= MAX_METADATA
        && (size == 0 || area_size <= size)
        && (MDA_HEADER_SIZE..area_size).contains(&text_at)
        // Every offset below is within the area.
        && off.checked_add(area_size).is_some();
    if !in_range {
        return Err("metadata location out of range".into());
    }
    let first = text_size.min(area_size - text_at);
    let mut text = src.read_at(off + text_at, first as usize);
    if first < text_size {
        // The area is a ring buffer after its header: wrap around.
        text.extend(src.read_at(off + MDA_HEADER_SIZE, (text_size - first) as usize));
    }
    if text.len() as u64 != text_size {
        return Err("metadata text truncated".into());
    }
    Ok(crate::bytes::cstr(&text))
}

/// The PVs among DEVS (a dump's devices) whose metadata couldn't be read,
/// each with why, where none of VGS (`storage.lvm.volume_groups`) has the PV:
/// their volume groups aren't in the dump.  Each PV once, though an LV's
/// hidden layers can show its label too.  Not one in a raw volume or raw
/// partition, which comes back byte for byte, nor what a thin pool's own
/// devices show (`thin_pool_own`: the images of a raid1 pool's data too): a
/// thin LV's label, or a removed one's.
pub fn unread_pvs<'a>(
    devs: impl IntoIterator<Item = &'a Value>,
    vgs: &[Value],
) -> Vec<(&'a Value, &'a str)> {
    // autorewritten
    // The hidden layers last: the LV itself is the one to say.
    let mut devs: Vec<&Value> = devs.into_iter().collect();
    devs.sort_by_key(|d| d.at(&["dm", "lv_layer"]).is_some());
    let named = |name: &str| {
        devs.iter()
            .copied()
            .find(|d| d.get_str("name") == Some(name))
    };
    let mut seen: Vec<&str> = vgs
        .iter()
        .filter_map(|vg| vg.get_arr("physical_volumes"))
        .flatten()
        .filter_map(|pv| pv.get_str("id"))
        .collect();
    let mut unread = Vec::new();
    for &d in &devs {
        let content = |key: &str| d.str_at(&["content", key]);
        let Some(why) = content("metadata_error") else {
            continue;
        };
        if why == EMPTY
            || why == IGNORED
            || content("type") != Some("LVM2_member")
            // A second area may have read well.
            || content("vg_name").is_some()
            || thin_pool_own_in(d, &named)
        {
            continue;
        }
        // A raw one is seen too: what shows its label again isn't said either.
        let uuid = content("uuid");
        let again = uuid.is_some_and(|uuid| seen.contains(&uuid));
        seen.extend(uuid);
        let raw = ["raw_volume", "raw_partition"]
            .iter()
            .any(|key| d.get(key).is_some_and(|image| !image.is_null()));
        if !again && !raw {
            unread.push((d, why));
        }
    }
    unread
}

// --- LVM's configuration syntax ---------------------------------------------

#[cfg(test)]
pub mod sample {
    pub use crate::lvmtext::sample::*;

    /// A PV with label in sector 1, one metadata area at 4096 (size 1 MiB)
    /// holding METADATA at `text_at` within the area (wrapping if needed).
    pub fn pv(text_at: u64, area_size: u64) -> Vec<u8> {
        pv_with(text_at, area_size, METADATA)
    }

    /// METADATA, of one physical volume, with as many of its 4 MiB extents as
    /// a partition of SECTORS has room for.
    pub fn fitted(metadata: &str, sectors: u64) -> String {
        let (head, tail) = metadata.split_once("pe_count = ").unwrap();
        let rest = tail.trim_start_matches(|c: char| c.is_ascii_digit());
        format!("{head}pe_count = {}{rest}", (sectors - 2048) / 8192)
    }

    /// As `pv`, with `metadata` in place of METADATA.
    pub fn pv_with(text_at: u64, area_size: u64, metadata: &str) -> Vec<u8> {
        // autoreviewed: original kept
        let mut img = vec![0u8; 4 << 20];
        let l = &mut img[512..1024];
        l[0..8].copy_from_slice(b"LABELONE");
        l[8..16].copy_from_slice(&1u64.to_le_bytes());
        l[20..24].copy_from_slice(&32u32.to_le_bytes());
        l[24..32].copy_from_slice(b"LVM2 001");
        let ph = &mut l[32..];
        ph[0..32].copy_from_slice(b"Hc7n2maaaabbbbccccddddeeeeffffff");
        ph[32..40].copy_from_slice(&(4u64 << 20).to_le_bytes());
        ph[40..48].copy_from_slice(&(1u64 << 20).to_le_bytes()); // data area
        // (terminator at 56..72 left zero), then the metadata area:
        ph[72..80].copy_from_slice(&4096u64.to_le_bytes());
        ph[80..88].copy_from_slice(&area_size.to_le_bytes());
        let text = metadata.as_bytes();
        let h = &mut img[4096..4096 + 512];
        h[4..20].copy_from_slice(b" LVM2 x[5A%r0N*>");
        h[20..24].copy_from_slice(&1u32.to_le_bytes());
        h[24..32].copy_from_slice(&4096u64.to_le_bytes());
        h[32..40].copy_from_slice(&area_size.to_le_bytes());
        h[40..48].copy_from_slice(&text_at.to_le_bytes());
        h[48..56].copy_from_slice(&(text.len() as u64).to_le_bytes());
        let first = (text.len() as u64).min(area_size - text_at) as usize;
        let start = 4096 + text_at as usize;
        img[start..start + first].copy_from_slice(&text[..first]);
        if first < text.len() {
            img[4096 + 512..4096 + 512 + text.len() - first].copy_from_slice(&text[first..]);
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::sample::*;
    use super::*;
    use crate::bytes::MemSource;

    #[test]
    fn uuid_grouping() {
        assert_eq!(
            format_uuid("Hc7n2maaaabbbbccccddddeeeeffffff"),
            "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff"
        );
        assert_eq!(format_uuid("short"), "short");
    }

    /// audit D2: a thin pool's own devices by their layers, and the
    /// sub-LVs only they hold, which lvm2 marks with no layer: a raid1's
    /// (`lvcreate --type raid1` under the pool's _tdata and _tmeta), a
    /// mirror's (images and its log), a cache's (the origin, the cache
    /// pool's data and metadata, a raid1 under that data).  Not the thin
    /// LVs on the pool, an LV of another VG under the pool's (a PV on an
    /// LV), nor an LV an LV of the pool's and another hold; a dump without
    /// holders gives the layers alone.
    #[test]
    fn thin_pool_own_sub_lvs() {
        // autoreviewed: original kept
        // (name, layer, vg, holders)
        let devs: &[(&str, Option<&str>, &str, &[&str])] = &[
            ("tmeta", Some("tmeta"), "g", &["tpool"]),
            ("tdata", Some("tdata"), "g", &["tpool"]),
            ("tpool", Some("tpool"), "g", &["pool", "thin"]),
            ("pool", Some("pool"), "g", &[]),
            ("thin", None, "g", &[]),
            ("tdata_rimage_0", None, "g", &["tdata"]),
            ("tdata_rmeta_0", None, "g", &["tdata"]),
            ("tmeta_rimage_1", None, "g", &["tmeta"]),
            ("tdata_mimage_0", None, "g", &["tdata"]),
            ("tdata_mlog", None, "g", &["tdata"]),
            ("tdata_mlog_mimage_0", None, "g", &["tdata_mlog"]),
            ("tdata_corig", Some("real"), "g", &["tdata"]),
            ("cache_cdata", Some("cdata"), "g", &["tdata"]),
            ("cache_cmeta", Some("cmeta"), "g", &["tdata"]),
            ("cache_cdata_rimage_0", None, "g", &["cache_cdata"]),
            ("outer-pv", None, "o", &["tdata"]),
            ("shared", None, "g", &["tdata", "thin"]),
            ("r1", None, "g", &[]),
            ("r1_rimage_0", None, "g", &["r1"]),
            ("loop_a", None, "g", &["loop_b"]),
            ("loop_b", None, "g", &["loop_a"]),
        ];
        let dev = |n: &str| {
            devs.iter()
                .find(|d| d.0 == n)
                .map(|&(_, layer, vg, holders)| LvDev {
                    layer,
                    vg: Some(vg),
                    holders: holders.to_vec(),
                })
        };
        for (n, want) in [
            ("tmeta", true),
            ("tdata", true),
            ("tpool", true),
            ("pool", true),
            ("tdata_rimage_0", true),
            ("tdata_rmeta_0", true),
            ("tmeta_rimage_1", true),
            ("tdata_mimage_0", true),
            ("tdata_mlog", true),
            ("tdata_mlog_mimage_0", true),
            ("tdata_corig", true),
            ("cache_cdata", true),
            ("cache_cmeta", true),
            ("cache_cdata_rimage_0", true),
            ("thin", false),
            ("outer-pv", false),
            ("shared", false),
            ("r1", false),
            ("r1_rimage_0", false),
            ("loop_a", false),
            ("missing", false),
        ] {
            assert_eq!(thin_pool_own(n, &dev), want, "{n}");
        }
        // Without holders (a dump that had none), the layers alone.
        let bare = |n: &str| {
            dev(n).map(|mut d| {
                d.holders.clear();
                d
            })
        };
        assert!(thin_pool_own("tdata", &bare));
        assert!(!thin_pool_own("tdata_rimage_0", &bare));
    }

    #[test]
    fn pv_probe_reads_metadata() {
        // autoreviewed: original kept
        let c = probe(&MemSource(pv(512, 1 << 20))).unwrap();
        assert_eq!(c.kind, "LVM2_member");
        assert_eq!(
            c.uuid.as_deref(),
            Some("Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff")
        );
        let d = c.details.build();
        assert_eq!(d.get("label_sector").and_then(Value::as_u64), Some(1));
        assert_eq!(d.get("vg_name").and_then(Value::as_str), Some("vg0"));
        assert_eq!(
            d.get("data_area_offset").and_then(Value::as_u64),
            Some(1 << 20)
        );
        assert_eq!(
            d.at(&["metadata_areas", "0", "offset"])
                .and_then(Value::as_u64),
            Some(4096)
        );
        assert_eq!(
            c.extra.unwrap().get("seqno").and_then(Value::as_u64),
            Some(4)
        );
    }

    /// Names that read as numbers: the group's, a PV's and an LV's.
    #[test]
    fn pv_probe_reads_number_like_names() {
        // autoreviewed: original kept
        let text = METADATA
            .replacen("vg0 {", "2024 {", 1)
            .replace("\npv0 {", "\n1.5 {")
            .replace("\"pv0\"", "\"1.5\"")
            .replace("\nroot {", "\n100 {");
        let c = probe(&MemSource(pv_with(512, 1 << 20, &text))).unwrap();
        let d = c.details.build();
        assert_eq!(d.get("metadata_error"), None);
        assert_eq!(d.get("vg_name").and_then(Value::as_str), Some("2024"));
        let vg = c.extra.unwrap();
        let name = |p: &[&str]| vg.at(p).and_then(Value::as_str).map(str::to_string);
        assert_eq!(name(&["name"]).as_deref(), Some("2024"));
        assert_eq!(
            name(&["physical_volumes", "0", "name"]).as_deref(),
            Some("1.5")
        );
        assert_eq!(
            name(&["logical_volumes", "0", "name"]).as_deref(),
            Some("100")
        );
    }

    /// Two metadata areas: what the first's error becomes with each second.
    #[test]
    fn pv_second_metadata_area() {
        // autoreviewed: original kept
        let two = |second: &dyn Fn(&mut [u8])| {
            let mut img = pv(512, 64 << 10);
            // The second area, a copy of the first at 128 KiB.
            let area = img[4096..4096 + (64 << 10)].to_vec();
            let at = 128 << 10;
            img[at..at + area.len()].copy_from_slice(&area);
            let ph = 512 + 32;
            img[ph + 88..ph + 96].copy_from_slice(&(at as u64).to_le_bytes());
            img[ph + 96..ph + 104].copy_from_slice(&(64u64 << 10).to_le_bytes());
            img[4096 + 512] = b'{';
            second(&mut img[at..]);
            let c = probe(&MemSource(img)).unwrap();
            let mut v = Obj::new();
            v.put("content", c.to_json());
            (c.extra.is_some(), v.build())
        };
        let (read, v) = two(&|_| {});
        assert!(read);
        assert!(v.at(&["content", "metadata_error"]).is_some());
        assert_eq!(unread_pvs([&v], &[]), vec![]);
        // Empty or ignored: the first's error stays.
        for second in [
            &(|a: &mut [u8]| a[40..56].fill(0)) as &dyn Fn(&mut [u8]),
            &|a: &mut [u8]| a[60] = 1,
        ] {
            let (read, v) = two(second);
            assert!(!read);
            let u = unread_pvs([&v], &[]);
            assert_eq!(u.len(), 1, "{v:?}");
            assert!(u[0].1.contains("expected a name"), "{u:?}");
        }
    }

    #[test]
    fn unread_pvs_each_once_and_only_without_a_group() {
        // autoreviewed: original kept
        let dev = |name: &str, more: &str, err: &str| {
            crate::json::parse(&format!(
                r#"{{"name":"{name}"{more},"content":{{"type":"LVM2_member","uuid":"u1","metadata_error":"{err}"}}}}"#
            ))
            .unwrap()
        };
        let names = |devs: &[Value], vgs: &str| -> Vec<String> {
            let vgs = crate::json::parse(vgs).unwrap();
            unread_pvs(devs, vgs.as_array().unwrap())
                .iter()
                .filter_map(|(d, _)| d.str_at(&["name"]).map(str::to_string))
                .collect()
        };
        let bad = dev("sda1", "", "metadata text truncated");
        assert_eq!(names(std::slice::from_ref(&bad), "[]"), ["sda1"]);
        // Another PV of the group gave it.
        let vgs = r#"[{"physical_volumes":[{"id":"u1"}]}]"#;
        assert!(names(std::slice::from_ref(&bad), vgs).is_empty());
        // The normal states.
        for e in [EMPTY, IGNORED] {
            assert!(names(&[dev("sda1", "", e)], "[]").is_empty());
        }
        // A guest's, in a raw volume or partition.
        for k in ["raw_volume", "raw_partition"] {
            let d = dev("dm-1", &format!(r#","{k}":{{"image":"i"}}"#), "x");
            assert!(names(&[d], "[]").is_empty());
        }
        // An LV's hidden layer shows the LV's label: the LV is said, or
        // nothing where it's raw.
        let layer = |l: &str| dev("dm-1", &format!(r#","dm":{{"lv_layer":"{l}"}}"#), "x");
        assert_eq!(
            names(&[layer("real"), dev("dm-2", "", "x")], "[]"),
            ["dm-2"]
        );
        let raw = dev("dm-2", r#","raw_volume":{"image":"i"}"#, "x");
        assert!(names(&[layer("real"), raw], "[]").is_empty());
        // A thin pool's own devices: a removed thin LV's label.
        for l in ["tdata", "tmeta", "tpool", "pool"] {
            assert!(names(&[layer(l)], "[]").is_empty(), "{l}");
        }
        // And what lvm2 gives no layer under them: a raid1 pool's images, a
        // cached one's origin.  The thin LV itself is said, and so is an
        // image of an LV that is no pool's.
        let lv = |name: &str, layer: &str, holders: &str| {
            let dm = format!(r#","dm":{{"target":"lvm","vg":"g"{layer}}},"holders":[{holders}]"#);
            dev(name, &dm, "x")
        };
        let under = [
            lv("dm-0", "", r#""dm-3""#),
            lv("dm-1", "", r#""dm-3""#),
            lv("dm-3", r#","lv_layer":"tdata""#, r#""dm-4""#),
            lv("dm-4", r#","lv_layer":"tpool""#, r#""dm-5""#),
        ];
        assert!(names(&under, "[]").is_empty());
        let mut all = under.to_vec();
        all.push(lv("dm-5", "", ""));
        assert_eq!(names(&all, "[]"), ["dm-5"]);
        let plain = [
            lv("dm-0", "", r#""dm-2""#),
            lv("dm-1", "", r#""dm-2""#),
            lv("dm-2", "", ""),
        ];
        assert_eq!(names(&plain, "[]"), ["dm-0"]);
    }

    #[test]
    fn pv_metadata_wraps_around() {
        // autoreviewed: original kept
        let area = 8192u64;
        let at = area - 1000;
        let c = probe(&MemSource(pv(at, area))).unwrap();
        assert!(
            c.details.clone().build().get("metadata_error").is_none(),
            "{:?}",
            c.details.build()
        );
        assert_eq!(
            c.extra.unwrap().get("name").and_then(Value::as_str),
            Some("vg0")
        );
    }

    #[test]
    fn pv_metadata_problems() {
        // autoreviewed: original kept
        // Empty location: an orphan PV.
        let mut img = pv(512, 1 << 20);
        img[4096 + 40..4096 + 56].fill(0);
        let c = probe(&MemSource(img)).unwrap();
        assert!(
            c.details
                .build()
                .get("metadata_error")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("not in a volume group")
        );
        // A metadata location that runs past the end of a u64: the PV
        // header gives the area no size, so nothing else bounds it.
        for loc_off in [u64::MAX - 4096, u64::MAX - 1] {
            let mut img = pv(512, 1 << 20);
            img[512 + 32 + 80..512 + 32 + 88].fill(0);
            img[4096 + 32..4096 + 40].copy_from_slice(&u64::MAX.to_le_bytes());
            img[4096 + 40..4096 + 48].copy_from_slice(&loc_off.to_le_bytes());
            let c = probe(&MemSource(img)).unwrap();
            assert_eq!(
                c.details
                    .build()
                    .get("metadata_error")
                    .and_then(Value::as_str),
                Some("metadata location out of range")
            );
        }
        // Ignored area.
        let mut img = pv(512, 1 << 20);
        img[4096 + 60] = 1;
        let c = probe(&MemSource(img)).unwrap();
        assert!(
            c.details
                .build()
                .get("metadata_error")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("ignored")
        );
        // No mda header magic.
        let mut img = pv(512, 1 << 20);
        img[4096 + 4] = b'x';
        assert!(
            probe(&MemSource(img))
                .unwrap()
                .details
                .build()
                .get("metadata_error")
                .is_some()
        );
        // Garbage text.
        let mut img = pv(512, 1 << 20);
        img[4096 + 512] = b'{';
        let c = probe(&MemSource(img)).unwrap();
        assert!(c.extra.is_none());
        assert!(c.details.build().get("metadata_error").is_some());
        // Absurd location.
        let mut img = pv(512, 1 << 20);
        img[4096 + 48..4096 + 56].copy_from_slice(&(1u64 << 40).to_le_bytes());
        assert!(
            probe(&MemSource(img))
                .unwrap()
                .details
                .build()
                .get("metadata_error")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("range")
        );
    }

    #[test]
    fn not_a_pv() {
        // autoreviewed: original kept
        assert!(probe(&MemSource(vec![0u8; 4096])).is_none());
        let mut img = pv(512, 1 << 20);
        img[512 + 24] = b'X';
        assert!(probe(&MemSource(img)).is_none());
        // A label in sector 0 is found too.
        let img = pv(512, 1 << 20);
        let mut moved = img.clone();
        moved[0..512].copy_from_slice(&img[512..1024]);
        moved[512..1024].fill(0);
        let c = probe(&MemSource(moved)).unwrap();
        assert_eq!(
            c.details
                .build()
                .get("label_sector")
                .and_then(Value::as_u64),
            Some(0)
        );
    }
}
