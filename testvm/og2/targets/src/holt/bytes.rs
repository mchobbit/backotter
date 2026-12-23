//! The targets over one byte string a parser reads whole: `json`, `lzma`,
//! `nvlist`, `lvmtext`, `grubprefix`, `efi`, `squashfs`, `grubenv`,
//! `softraid`, `atimes`.

use crate::finding::{first_difference, Finding, Verdict};
use crate::util::{arm, text};
use bko_holt::json::{self, Value};
use std::hint::black_box;

/// `json`: `json::parse` (holt's one JSON reader: dumps, plans, status,
/// stick and recovery documents).  Oracle: no panic; what it reads, its
/// printer writes back as text it reads back the same (compact and
/// pretty), and that text is a fixed point.  Run with `-max_len=1048576`.
pub fn json(data: &[u8]) -> Verdict {
    let t = text(data);
    let Ok(v) = json::parse(&t) else { return Ok(()) };
    for (how, out) in [("compact", v.compact()), ("pretty", v.pretty())] {
        match json::parse(&out) {
            Ok(back) if back == v => {
                let again = if how == "compact" { back.compact() } else { back.pretty() };
                if again != out {
                    let (at, a, b) = first_difference(&out, &again);
                    return Err(Finding::new("round-trip", &format!("json.{how}.fixed-point"), "differs", "json", format!("print(parse(print(v))) differs at {at}: {a:?} vs {b:?}")));
                }
            }
            Ok(back) => {
                let (at, a, b) = first_difference(&out, &back.compact());
                return Err(Finding::new("round-trip", &format!("json.{how}"), "differs", "json", format!("parse({how}(v)) != v, at {at}: {a:?} vs {b:?}")));
            }
            Err(e) => {
                return Err(Finding::new("round-trip", &format!("json.{how}"), "refused", "json", format!("parse({how}(v)) fails: {}", e.message)));
            }
        }
    }
    Ok(())
}

/// The largest output `lzma` asks for (`core_prefix` caps GRUB's at
/// 16 MiB; a fuzz input asks for less).
pub const LZMA_MAX: usize = 1 << 20;

/// `lzma`: `lzma::decode` with lc/lp/pb from the first byte (LZMA's
/// properties byte, `(pb * 5 + lp) * 9 + lc`, out of range included), the
/// output size from the next three (little-endian, under `LZMA_MAX`), then
/// the stream.  Oracle: no panic; an Ok output is as long as asked.
pub fn lzma(data: &[u8]) -> Verdict {
    if data.len() < 4 {
        return Ok(());
    }
    let p = u32::from(data[0]);
    let (lc, lp, pb) = (p % 9, (p / 9) % 5, p / 45);
    let size = (crate::util::le(data, 1, 3) as usize) % LZMA_MAX;
    if let Ok(v) = bko_holt::lzma::decode(&data[4..], lc, lp, pb, size) {
        if v.len() > size {
            return Err(Finding::new("length", "lzma.decode", "long", "lzma", format!("asked for {size} bytes, got {}", v.len())));
        }
    }
    Ok(())
}

/// An lzma seed: the properties, the size, the stream.
pub fn lzma_seed(lc: u32, lp: u32, pb: u32, size: usize, stream: &[u8]) -> Vec<u8> {
    let mut v = vec![((pb * 5 + lp) * 9 + lc) as u8];
    v.extend(&(size as u32).to_le_bytes()[..3]);
    v.extend_from_slice(stream);
    v
}

/// `nvlist`: `probe::zfs::unpack` (a ZFS label's or zpool.cache's
/// nvlist).  Oracle: no panic.
pub fn nvlist(data: &[u8]) -> Verdict {
    if let Ok(v) = bko_holt::probe::zfs::unpack(data) {
        black_box(v.compact());
    }
    Ok(())
}

/// `lvmtext`: `probe::lvm::parse_config` and `vg_summary` (LVM's metadata
/// text).  Oracle: no panic.
pub fn lvmtext(data: &[u8]) -> Verdict {
    if let Ok(v) = bko_holt::probe::lvm::parse_config(&text(data)) {
        black_box((v.compact(), bko_holt::probe::lvm::vg_summary(&v).map(|s| s.compact())));
    }
    Ok(())
}

/// `grubprefix`: a GRUB core.img (`core_prefix`, `numbered_partition`) or
/// EFI image (`efi_prefix`, `plan` onto gpt2), by the first byte.  Oracle:
/// no panic.
pub fn grubprefix(data: &[u8]) -> Verdict {
    use bko_holt::load::grubprefix as g;
    let (a, b) = arm(data, 2);
    if a == 0 {
        if let Ok(p) = g::core_prefix(b) {
            black_box(format!("{p:?} {:?}", p.as_deref().and_then(g::numbered_partition)));
        }
    } else if let Ok(Some(p)) = g::efi_prefix(b) {
        black_box(format!("{p:?} {:?}", g::plan(b, "gpt2")));
    }
    Ok(())
}

/// `efi`: an EFI load option (`Boot####`'s value less its 4 attribute
/// bytes): `efi::parse_device_paths`, `parse_load_option` (both
/// `pub(crate)`: through the overlay).  Oracle: no panic.
pub fn efi(data: &[u8]) -> Verdict {
    #[cfg(feature = "overlay")]
    {
        black_box(bko_holt::fuzz_api::efi_device_paths(data));
        black_box(bko_holt::fuzz_api::efi_load_option(data));
    }
    let _ = data;
    Ok(())
}

/// `squashfs`: `tinyhat::parse_squashfs_super` (and `bzimage_version` on
/// the same bytes).  Oracle: no panic.
pub fn squashfs(data: &[u8]) -> Verdict {
    black_box(format!("{:?} {:?}", bko_holt::tinyhat::parse_squashfs_super(data), bko_holt::tinyhat::bzimage_version(data)));
    Ok(())
}

/// `grubenv`: `snapcore::parse_grubenv` (Ubuntu Core's grubenv block).
/// Oracle: no panic.
pub fn grubenv(data: &[u8]) -> Verdict {
    black_box(format!("{:?}", bko_holt::snapcore::parse_grubenv(data)));
    Ok(())
}

/// `softraid`: `other::softraid::kdf_hint` (OpenBSD softraid metadata).
/// Oracle: no panic.
pub fn softraid(data: &[u8]) -> Verdict {
    black_box(format!("{:?}", bko_holt::other::softraid::kdf_hint(data)));
    Ok(())
}

/// `atimes`: `load::atimesback::parse_record` and `parse_time` (the
/// atimes file load reads back).  Oracle: no panic; a record's path is
/// what follows its time.
pub fn atimes(data: &[u8]) -> Verdict {
    use bko_holt::load::atimesback::{parse_record, parse_time};
    black_box(format!("{:?}", parse_time(data)));
    if let Some((t, p)) = parse_record(data) {
        black_box((t, p.as_os_str().len()));
    }
    for r in data.split(|&b| b == 0) {
        black_box(format!("{:?}", parse_record(r)));
    }
    Ok(())
}

/// For `seeds`: Value from text, when it is JSON.
pub fn json_value(b: &[u8]) -> Option<Value> {
    json::parse(&text(b)).ok()
}
