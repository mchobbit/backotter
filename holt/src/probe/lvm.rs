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
const MAX_METADATA: u64 = 16 << 20;

/// An LVM UUID (32 characters) in LVM's 6-4-4-4-4-4-6 grouping.
pub fn format_uuid(raw: &str) -> String {
    if raw.len() != 32 || !raw.is_ascii() {
        return raw.to_string();
    }
    let g = [6, 4, 4, 4, 4, 4, 6];
    let mut out = String::new();
    let mut i = 0;
    for (n, len) in g.iter().enumerate() {
        if n > 0 {
            out.push('-');
        }
        out.push_str(&raw[i..i + len]);
        i += len;
    }
    out
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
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
    for &(off, size) in &mdas {
        match read_metadata(src, off, size) {
            Ok(text) => match parse_config(&text) {
                Ok(cfg) => {
                    if let Some(vg) = vg_summary(&cfg) {
                        d.put("vg_name", vg.get("name").cloned().unwrap_or(Value::Null));
                        d.put("vg_uuid", vg.get("id").cloned().unwrap_or(Value::Null));
                        extra = Some(vg);
                    }
                    break;
                }
                Err(e) => d.put("metadata_error", e),
            },
            Err(e) => d.put("metadata_error", e),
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

/// The current metadata text from the metadata area at `off`.
fn read_metadata(src: &dyn ByteSource, off: u64, size: u64) -> Result<String, String> {
    let h = src
        .read_exact_at(off, MDA_HEADER_SIZE as usize)
        .ok_or("metadata area unreadable")?;
    if sub(&h, 4, 16) != MDA_MAGIC {
        return Err("no metadata area header".into());
    }
    let area_size = le64(&h, 32);
    let (loc_off, loc_size, flags) = (le64(&h, 40), le64(&h, 48), le32(&h, 60));
    if loc_off == 0 || loc_size == 0 {
        return Err("metadata area is empty (PV not in a volume group)".into());
    }
    if flags & 1 != 0 {
        return Err("metadata area is ignored".into());
    }
    if loc_size > MAX_METADATA
        || area_size <= MDA_HEADER_SIZE
        || (size != 0 && area_size > size)
        || loc_off >= area_size
        || loc_off < MDA_HEADER_SIZE
    {
        return Err("metadata location out of range".into());
    }
    let first = loc_size.min(area_size - loc_off);
    let mut text = src.read_at(off + loc_off, first as usize);
    if first < loc_size {
        // The area is a ring buffer after its header: wrap around.
        text.extend(src.read_at(off + MDA_HEADER_SIZE, (loc_size - first) as usize));
    }
    if text.len() as u64 != loc_size {
        return Err("metadata text truncated".into());
    }
    Ok(crate::bytes::cstr(&text))
}

#[cfg(test)]
pub mod sample {
    pub use crate::lvmtext::sample::*;

    /// A PV with label in sector 1, one metadata area at 4096 (size 1 MiB)
    /// holding METADATA at `text_at` within the area (wrapping if needed).
    pub fn pv(text_at: u64, area_size: u64) -> Vec<u8> {
        pv_with(text_at, area_size, METADATA)
    }

    /// As `pv`, with `metadata` in place of METADATA.
    pub fn pv_with(text_at: u64, area_size: u64, metadata: &str) -> Vec<u8> {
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

    #[test]
    fn pv_probe_reads_metadata() {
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

    #[test]
    fn pv_metadata_wraps_around() {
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
