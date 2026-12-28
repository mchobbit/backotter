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
    let mut b = Vec::with_capacity(before.len() as usize);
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
    use std::fs::{self, File, FileTimes};
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// Where `image` puts the PE header, and the mods section with the module
    /// info at its start.
    const PE: usize = 0x80;
    const INFO: usize = 0x400;

    fn le32(n: usize) -> [u8; 4] {
        u32::try_from(n).unwrap().to_le_bytes()
    }

    /// Overwrites B at AT with BYTES.
    fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
        b[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// B with BYTES at AT.
    fn with(b: &[u8], at: usize, bytes: &[u8]) -> Vec<u8> {
        let mut b = b.to_vec();
        put(&mut b, at, bytes);
        b
    }

    fn module(kind: u8, contents: &[u8]) -> Vec<u8> {
        [&[kind, 0, 0, 0], &le32(8 + contents.len()), contents].concat()
    }

    /// Where `image` puts the header of its mods section.
    fn mods_header(wide: bool) -> usize {
        PE + 24 + if wide { 240 } else { 224 } + 40
    }

    /// A GRUB EFI image as grub-mkimage lays one out: a PE file (WIDE: 64-bit)
    /// with .text and mods, that one the module info and MODULES; 64 bytes of
    /// something else follow.
    fn image(wide: bool, modules: &[u8]) -> Vec<u8> {
        // autorewritten
        let mut info = b"mimg".to_vec();
        if wide {
            info.extend([0; 4]);
            info.extend(24_u64.to_le_bytes());
            info.extend((24 + modules.len() as u64).to_le_bytes());
        } else {
            info.extend(le32(12));
            info.extend(le32(12 + modules.len()));
        }
        info.extend(modules);

        let mut b = vec![0; INFO];
        put(&mut b, 0, b"MZ");
        put(&mut b, 0x3c, &le32(PE));
        put(&mut b, PE, b"PE\0\0");
        put(&mut b, PE + 6, &[2, 0]);
        put(&mut b, PE + 20, &[if wide { 240 } else { 224 }, 0]);
        put(&mut b, PE + 24, &[0x0b, if wide { 2 } else { 1 }]);
        let mods = mods_header(wide);
        for (header, name, start, size) in [
            (mods - 40, &b".text"[..], 0x200, 0x100),
            (mods, b"mods", INFO, info.len()),
        ] {
            put(&mut b, header, name);
            put(&mut b, header + 16, &le32(size));
            put(&mut b, header + 20, &le32(start));
        }
        [b, info, vec![0xcc; 64]].concat()
    }

    /// An image with an ELF module (24 bytes), then PREFIX in ROOM bytes.
    fn image_with_prefix(wide: bool, prefix: &str, room: usize) -> Vec<u8> {
        let mut contents = prefix.as_bytes().to_vec();
        contents.resize(room, 0);
        let modules = [module(0, &b"\x7fELF".repeat(4)), module(3, &contents)];
        image(wide, &modules.concat())
    }

    /// The usual image: Guix's prefix, with room for 6 bytes more.  Its
    /// string is at `PREFIX_AT`, its mods section 80 bytes long.
    fn guix_image() -> Vec<u8> {
        image_with_prefix(true, "(,gpt3)/boot/grub", 24)
    }
    const PREFIX_AT: usize = INFO + 24 + 24 + 8;

    /// What a prefix is found as.
    fn found(at: usize, room: usize, prefix: &str) -> (usize, usize, String) {
        (at, room, prefix.into())
    }

    #[test]
    fn finds_the_prefix() {
        // autorewritten
        let prefix = "(,gpt3)/boot/grub";
        assert_eq!(
            efi_prefix(&guix_image()),
            Ok(Some(found(PREFIX_AT, 24, prefix)))
        );
        assert_eq!(
            efi_prefix(&image_with_prefix(false, prefix, 18)),
            Ok(Some(found(INFO + 12 + 24 + 8, 18, prefix)))
        );
        assert_eq!(efi_prefix(&image(true, &module(0, b"ELF"))), Ok(None));
        assert_eq!(efi_prefix(&image(true, b"")), Ok(None));
    }

    #[test]
    fn another_file_has_no_prefix() {
        // autorewritten
        assert_eq!(efi_prefix(b"not a PE file at all"), Ok(None));
        for wide in [true, false] {
            let b = image_with_prefix(wide, "(,gpt3)/boot/grub", 24);
            let whole = efi_prefix(&b);
            assert!(matches!(whole, Ok(Some(_))));
            let mods = mods_header(wide);
            let section_end = b.len() - 64;
            for len in 0..section_end {
                assert_eq!(efi_prefix(&b[..len]), Ok(None), "cut to {len} bytes");
            }
            assert_eq!(efi_prefix(&b[..section_end]), whole);
            for (why, at, bytes) in [
                ("no MZ", 0, &b"MY"[..]),
                ("PE header past the file", 0x3c, &[0xff; 4]),
                ("no PE", PE, b"PE\0\x01"),
                ("mods is past the table's sections", PE + 6, &[1, 0]),
                ("neither PE32+ nor PE32", PE + 24, &[0x07, 0x01]),
                ("a longer name", mods, b"mods1"),
                ("the first mods section counts", mods - 40, b"mods\0"),
                (
                    "a section past the file",
                    mods + 16,
                    &le32(b.len() - INFO + 1),
                ),
                ("a section past any file", mods + 16, &[0xff; 4]),
                ("no module info", INFO, b"mimG"),
            ] {
                assert_eq!(efi_prefix(&with(&b, at, bytes)), Ok(None), "{why}");
            }
            for (why, at, bytes) in [
                ("junk after the name's NUL", mods, &b"mods\0xyz"[..]),
                (
                    "a section to the file's end",
                    mods + 16,
                    &le32(b.len() - INFO),
                ),
            ] {
                assert_eq!(efi_prefix(&with(&b, at, bytes)), whole, "{why}");
            }
        }
    }

    #[test]
    fn a_broken_module_info_is_an_error() {
        // autorewritten
        let b = guix_image();
        let size = |n: u64| with(&b, INFO + 16, &n.to_le_bytes());
        let error = |b: &[u8]| efi_prefix(b).unwrap_err();
        assert_eq!(
            error(&size(81)),
            "the modules (81 bytes) run past the mods section (80 bytes)"
        );
        assert_eq!(error(&size(u64::MAX)), "the modules' size overflows");
        // Of a bad size and a bad offset, the size is told.
        let both = with(&size(81), INFO + 8, &[0xff; 8]);
        assert!(error(&both).contains("run past the mods section"));

        // The info itself may run past its section, but not past the file.
        for (wide, info_len) in [(true, 24), (false, 12)] {
            let b = image_with_prefix(wide, "(,gpt3)/boot/grub", 24);
            let no_size = with(&b, mods_header(wide) + 16, &[0; 4]);
            for len in 4..info_len {
                assert_eq!(
                    error(&no_size[..INFO + len]),
                    "the module info is cut short"
                );
            }
            assert!(error(&no_size[..INFO + info_len]).contains("the mods section (0 bytes)"));
        }
    }

    /// `RustAudit1` HD1-04: a module-info offset past the modules' end (up to
    /// the top of the address space, or a 32-bit image's `u32::MAX`) is an
    /// error, not "no prefix", and never an add overflow; one past usize is
    /// the overflow error it was; one at the end is no modules, no prefix.
    #[test]
    fn a_huge_module_offset_is_an_error() {
        // autorewritten
        let b = guix_image();
        let offset = |n: u64| with(&b, INFO + 8, &n.to_le_bytes());
        let top = u64::MAX - INFO as u64;
        for n in [81, top - 15, top - 7, top] {
            let why = format!(
                "the modules' offset ({n:#x}) is past their end (80 bytes from the module info)"
            );
            assert_eq!(efi_prefix(&offset(n)), Err(why.clone()));
            assert_eq!(plan(&offset(n), "gpt5"), Err(why));
        }
        assert_eq!(efi_prefix(&offset(80)), Ok(None));
        for n in [top + 1, u64::MAX] {
            assert_eq!(
                efi_prefix(&offset(n)),
                Err("the modules' offset overflows".into())
            );
        }
        let narrow = image_with_prefix(false, "(,gpt3)/boot/grub", 24);
        assert_eq!(
            efi_prefix(&with(&narrow, INFO + 4, &[0xff; 4])),
            Err("the modules' offset (0xffffffff) is past their end (68 bytes from the module info)".into())
        );
        for (p, end) in [
            (usize::MAX - 3, usize::MAX),
            (usize::MAX - 15, usize::MAX - 8),
            (9, 8),
        ] {
            assert_eq!(module_prefix(&b, p, end), Ok(None));
        }
    }

    #[test]
    fn the_first_prefix_module_counts() {
        // autorewritten
        let all = |b: &[u8]| module_prefix(b, 0, b.len());
        let two = [
            module(1, b"x"),
            module(3, b"/one\0\xff\xff"),
            module(3, b"/two\0"),
        ]
        .concat();
        assert_eq!(all(&two), Ok(Some(found(17, 7, "/one"))));
        assert_eq!(all(&module(3, b"\0")), Ok(Some(found(8, 1, ""))));
        // Up to 7 bytes after the last module are no module, and no error.
        for extra in 0..8 {
            let b = [module(1, b"x"), vec![0; extra]].concat();
            assert_eq!(all(&b), Ok(None), "{extra} bytes");
        }
    }

    #[test]
    fn a_broken_module_list_is_an_error() {
        // autorewritten
        let error = |b: &[u8]| module_prefix(b, 0, b.len()).unwrap_err();
        // Whatever the module's type.
        for kind in [0, 3] {
            for size in [0, 7, 23, usize::try_from(u32::MAX).unwrap()] {
                let second = with(&module(kind, b"/boot\0"), 4, &le32(size));
                assert_eq!(
                    error(&[module(1, b"ELF!"), second].concat()),
                    format!("a module header at 0xc has size {size}, past the modules' end")
                );
            }
        }
        // Seen before a good prefix module after it.
        let broken = with(&module(0, b"ELF!"), 4, &le32(7));
        assert_eq!(
            error(&[module(1, b"ELF!"), broken, module(3, b"/boot\0")].concat()),
            "a module header at 0xc has size 7, past the modules' end"
        );
        for contents in [&b""[..], b"/boot", b"\xff"] {
            assert_eq!(
                error(&module(3, contents)),
                "the prefix has no NUL in its module"
            );
        }
        assert_eq!(error(&module(3, b"/b\xff\0")), "the prefix isn't UTF-8");
        let b = with(&guix_image(), PREFIX_AT - 4, &le32(33));
        assert!(
            efi_prefix(&b)
                .unwrap_err()
                .contains("past the modules' end")
        );
    }

    const CORE_GPT3: &[u8] = include_bytes!("../../tests/fixtures/lzma/core-gpt3.img");
    const CORE_ROOT: &[u8] = include_bytes!("../../tests/fixtures/lzma/core-root.img");

    /// The offsets in a core.img of its three sizes.
    const COMPRESSED: usize = 0x208;
    const UNCOMPRESSED: usize = 0x20c;
    const REDUNDANCY: usize = 0x210;

    /// The smallest core.img around STREAM, which decodes to SIZE bytes: the
    /// compressed part starts right after the header, 5 bytes follow it.
    fn core(stream: &[u8], size: usize) -> Vec<u8> {
        let mut b = vec![0; 0x220];
        put(&mut b, COMPRESSED, &le32(stream.len()));
        put(&mut b, UNCOMPRESSED, &le32(size));
        put(&mut b, REDUNDANCY, &le32(5));
        [&b, stream, b"redun"].concat()
    }

    #[test]
    fn reads_a_core_img_prefix() {
        let prefix = |b: &[u8]| core_prefix(b).unwrap().unwrap();
        assert_eq!(prefix(CORE_GPT3), "(,gpt3)/@/boot/grub");
        assert_eq!(prefix(CORE_ROOT), "($root)/boot/grub");
    }

    /// By Python's `lzma.compress` (raw, lc=3 lp=0 pb=2), 1024 bytes: "mi";
    /// from offset 2 four "mimg" that aren't the module info, each with what
    /// would be a wrong answer; at offset 87 the info with "(,gpt3)/g";
    /// another with "(,gpt4)/g"; NULs.  The four: a module of size 4;
    /// "(,gpt7)", its modules past the end; "(,gpt8)", its modules' offset 9,
    /// inside the info; no modules.
    const DECOYS: &[u8] = b"\x00\x36\x9a\x5d\x04\xce\x0b\xfd\x70\xc8\x4d\xe5\x8c\x6e\x50\xe2\
        \x1a\x73\x2e\x46\x9e\x18\xeb\x7a\x40\x7d\x34\x6a\xff\x08\xbf\x8f\x2d\xca\x99\x2b\xaf\x3f\
        \x29\x74\x02\xec\x32\xe5\xc2\xce\x07\x64\xb8\x6c\x9f\x01\xad\x13\xea\xac\xf1\xdf\x33\x14\
        \x9f\x15\x64\x88\x2d\x39\xdb\xff\xff\xf6\x34\x40\x00";

    #[test]
    fn a_core_img_is_searched_for_its_module_info() {
        assert_eq!(
            core_prefix(&core(DECOYS, 1024)),
            Ok(Some("(,gpt3)/g".into()))
        );
        // Decoded only up to that info's magic, or into its fields or modules.
        for size in [87, 91, 95, 99, 116] {
            assert_eq!(core_prefix(&core(DECOYS, size)), Ok(None), "{size} bytes");
        }
    }

    #[test]
    fn a_file_that_is_no_core_img_is_an_error() {
        // autorewritten
        let error = |b: &[u8]| core_prefix(b).unwrap_err();
        assert_eq!(
            error(&[0; 531]),
            "531 bytes: too short for a GRUB i386-pc core.img"
        );
        assert_eq!(
            error(&[0; 532]),
            "not a GRUB i386-pc core.img: its header's sizes (compressed 0, uncompressed 0, redundancy 0) don't fit its 532 bytes"
        );
        let good = core(DECOYS, 1024);
        let mut short = good.clone();
        short.remove(0x21f);
        assert!(error(&short).contains("(compressed 73, uncompressed 1024, redundancy 5)"));
        for (at, size) in [
            (COMPRESSED, 0),
            (COMPRESSED, 74),
            (COMPRESSED, 0xffff_ffff),
            (UNCOMPRESSED, 0),
            (UNCOMPRESSED, (16 << 20) + 1),
            (UNCOMPRESSED, 0xffff_ffff),
            (REDUNDANCY, 6),
            (REDUNDANCY, 0xffff_ffff),
        ] {
            let b = with(&good, at, &le32(size));
            assert!(
                error(&b).contains("don't fit its 622 bytes"),
                "{at:#x} {size}"
            );
        }
        // 16 MiB is let through, to a stream that doesn't hold them.
        let b = with(&good, UNCOMPRESSED, &le32(16 << 20));
        assert!(error(&b).starts_with("its compressed kernel and modules: "));
        // The compressed part is found from the end: the file must be whole.
        assert!(core_prefix(&CORE_GPT3[..CORE_GPT3.len() - 1]).is_err());
    }

    /// guix15-bios's real core.img (GRUB 2.12 from Guix 1.5.0), not kept in
    /// the tree: `BKO_CORE_IMG=PATH cargo test real_core_img -- --ignored`.
    #[test]
    #[ignore = "needs BKO_CORE_IMG"]
    fn real_core_img() {
        let path = std::env::var("BKO_CORE_IMG").expect("BKO_CORE_IMG");
        let want =
            std::env::var("BKO_CORE_PREFIX").unwrap_or_else(|_| "(,gpt3)/@/boot/grub".into());
        assert_eq!(core_prefix(&fs::read(path).unwrap()), Ok(Some(want)));
    }

    #[test]
    fn the_partition_is_set() {
        // autorewritten
        for (prefix, old, new, want) in [
            ("(,gpt3)/boot/grub", "gpt3", "gpt5", "(,gpt5)/boot/grub"),
            (
                "(,gpt3)/@/boot/grub",
                "gpt3",
                "gpt12",
                "(,gpt12)/@/boot/grub",
            ),
            (
                "(hd0,msdos12)/boot",
                "msdos12",
                "msdos2",
                "(hd0,msdos2)/boot",
            ),
            ("(hd$,gpt1)", "gpt1", "gpt2", "(hd$,gpt2)"),
            ("(,gpt1)/a)(,b", "gpt1", "gpt2", "(,gpt2)/a)(,b"),
            // No number that GRUB gives, but by number all the same.
            ("(,gpt0)/g", "gpt0", "gpt2", "(,gpt2)/g"),
            ("(,gpt03)/g", "gpt03", "gpt3", "(,gpt3)/g"),
            (
                "(,gpt99999999999999999999)/g",
                "gpt99999999999999999999",
                "gpt2",
                "(,gpt2)/g",
            ),
        ] {
            assert_eq!(numbered_partition(prefix).as_deref(), Some(old), "{prefix}");
            assert_eq!(
                with_partition(prefix, new).as_deref(),
                Some(want),
                "{prefix}"
            );
        }
        for prefix in [
            "",
            "/boot/grub",
            "x(,gpt3)/boot/grub",
            "(,gpt3/boot/grub",
            "($root)/boot/grub",
            "($root,gpt3)/boot/grub",
            "(lvm/vg-root)/boot/grub",
            "(,msdos1,bsd1)/boot/grub",
            "(hd0,msdos1,msdos5)/boot/grub",
            "(,gpt)/boot/grub",
            "(,gptx)/boot/grub",
            "(,gpt3x)/boot/grub",
            "(,GPT3)/boot/grub",
            "(,3)/boot/grub",
        ] {
            assert_eq!(numbered_partition(prefix), None, "{prefix}");
            assert_eq!(with_partition(prefix, "gpt5"), None, "{prefix}");
        }
    }

    #[test]
    fn a_part_is_a_table_and_a_number() {
        for part in ["gpt5", "gpt10", "msdos12"] {
            assert!(valid_part(part), "{part}");
        }
        for part in [
            "", "gpt", "msdos", "gpt0", "gpt05", "hd0", "5", "gpt5;rm", "gpt 5", "GPT5",
        ] {
            assert!(!valid_part(part), "{part}");
        }
    }

    #[test]
    fn plans_each_case() {
        // autorewritten
        let rewrite = |from: &str, to: &str, bytes: &[u8]| {
            Ok(Outcome::Rewrite {
                from: from.into(),
                to: to.into(),
                at: PREFIX_AT,
                bytes: bytes.into(),
            })
        };
        let from = "(,gpt3)/boot/grub";
        let b = guix_image();
        assert_eq!(plan(&b, "gpt3"), Ok(Outcome::Same(from.into())));
        assert_eq!(
            plan(&b, "gpt128"),
            rewrite(
                from,
                "(,gpt128)/boot/grub",
                b"(,gpt128)/boot/grub\0\0\0\0\0"
            )
        );
        assert_eq!(
            plan(&image_with_prefix(true, "($root)/boot/grub", 24), "gpt5"),
            Ok(Outcome::NotNumbered("($root)/boot/grub".into()))
        );
        assert_eq!(plan(&image(true, b""), "gpt5"), Ok(Outcome::NoPrefix));
        // Room for as long a prefix, and no more.
        let tight = image_with_prefix(true, from, 18);
        assert_eq!(
            plan(&tight, "gpt7"),
            rewrite(from, "(,gpt7)/boot/grub", b"(,gpt7)/boot/grub\0")
        );
        assert_eq!(
            plan(&tight, "gpt12"),
            Err("the prefix (,gpt3)/boot/grub has room for 17 bytes, and (,gpt12)/boot/grub needs 18".into())
        );
        // A shorter one leaves nothing of the old, nor of what was behind it.
        let junk = image_with_prefix(true, "(,gpt03)/g\0junk", 15);
        assert_eq!(
            plan(&junk, "gpt3"),
            rewrite("(,gpt03)/g", "(,gpt3)/g", b"(,gpt3)/g\0\0\0\0\0\0")
        );
    }

    /// An empty folder of this process's own for the test NAME.
    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bko-grub-prefix-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The exit status of `grub-prefix PART FILES`.
    fn run(part: &str, files: &[&Path]) -> u8 {
        let mut args = vec![part.to_string()];
        args.extend(files.iter().map(|f| f.to_str().unwrap().to_string()));
        main(&args)
    }

    /// Sets PATH's access and modification time; gives them back.
    fn age(path: &Path) -> (SystemTime, SystemTime) {
        let accessed = UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_789);
        let modified = UNIX_EPOCH + Duration::new(1_700_000_000, 987_654_321);
        let times = FileTimes::new()
            .set_accessed(accessed)
            .set_modified(modified);
        let file = File::options().write(true).open(path).unwrap();
        file.set_times(times).unwrap();
        (accessed, modified)
    }

    #[test]
    fn rewrites_in_place_and_keeps_the_times() {
        // autorewritten
        let dir = folder("rewrite");
        let (img, link) = (dir.join("grubx64.efi"), dir.join("link.efi"));
        let b = guix_image();
        fs::write(&img, &b).unwrap();
        fs::hard_link(&img, &link).unwrap();
        let times = age(&img);
        let inode = fs::metadata(&img).unwrap().ino();

        assert_eq!(run("gpt5", &[&img]), 0);
        // The times first: reading the file may set the access time.
        let meta = fs::metadata(&img).unwrap();
        assert_eq!((meta.accessed().unwrap(), meta.modified().unwrap()), times);
        assert_eq!(meta.ino(), inode);
        let after = with(&b, PREFIX_AT, b"(,gpt5)");
        assert!(fs::read(&img).unwrap() == after, "only the number changes");
        assert!(fs::read(&link).unwrap() == after, "the link's file too");

        // Again: nothing to do, nothing written.
        assert_eq!(run("gpt5", &[&img]), 0);
        assert!(fs::read(&img).unwrap() == after);
        assert_eq!(fs::metadata(&img).unwrap().modified().unwrap(), times.1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_is_no_grub_image_is_left() {
        // autorewritten
        let dir = folder("left");
        let (other, root) = (dir.join("BOOTX64.EFI"), dir.join("root.efi"));
        fs::write(&other, b"MZ but nothing else").unwrap();
        let searched = image_with_prefix(true, "($root)/boot/grub", 24);
        fs::write(&root, &searched).unwrap();
        // GRUB images but for their length: 64 MiB is read, a byte more isn't.
        let (large, larger) = (dir.join("large.efi"), dir.join("larger.efi"));
        for (path, len) in [(&large, 64 << 20), (&larger, (64 << 20) + 1)] {
            fs::write(path, guix_image()).unwrap();
            let file = File::options().write(true).open(path).unwrap();
            file.set_len(len).unwrap();
        }
        let files = [&other, &root, &large, &larger, &dir, &dir.join("none.efi")];
        assert_eq!(run("gpt5", &files.map(PathBuf::as_path)), 0);
        assert_eq!(fs::read(&other).unwrap(), b"MZ but nothing else");
        assert!(fs::read(&root).unwrap() == searched);
        assert!(!dir.join("none.efi").exists());
        for (path, prefix) in [(&large, b"(,gpt5)"), (&larger, b"(,gpt3)")] {
            let mut start = vec![0; PREFIX_AT + 7];
            File::open(path).unwrap().read_exact(&mut start).unwrap();
            assert_eq!(&start[PREFIX_AT..], prefix, "{}", path.display());
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_file_is_unchanged_and_the_next_ones_are_done() {
        // autorewritten
        let dir = folder("failed");
        let (broken, tight, good) = (dir.join("broken"), dir.join("tight"), dir.join("good"));
        let broken_image = with(&guix_image(), PREFIX_AT - 4, &[0; 4]);
        let tight_image = image_with_prefix(true, "(,gpt3)/boot/grub", 18);
        fs::write(&broken, &broken_image).unwrap();
        fs::write(&tight, &tight_image).unwrap();
        // A path through a file is an error, not a file that isn't there.
        for failing in [&broken, &tight, &broken.join("x")] {
            fs::write(&good, guix_image()).unwrap();
            assert_eq!(run("gpt12", &[failing, &good]), 1, "{}", failing.display());
            let prefix = efi_prefix(&fs::read(&good).unwrap());
            assert_eq!(prefix, Ok(Some(found(PREFIX_AT, 24, "(,gpt12)/boot/grub"))));
        }
        assert!(fs::read(&broken).unwrap() == broken_image);
        assert!(fs::read(&tight).unwrap() == tight_image);

        assert_eq!(run("gpt12", &[&broken, &tight]), 1);

        // Wrong arguments: not even the good file is touched.
        fs::write(&good, guix_image()).unwrap();
        assert_eq!(run("gpt05", &[&good]), 2);
        assert_eq!(run("gpt5", &[]), 2);
        assert_eq!(main(&[]), 2);
        assert!(fs::read(&good).unwrap() == guix_image());
        fs::remove_dir_all(&dir).unwrap();
    }
}
