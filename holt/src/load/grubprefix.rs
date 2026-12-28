//! `bko-holt grub-prefix PART FILE...` (not in the usage: run by load's
//! boot stage on Guix System on UEFI, store.rs `efi_prefix_by_number`).
//!
//! grub-install embeds GRUB's prefix, where it finds /boot/grub and
//! normal.mod, in the image it writes; when the ESP is on /boot's own disk
//! and nothing between (no LUKS, LVM or RAID) needs a search, it names
//! /boot's partition by its number: Guix 1.5.0's grubx64.efi has
//! "(,gpt3)/boot/grub" (`BackShot2`, docs/design/guix.md).  grub.cfg's
//! `search --fs-uuid` runs only after that prefix has loaded normal.mod.
//! load doesn't reinstall a store system's GRUB (its store has none), so
//! the restored image is the source's: on a layout where /boot's
//! partition has another number it would stop in grub rescue ("no such
//! partition").  This sets the prefix's partition to PART ("gpt5",
//! "msdos2"), the restored /boot's, in each FILE that is a GRUB EFI image
//! whose prefix names a partition by number, in place: the same length of
//! file, only the prefix's bytes (NUL-padded in its module) changed, and
//! the file's access and modification times put back.  A prefix that
//! already names PART, or names no partition by number (`($root)` after a
//! search), a FILE that is no GRUB image, or isn't there, is left as it
//! is: a restore onto the source's own numbers changes nothing.  A prefix
//! the new number doesn't fit in fails, naming the file, as a GRUB image
//! whose module info is broken does (cut short, its modules past the mods
//! section, its modules' offset past their end, a module header past it):
//! `bko-holt grub-prefix: FILE: WHY` and exit status 1, the file unchanged.
//!
//! The image: a PE file whose "mods" section begins with GRUB's module
//! info (magic "mimg"; 64-bit: magic, padding, offset and size as u64s;
//! 32-bit: magic, offset, size), then module headers (type, size: u32s,
//! size counting the header), the prefix being type 3 (`OBJ_TYPE_PREFIX`).

use std::error::Error;
use std::fs::{File, FileTimes, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};

const MAGIC: u32 = 0x676d_696d; // "mimg"
const OBJ_TYPE_PREFIX: u32 = 3;

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(o..o.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(o..o.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        b.get(o..o.checked_add(8)?)?.try_into().ok()?,
    ))
}

/// The "mods" section of the GRUB EFI image B: where it is in the file, and
/// whether the image is a 64-bit one.  None: B is no GRUB EFI image (no PE,
/// no mods section within the file, no module info at its start).
fn mods_section(b: &[u8]) -> Option<(std::ops::Range<usize>, bool)> {
    // autorewritten
    if !b.starts_with(b"MZ") {
        return None;
    }
    let pe = u32_at(b, 0x3c)? as usize;
    if !b.get(pe..)?.starts_with(b"PE\0\0") {
        return None;
    }
    let sections = u16_at(b, pe + 6)?;
    let optional_header = pe + 24;
    let optional_size = u16_at(b, pe + 20)?;
    let wide = match u16_at(b, optional_header)? {
        0x20b => true,  // PE32+
        0x10b => false, // PE32
        _ => return None,
    };
    // The section table: 40 bytes each, the name first, in 8 bytes padded
    // with NULs.
    let mods = b
        .get(optional_header + usize::from(optional_size)..)?
        .chunks(40)
        .take(usize::from(sections))
        .find(|section| section.starts_with(b"mods\0"))?;
    let size = u32_at(mods, 16)? as usize;
    let start = u32_at(mods, 20)? as usize;
    // A section past the end of the address space is past the file's too.
    let end = start.checked_add(size)?;
    (end <= b.len() && u32_at(b, start) == Some(MAGIC)).then_some((start..end, wide))
}

/// The prefix of a GRUB EFI image B: (the offset of its string, its room
/// in bytes with the NUL padding, the string).  Ok(None): B is no GRUB EFI
/// image (no PE, no mods section, no module info), or has no prefix.
pub fn efi_prefix(b: &[u8]) -> Result<Option<(usize, usize, String)>, String> {
    // autorewritten
    let Some((section, wide)) = mods_section(b) else {
        return Ok(None);
    };
    let info = section.start;
    let (offset, size) = if wide {
        (u64_at(b, info + 8), u64_at(b, info + 16))
    } else {
        (
            u32_at(b, info + 4).map(u64::from),
            u32_at(b, info + 8).map(u64::from),
        )
    };
    let (Some(offset), Some(size)) = (offset, size) else {
        return Err("the module info is cut short".into());
    };
    let from_info = |count: u64, what: &str| {
        let count = usize::try_from(count)
            .map_err(|_| format!("the modules' {what} is past this machine's"))?;
        info.checked_add(count)
            .ok_or_else(|| format!("the modules' {what} overflows"))
    };
    let end = from_info(size, "size")?;
    if end > section.end {
        return Err(format!(
            "the modules ({size} bytes) run past the mods section ({} bytes)",
            section.len()
        ));
    }
    let first = from_info(offset, "offset")?;
    // At END: no modules.  Past it: the module info is broken, as a module
    // header past the modules' end is (RustAudit1 HD1-04).
    if first > end {
        return Err(format!(
            "the modules' offset ({offset:#x}) is past their end ({size} bytes from the module info)"
        ));
    }
    module_prefix(b, first, end)
}

/// The prefix module among the modules of B from P to END (module headers:
/// type, size, both u32s, the size counting the header): (the offset of
/// its string, its room with the NUL padding, the string), or None.  A P
/// at END has no modules: None.  `efi_prefix` never gives a P past END (that
/// is its error), but this checks its sums anyway, so a P near `usize::MAX`
/// is None too and never an add overflow.
fn module_prefix(
    b: &[u8],
    mut p: usize,
    end: usize,
) -> Result<Option<(usize, usize, String)>, String> {
    // autoreviewed: original kept
    while p.checked_add(8).is_some_and(|q| q <= end) {
        let (Some(t), Some(sz)) = (u32_at(b, p), u32_at(b, p + 4)) else {
            break;
        };
        let sz = sz as usize;
        if sz < 8 || p.checked_add(sz).is_none_or(|e| e > end) {
            return Err(format!(
                "a module header at {p:#x} has size {sz}, past the modules' end"
            ));
        }
        if t == OBJ_TYPE_PREFIX {
            let body = &b[p + 8..p + sz];
            let len = body
                .iter()
                .position(|c| *c == 0)
                .ok_or("the prefix has no NUL in its module")?;
            let text = std::str::from_utf8(&body[..len]).map_err(|_| "the prefix isn't UTF-8")?;
            return Ok(Some((p + 8, sz - 8, text.to_string())));
        }
        p += sz;
    }
    Ok(None)
}

// GRUB's i386-pc core.img (include/grub/offsets.h): diskboot.img's sector;
// lzma_decompress.img, whose header has the three fields below; the kernel
// and modules, LZMA-compressed; then the Reed-Solomon redundancy.
const CORE_DISKBOOT: usize = 512;
const CORE_COMPRESSED_SIZE: usize = 0x08;
const CORE_UNCOMPRESSED_SIZE: usize = 0x0c;
const CORE_RS_REDUNDANCY: usize = 0x10;
/// The least there is of `lzma_decompress.img`: its header.
const CORE_HEADER: usize = 0x20;
/// The most a core.img may decode to: the decoder reserves what the header
/// says before it has seen a byte.
const MAX_CORE: usize = 16 << 20;

/// The prefix of GRUB's i386-pc core.img B (what grub-install wrote to
/// /boot/grub/i386-pc/core.img and the BIOS boot partition).  Its kernel and
/// modules are LZMA-compressed (lc=3 lp=0 pb=2, grub-mkimage's), so they are
/// decoded (lzma.rs) and the module info is sought in them.  The compressed
/// part is found from the file's end, less the redundancy and its own size,
/// so B must be the whole file.  Ok(None): decoded, and no prefix module.
/// Err: B isn't such a core.img.
pub fn core_prefix(b: &[u8]) -> Result<Option<String>, String> {
    // autorewritten
    let field = |at| u32_at(b, CORE_DISKBOOT + at).map(|x| x as usize);
    let (Some(compressed), Some(uncompressed), Some(redundancy)) = (
        field(CORE_COMPRESSED_SIZE),
        field(CORE_UNCOMPRESSED_SIZE),
        field(CORE_RS_REDUNDANCY),
    ) else {
        return Err(format!(
            "{} bytes: too short for a GRUB i386-pc core.img",
            b.len()
        ));
    };
    let start = b
        .len()
        .checked_sub(redundancy)
        .and_then(|end| end.checked_sub(compressed))
        .filter(|start| *start >= CORE_DISKBOOT + CORE_HEADER)
        .filter(|_| compressed > 0 && (1..=MAX_CORE).contains(&uncompressed));
    let Some(start) = start else {
        return Err(format!(
            "not a GRUB i386-pc core.img: its header's sizes (compressed {compressed}, uncompressed {uncompressed}, redundancy {redundancy}) don't fit its {} bytes",
            b.len()
        ));
    };
    let decoded = crate::lzma::decode(&b[start..start + compressed], 3, 0, 2, uncompressed)
        .map_err(|e| format!("its compressed kernel and modules: {e}"))?;
    // The kernel's code holds the magic too: the first that leads to a
    // prefix is the module info's.
    Ok(decoded
        .windows(4)
        .enumerate()
        .filter(|(_, four)| *four == MAGIC.to_le_bytes())
        .find_map(|(at, _)| prefix_from_info(&decoded, at)))
}

/// The prefix that the module info whose magic is at INFO in DECODED leads
/// to (the 32-bit form, as in every i386-pc GRUB).  None when it is no module
/// info (its modules start after its own 12 bytes and end within DECODED),
/// or its modules are broken or have no prefix.
fn prefix_from_info(decoded: &[u8], info: usize) -> Option<String> {
    let offset = u32_at(decoded, info + 4)? as usize;
    let size = u32_at(decoded, info + 8)? as usize;
    let end = info.checked_add(size).filter(|end| *end <= decoded.len())?;
    if !(12..=size).contains(&offset) {
        return None;
    }
    let (_, _, prefix) = module_prefix(decoded, info + offset, end).ok()??;
    Some(prefix)
}

/// PREFIX cut at its drive's partition: "hd0", "msdos1" and "/boot/grub" of
/// "(hd0,msdos1)/boot/grub"; the disk may be empty ("(,gpt3)").  None unless
/// the drive names one partition by number: "($root)", no drive, nested
/// partitions ("(,msdos1,bsd1)").
fn split_at_partition(prefix: &str) -> Option<(&str, &str, &str)> {
    let (drive, path) = prefix.strip_prefix('(')?.split_once(')')?;
    let (disk, part) = drive.split_once(',')?;
    // A disk "$root" is a variable: what it stands for isn't known here.
    (!disk.starts_with('$') && number_of(part).is_some()).then_some((disk, part, path))
}

/// The digits of PART, "gpt" or "msdos" and a number; None when it is
/// anything else.
fn number_of(part: &str) -> Option<&str> {
    let number = part
        .strip_prefix("gpt")
        .or_else(|| part.strip_prefix("msdos"))?;
    (!number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())).then_some(number)
}

/// The partition PREFIX names by number ("gpt3" of "(,gpt3)/@/boot/grub");
/// None for "($root)/...", nested partitions and the like, as
/// `with_partition`.
pub fn numbered_partition(prefix: &str) -> Option<String> {
    let (_, part, _) = split_at_partition(prefix)?;
    Some(part.to_string())
}

/// PREFIX with its drive's partition set to PART ("gpt5"): Some when its
/// drive names one partition by number ("(,gpt3)", "(hd0,msdos1)"), else
/// None ("($root)", no drive, nested partitions).
pub fn with_partition(prefix: &str, part: &str) -> Option<String> {
    let (disk, _, path) = split_at_partition(prefix)?;
    Some(format!("({disk},{part}){path}"))
}

/// A valid PART: "gpt" or "msdos", then a partition number (from 1, no
/// leading 0).
pub fn valid_part(part: &str) -> bool {
    number_of(part).is_some_and(|number| !number.starts_with('0'))
}

/// A larger file is no GRUB image, and isn't read.
const MAX_IMAGE: u64 = 64 << 20;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Not a GRUB EFI image, or one without a prefix.
    NoPrefix,
    /// Its prefix names no partition by number.
    NotNumbered(String),
    /// Its prefix names PART already.
    Same(String),
    /// To rewrite: BYTES, the prefix TO and NULs, fill FROM's room at AT.
    Rewrite {
        from: String,
        to: String,
        at: usize,
        bytes: Vec<u8>,
    },
}

/// What setting B's prefix to PART would do (B unchanged).
pub fn plan(b: &[u8], part: &str) -> Result<Outcome, String> {
    // autorewritten
    let Some((at, room, from)) = efi_prefix(b)? else {
        return Ok(Outcome::NoPrefix);
    };
    let Some(to) = with_partition(&from, part) else {
        return Ok(Outcome::NotNumbered(from));
    };
    if to == from {
        return Ok(Outcome::Same(from));
    }
    // GRUB reads the prefix up to its NUL, so one must stay after it.
    if to.len() >= room {
        return Err(format!(
            "the prefix {from} has room for {} bytes, and {to} needs {}",
            room - 1,
            to.len()
        ));
    }
    let mut bytes = to.clone().into_bytes();
    bytes.resize(room, 0);
    Ok(Outcome::Rewrite {
        from,
        to,
        at,
        bytes,
    })
}

/// Sets the prefix of the image at PATH to PART: what was done, or why not.
fn one(path: &str, part: &str) -> Result<String, Box<dyn Error>> {
    // autorewritten
    let mut image = match File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok("not there; nothing to do".into()),
        opened => opened?,
    };
    // Before the read, which may set the access time.
    let before = image.metadata()?;
    if !before.is_file() || before.len() > MAX_IMAGE {
        return Ok(format!(
            "not a GRUB image (not a file, or over {} MiB); left as it is",
            MAX_IMAGE >> 20
        ));
    }
    let mut b = Vec::new();
    image.read_to_end(&mut b)?;
    drop(image);
    Ok(match plan(&b, part)? {
        Outcome::NoPrefix => "no GRUB prefix in it; left as it is".into(),
        Outcome::NotNumbered(prefix) => {
            format!("its prefix {prefix} names no partition by number; left as it is")
        }
        Outcome::Same(prefix) => {
            format!("its prefix {prefix} already names {part}; left as it is")
        }
        Outcome::Rewrite {
            from,
            to,
            at,
            bytes,
        } => {
            write_in_place(path, at, &bytes, &before)?;
            format!("prefix {from} -> {to}")
        }
    })
}

/// Writes BYTES at AT into the file at PATH itself, so that its owner, mode,
/// xattrs and hard links stay, and puts back the times it had BEFORE.
fn write_in_place(
    path: &str,
    at: usize,
    bytes: &[u8],
    before: &Metadata,
) -> Result<(), Box<dyn Error>> {
    // autorewritten
    let times = FileTimes::new()
        .set_accessed(before.accessed()?)
        .set_modified(before.modified()?);
    let mut image = OpenOptions::new().write(true).open(path)?;
    image
        .seek(SeekFrom::Start(at as u64))
        .and_then(|_| image.write_all(bytes))
        .and_then(|()| image.sync_all())
        .map_err(|e| format!("writing its prefix: {e}"))?;
    image
        .set_times(times)
        .map_err(|e| format!("putting its times back: {e}"))?;
    Ok(())
}

/// `bko-holt grub-prefix PART FILE...`.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let (part, files) = match args {
        [part, files @ ..] if valid_part(part) && !files.is_empty() => (part, files),
        _ => {
            eprintln!("usage: bko-holt grub-prefix gptN|msdosN FILE...");
            return 2;
        }
    };
    let mut status = 0;
    for file in files {
        match one(file, part) {
            Ok(done) => println!("grub-prefix: {file}: {done}"),
            Err(why) => {
                let line = format!("{file}: {why}");
                eprintln!("bko-holt grub-prefix: {line}");
                status = 1;
            }
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A GRUB EFI image as grub-mkimage lays one out: a PE32+ with .text and
    /// mods, the module info, an ELF module and the prefix (padded to ROOM).
    pub(super) fn image(prefix: Option<&str>, room: usize, wide: bool) -> Vec<u8> {
        // autoreviewed: original kept
        let mut b = vec![0u8; 0x400];
        b[0..2].copy_from_slice(b"MZ");
        let pe = 0x80usize;
        b[0x3c..0x40].copy_from_slice(&(pe as u32).to_le_bytes());
        b[pe..pe + 4].copy_from_slice(b"PE\0\0");
        b[pe + 6..pe + 8].copy_from_slice(&2u16.to_le_bytes());
        let optsz: u16 = if wide { 240 } else { 224 };
        b[pe + 20..pe + 22].copy_from_slice(&optsz.to_le_bytes());
        b[pe + 24..pe + 26].copy_from_slice(&(if wide { 0x20bu16 } else { 0x10b }).to_le_bytes());
        let table = pe + 24 + optsz as usize;
        let mut mods = Vec::new();
        mods.extend_from_slice(&MAGIC.to_le_bytes());
        let hdr = if wide { 24 } else { 12 };
        let mut body = Vec::new();
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&24u32.to_le_bytes());
        body.extend_from_slice(&[0x7f, b'E', b'L', b'F'].repeat(4));
        if let Some(p) = prefix {
            body.extend_from_slice(&OBJ_TYPE_PREFIX.to_le_bytes());
            body.extend_from_slice(&((8 + room) as u32).to_le_bytes());
            let mut s = p.as_bytes().to_vec();
            s.resize(room, 0);
            body.extend_from_slice(&s);
        }
        let size = (hdr + body.len()) as u64;
        if wide {
            mods.extend_from_slice(&0u32.to_le_bytes());
            mods.extend_from_slice(&(hdr as u64).to_le_bytes());
            mods.extend_from_slice(&size.to_le_bytes());
        } else {
            mods.extend_from_slice(&(hdr as u32).to_le_bytes());
            mods.extend_from_slice(&(size as u32).to_le_bytes());
        }
        mods.extend_from_slice(&body);
        let raw = b.len();
        let sect = |name: &[u8], raw: usize, len: usize| {
            let mut s = [0u8; 40];
            s[..name.len()].copy_from_slice(name);
            s[16..20].copy_from_slice(&(len as u32).to_le_bytes());
            s[20..24].copy_from_slice(&(raw as u32).to_le_bytes());
            s
        };
        b[table..table + 40].copy_from_slice(&sect(b".text", 0x200, 0x100));
        b[table + 40..table + 80].copy_from_slice(&sect(b"mods", raw, mods.len()));
        b.extend_from_slice(&mods);
        b.extend_from_slice(&[0xcc; 64]);
        b
    }

    #[test]
    fn finds_the_prefix() {
        // autoreviewed: original kept
        for wide in [true, false] {
            let b = image(Some("(,gpt3)/boot/grub"), 24, wide);
            let (at, room, p) = efi_prefix(&b).unwrap().unwrap();
            assert_eq!((room, p.as_str()), (24, "(,gpt3)/boot/grub"));
            assert_eq!(&b[at..at + 7], b"(,gpt3)");
        }
        assert_eq!(efi_prefix(&image(None, 0, true)).unwrap(), None);
        assert_eq!(efi_prefix(b"not a PE file at all").unwrap(), None);
        assert_eq!(efi_prefix(&[]).unwrap(), None);
    }

    #[test]
    fn a_broken_module_list_is_an_error() {
        let mut b = image(Some("(,gpt3)/boot/grub"), 24, true);
        let (at, _, _) = efi_prefix(&b).unwrap().unwrap();
        b[at - 4..at].copy_from_slice(&4000u32.to_le_bytes());
        assert!(
            efi_prefix(&b)
                .unwrap_err()
                .contains("past the modules' end")
        );
    }

    /// `RustAudit1` HD1-04: a module-info offset past the modules' end (up to
    /// the top of the address space, or a 32-bit image's `u32::MAX`) is an
    /// error, not "no prefix", and never an add overflow; one past usize is
    /// the overflow error it was; one at the end is no modules, no prefix.
    #[test]
    fn a_huge_module_offset_is_an_error() {
        // autoreviewed: original kept
        let raw = 0x400usize;
        let mut b = image(Some("(,gpt3)/boot/grub"), 24, true);
        assert_eq!(u32_at(&b, raw), Some(MAGIC));
        let size = u64_at(&b, raw + 16).unwrap();
        for p in [
            raw + size as usize + 1,
            usize::MAX - 15,
            usize::MAX - 7,
            usize::MAX,
        ] {
            let off = (p - raw) as u64;
            b[raw + 8..raw + 16].copy_from_slice(&off.to_le_bytes());
            assert_eq!(
                efi_prefix(&b),
                Err(format!(
                    "the modules' offset ({off:#x}) is past their end ({size} bytes from the module info)"
                )),
                "{p:#x}"
            );
            assert!(matches!(plan(&b, "gpt5"), Err(e) if e.contains("is past their end")));
        }
        b[raw + 8..raw + 16].copy_from_slice(&size.to_le_bytes());
        assert_eq!(efi_prefix(&b), Ok(None));
        b[raw + 8..raw + 16].copy_from_slice(&(u64::MAX - 8).to_le_bytes());
        assert!(efi_prefix(&b).unwrap_err().contains("offset overflows"));
        let mut b = image(Some("(,gpt3)/boot/grub"), 24, false);
        let size = u32_at(&b, raw + 8).unwrap();
        b[raw + 4..raw + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            efi_prefix(&b),
            Err(format!(
                "the modules' offset (0xffffffff) is past their end ({size} bytes from the module info)"
            ))
        );
        assert_eq!(module_prefix(&b, usize::MAX - 3, usize::MAX), Ok(None));
        assert_eq!(module_prefix(&b, usize::MAX - 15, usize::MAX - 8), Ok(None));
    }

    const CORE_GPT3: &[u8] = include_bytes!("../../tests/fixtures/lzma/core-gpt3.img");
    const CORE_ROOT: &[u8] = include_bytes!("../../tests/fixtures/lzma/core-root.img");

    #[test]
    fn reads_a_core_img_prefix() {
        // autoreviewed: original kept
        assert_eq!(
            core_prefix(CORE_GPT3).unwrap().as_deref(),
            Some("(,gpt3)/@/boot/grub")
        );
        assert_eq!(
            core_prefix(CORE_ROOT).unwrap().as_deref(),
            Some("($root)/boot/grub")
        );
        // Not the whole file (the compressed part is found from its end), or not a core.img.
        assert!(core_prefix(&CORE_GPT3[..CORE_GPT3.len() - 1]).is_err());
        assert!(core_prefix(b"short").unwrap_err().contains("too short"));
        assert!(core_prefix(&[0u8; 4096]).is_err());
        let mut b = CORE_GPT3.to_vec();
        b[CORE_DISKBOOT + CORE_UNCOMPRESSED_SIZE..CORE_DISKBOOT + CORE_UNCOMPRESSED_SIZE + 4]
            .copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(core_prefix(&b).is_err());
        assert_eq!(
            numbered_partition("(,gpt3)/@/boot/grub").as_deref(),
            Some("gpt3")
        );
        assert_eq!(
            numbered_partition("(hd0,msdos12)/boot/grub").as_deref(),
            Some("msdos12")
        );
        assert_eq!(numbered_partition("($root)/boot/grub"), None);
        assert_eq!(numbered_partition("(,msdos1,bsd1)/boot/grub"), None);
        assert_eq!(numbered_partition("/boot/grub"), None);
    }

    /// guix15-bios's real core.img (GRUB 2.12 from Guix 1.5.0), not kept in
    /// the tree: `BKO_CORE_IMG=PATH cargo test real_core_img -- --ignored`.
    #[test]
    #[ignore = "needs BKO_CORE_IMG"]
    fn real_core_img() {
        let p = std::env::var("BKO_CORE_IMG").expect("BKO_CORE_IMG");
        let b = std::fs::read(&p).unwrap();
        let want =
            std::env::var("BKO_CORE_PREFIX").unwrap_or_else(|_| "(,gpt3)/@/boot/grub".into());
        assert_eq!(core_prefix(&b).unwrap().as_deref(), Some(want.as_str()));
    }

    #[test]
    fn the_partition_is_set() {
        // autoreviewed: original kept
        assert_eq!(
            with_partition("(,gpt3)/boot/grub", "gpt5").as_deref(),
            Some("(,gpt5)/boot/grub")
        );
        assert_eq!(
            with_partition("(,gpt3)/@/boot/grub", "gpt12").as_deref(),
            Some("(,gpt12)/@/boot/grub")
        );
        assert_eq!(
            with_partition("(hd0,msdos1)/boot/grub", "msdos2").as_deref(),
            Some("(hd0,msdos2)/boot/grub")
        );
        assert_eq!(with_partition("($root)/boot/grub", "gpt5"), None);
        assert_eq!(with_partition("/boot/grub", "gpt5"), None);
        assert_eq!(with_partition("(,msdos1,bsd1)/boot/grub", "gpt5"), None);
        assert_eq!(with_partition("(lvm/vg-root)/boot/grub", "gpt5"), None);
        assert_eq!(with_partition("(,gptx)/boot/grub", "gpt5"), None);
        assert!(valid_part("gpt5") && valid_part("msdos12"));
        assert!(
            !valid_part("gpt")
                && !valid_part("gpt05")
                && !valid_part("hd0")
                && !valid_part("gpt5;rm")
        );
    }

    #[test]
    fn plans_each_case() {
        // autoreviewed: original kept
        let b = image(Some("(,gpt3)/boot/grub"), 24, true);
        assert_eq!(
            plan(&b, "gpt3").unwrap(),
            Outcome::Same("(,gpt3)/boot/grub".into())
        );
        let Outcome::Rewrite {
            from,
            to,
            at,
            bytes,
        } = plan(&b, "gpt128").unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (from.as_str(), to.as_str(), bytes.len()),
            ("(,gpt3)/boot/grub", "(,gpt128)/boot/grub", 24)
        );
        assert_eq!(&bytes[19..], &[0u8; 5]);
        assert_eq!(&b[at..at + 3], b"(,g");
        assert_eq!(
            plan(&image(Some("($root)/boot/grub"), 24, true), "gpt5").unwrap(),
            Outcome::NotNumbered("($root)/boot/grub".into())
        );
        assert_eq!(
            plan(&image(None, 0, true), "gpt5").unwrap(),
            Outcome::NoPrefix
        );
        // "(,gpt3)/boot/grub" in exactly its room: a longer number has none.
        let tight = image(Some("(,gpt3)/boot/grub"), 18, true);
        assert!(
            plan(&tight, "gpt12")
                .unwrap_err()
                .contains("has room for 17 bytes")
        );
        assert!(matches!(
            plan(&tight, "gpt7").unwrap(),
            Outcome::Rewrite { .. }
        ));
    }

    #[test]
    fn rewrites_in_place_and_keeps_the_times() {
        // autoreviewed: original kept
        let d = std::env::temp_dir().join(format!("bko-grub-prefix-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (img, other, gone) = (
            d.join("grubx64.efi"),
            d.join("BOOTX64.EFI"),
            d.join("none.efi"),
        );
        let b = image(Some("(,gpt3)/boot/grub"), 24, true);
        std::fs::write(&img, &b).unwrap();
        std::fs::write(&other, b"MZ but nothing else").unwrap();
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        File::options()
            .write(true)
            .open(&img)
            .unwrap()
            .set_times(FileTimes::new().set_accessed(t).set_modified(t))
            .unwrap();
        let p = |x: &std::path::Path| x.to_string_lossy().into_owned();
        assert_eq!(main(&["gpt5".into(), p(&img), p(&other), p(&gone)]), 0);
        let after = std::fs::read(&img).unwrap();
        assert_eq!(after.len(), b.len());
        assert_eq!(efi_prefix(&after).unwrap().unwrap().2, "(,gpt5)/boot/grub");
        let diff: Vec<usize> = (0..b.len()).filter(|&i| b[i] != after[i]).collect();
        let (at, _, _) = efi_prefix(&b).unwrap().unwrap();
        assert!(
            diff.iter().all(|&i| i >= at && i < at + 24),
            "only the prefix's bytes change: {diff:?}"
        );
        assert_eq!(std::fs::metadata(&img).unwrap().modified().unwrap(), t);
        assert_eq!(std::fs::read(&other).unwrap(), b"MZ but nothing else");
        // Again: nothing to do, nothing written.
        assert_eq!(main(&["gpt5".into(), p(&img)]), 0);
        assert_eq!(std::fs::read(&img).unwrap(), after);
        assert_eq!(main(&["gpt05".into(), p(&img)]), 2);
        assert_eq!(main(&["gpt5".into()]), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
