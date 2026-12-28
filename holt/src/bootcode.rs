//! What boot code sits in a disk's first sector (the MBR's 440 bytes of
//! code), and, for GRUB, where its core image is and whether it's there.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::bytes::{ByteSource, contains, hex, is_zero, le64, sub, u8_at};
use crate::json::{Obj, Value};

/// Which boot code a sector holds; the report writes it by [`BootKind::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootKind {
    /// No code: the 440 bytes are all zero, or the sector is too short to
    /// hold them.
    None,
    Grub2,
    GrubLegacy,
    Syslinux,
    Lilo,
    /// isolinux's code for an ISO image written to a disk.
    Isohybrid,
    Windows,
    /// Code, but none of the above.
    Unknown,
}

impl BootKind {
    /// The name the report writes.
    pub fn as_str(self) -> &'static str {
        // autorewritten
        match self {
            Self::None => "none",
            Self::Grub2 => "grub2",
            Self::GrubLegacy => "grub-legacy",
            Self::Syslinux => "syslinux",
            Self::Lilo => "lilo",
            Self::Isohybrid => "isohybrid",
            Self::Windows => "windows",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for BootKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<BootKind> for Value {
    fn from(kind: BootKind) -> Self {
        Self::from(kind.as_str())
    }
}

/// What [`identify`] reads from a boot sector.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BootCode {
    pub kind: BootKind,
    /// GRUB 2: the LBA boot.img loads core.img's first sector from.
    pub grub_core_lba: Option<u64>,
    /// GRUB 2: the BIOS drive number it boots from (0xff: whatever the BIOS
    /// passed in).
    pub grub_boot_drive: Option<u8>,
    /// The first 16 bytes of the code in hex; empty if the sector is too short.
    pub first_bytes: String,
}

/// Identifies the code in the first 440 bytes of a boot sector.
pub(crate) fn identify(sector: &[u8]) -> BootCode {
    // autorewritten
    // All 440 bytes or none: a sector cut short has no code.
    let code = sub(sector, 0, 440);
    let kind = kind_of(code);
    let is_grub2 = kind == BootKind::Grub2;
    BootCode {
        kind,
        grub_core_lba: is_grub2.then(|| le64(code, 0x5c)),
        grub_boot_drive: is_grub2.then(|| u8_at(code, 0x64)),
        first_bytes: hex(sub(code, 0, 16)),
    }
}

/// Which loader `code` is, by the bytes and messages it carries.  The order
/// matters: some loaders share a message, and the first match wins.
fn kind_of(code: &[u8]) -> BootKind {
    // autorewritten
    let has = |message: &[u8]| contains(code, message);

    if is_zero(code) {
        BootKind::None
    } else if sub(code, 6, 4) == b"LILO" {
        // LILO's first stage (first.S): cli, a short jump over its header, the
        // header's size word, then "LILO" at offset 6 and its version (24.2 is
        // 0x18 0x02).  Read from the two first stages Slackware 15.0's
        // /sbin/lilo (24.2) carries; it has no strings to go by.
        BootKind::Lilo
    } else if has(b"GRUB ") && has(b"Geom") {
        // GRUB Legacy's stage1 keeps its version (3.2) right after the BPB;
        // GRUB 2's boot.img jumps further, past its own data at 0x5a.
        if code.starts_with(&[0xeb, 0x48]) && sub(code, 0x3e, 2) == [3, 2] {
            BootKind::GrubLegacy
        } else {
            BootKind::Grub2
        }
    } else if has(b"isolinux.bin missing or corrupt") {
        BootKind::Isohybrid
    } else if has(b"Missing operating system.") || has(b"Operating system load error") {
        // With its dot, the first message is syslinux's; Windows has none.
        BootKind::Syslinux
    } else if has(b"Invalid partition table") && has(b"Missing operating system") {
        BootKind::Windows
    } else {
        BootKind::Unknown
    }
}

/// The name of the loader in a partition's first sector: GRUB ("grub-install
/// --force" onto a partition, or a chainloaded setup) or syslinux.  None for
/// everything else: there the first sector is filesystem data or a FAT/NTFS
/// boot stub.
pub(crate) fn partition_boot_code(src: &dyn ByteSource) -> Option<&'static str> {
    match identify(&src.read_at(0, 512)).kind {
        kind @ (BootKind::Grub2 | BootKind::GrubLegacy | BootKind::Syslinux) => Some(kind.as_str()),
        _ => None,
    }
}

/// Whether the sector at `lba` looks like GRUB 2's diskboot.img, the first
/// sector of core.img.
pub(crate) fn grub_core_present(src: &dyn ByteSource, lba: u64, ss: u64) -> bool {
    // The LBA is the disk's word: it may point past any disk there is.
    let Some(offset) = lba.checked_mul(ss) else {
        return false;
    };
    let sector = src.read_at(offset, 512);
    contains(&sector, b"loading") && contains(&sector, b"Geom")
}

/// How much of the gap between the MBR and the first partition holds anything
/// (GRUB's core, or another loader's).  None if there is no gap.
fn post_mbr_gap(src: &dyn ByteSource, ss: u64, first_partition_lba: u64) -> Option<Obj> {
    // autorewritten
    let sectors = first_partition_lba.saturating_sub(1);
    // The gap can be most of a disk: only its first MiB is read.
    let searched = sectors.min((1 << 20) / ss);
    if searched == 0 {
        return None;
    }
    let gap = src.read_at(ss, (searched * ss) as usize);
    let nonzero = gap.chunks(ss as usize).filter(|s| !is_zero(s)).count();
    Some(
        Obj::new()
            .set("sectors", sectors)
            .set("nonzero_sectors_in_first_mib", nonzero),
    )
}

impl BootCode {
    /// JSON for a disk's boot code.  `first_partition_lba` ends the room after
    /// the MBR, where GRUB embeds core.img on MBR disks.  Without the disk
    /// itself (`src`), `grub_core_present` is null and `post_mbr_gap` left out.
    pub(crate) fn to_json(
        &self,
        src: Option<&dyn ByteSource>,
        ss: u64,
        first_partition_lba: Option<u64>,
    ) -> Value {
        // autorewritten
        let mut o = Obj::new()
            .set("kind", self.kind)
            .set("first_bytes", &self.first_bytes);
        if let Some(lba) = self.grub_core_lba {
            let drive = self.grub_boot_drive.map(|d| format!("0x{d:02x}"));
            let present = src.map(|src| grub_core_present(src, lba, ss));
            let in_gap = lba > 0 && first_partition_lba.is_some_and(|first| lba < first);
            o.put("grub_core_lba", lba);
            o.put("grub_boot_drive", drive);
            o.put("grub_core_present", present);
            o.put(
                "grub_core_in",
                if in_gap { "post-mbr-gap" } else { "partition" },
            );
        }
        if let (Some(src), Some(first)) = (src, first_partition_lba) {
            o.put_some("post_mbr_gap", post_mbr_gap(src, ss, first));
        }
        o.build()
    }
}

#[cfg(test)]
pub(crate) mod samples {
    /// A sector shaped like GRUB 2's boot.img: jump to 0x65, kernel sector
    /// at 0x5c, boot drive at 0x64, and its message strings.
    pub(crate) fn grub2_boot_img(core_lba: u64) -> Vec<u8> {
        let mut s = vec![0u8; 512];
        s[0] = 0xeb;
        s[1] = 0x63;
        s[2] = 0x90;
        s[0x5c..0x64].copy_from_slice(&core_lba.to_le_bytes());
        s[0x64] = 0xff;
        s[0x65..0x70].copy_from_slice(&[
            0xfa, 0x90, 0x90, 0xf6, 0xc2, 0x80, 0x74, 0x05, 0xf6, 0xc2, 0x70,
        ]);
        let msg = b"GRUB \0Geom\0Hard Disk\0Read\0 Error\r\n\0";
        s[0x180..0x180 + msg.len()].copy_from_slice(msg);
        s[510] = 0x55;
        s[511] = 0xaa;
        s
    }

    /// The start of LILO 24.2's first stage as Slackware 15.0's /sbin/lilo
    /// writes it to the MBR: cli, jmp, size, "LILO", version 24.2.
    pub(crate) fn lilo_first_stage() -> Vec<u8> {
        let mut s = vec![0u8; 512];
        s[..16].copy_from_slice(&[
            0xfa, 0xeb, 0x31, 0x13, 0, 0, b'L', b'I', b'L', b'O', 0x18, 0x02, 0x10, 0, 0x01, 0,
        ]);
        s[0x1c..0x20].copy_from_slice(&[0x5e, 0xac, 0x08, 0xc0]);
        s[510] = 0x55;
        s[511] = 0xaa;
        s
    }

    pub(crate) fn grub2_diskboot_img() -> Vec<u8> {
        let mut s = vec![0u8; 512];
        s[0] = 0x52;
        let msg = b"loading\0.\0\r\n\0Geom\0Read\0 Error\0";
        s[0x100..0x100 + msg.len()].copy_from_slice(msg);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;
    use crate::bytes::MemSource;

    #[test]
    fn kind_names() {
        // RustAudit1 H2-07: the names the report writes, unchanged.
        let all = [
            BootKind::None,
            BootKind::Grub2,
            BootKind::GrubLegacy,
            BootKind::Syslinux,
            BootKind::Lilo,
            BootKind::Isohybrid,
            BootKind::Windows,
            BootKind::Unknown,
        ];
        let names: Vec<&str> = all.iter().map(|k| k.as_str()).collect();
        assert_eq!(
            names,
            [
                "none",
                "grub2",
                "grub-legacy",
                "syslinux",
                "lilo",
                "isohybrid",
                "windows",
                "unknown"
            ]
        );
        assert_eq!(
            Value::from(BootKind::GrubLegacy),
            Value::from("grub-legacy")
        );
        assert_eq!(BootKind::Lilo.to_string(), "lilo");
        assert_eq!(
            partition_boot_code(&MemSource(grub2_boot_img(1))),
            Some("grub2")
        );
        assert_eq!(partition_boot_code(&MemSource(vec![0u8; 512])), None);
    }

    #[test]
    fn empty_and_unknown() {
        assert_eq!(identify(&[0u8; 512]).kind, BootKind::None);
        assert_eq!(identify(&[]).kind, BootKind::None);
        let mut s = vec![0u8; 512];
        s[0] = 0x33;
        s[1] = 0xc0;
        let b = identify(&s);
        assert_eq!(b.kind, BootKind::Unknown);
        assert_eq!(b.first_bytes, "33c00000000000000000000000000000");
        // The partition table and signature don't count as code.
        let mut t = vec![0u8; 512];
        t[446..].fill(0x11);
        assert_eq!(identify(&t).kind, BootKind::None);
    }

    #[test]
    fn grub2() {
        let b = identify(&grub2_boot_img(1));
        assert_eq!(b.kind, BootKind::Grub2);
        assert_eq!(b.grub_core_lba, Some(1));
        assert_eq!(b.grub_boot_drive, Some(0xff));
        assert!(b.first_bytes.starts_with("eb6390"));
    }

    /// Mageia 10's real boot.img (docs/design/mageia.md, F10), not kept here
    /// (as `grubprefix.rs`'s `real_core_img`): `grub2`, as the package has it
    /// and as grub2-install leaves it on a hard disk (its jump over the drive
    /// check made two nops, with a disk signature and a partition table).
    /// The sample agrees with it wherever `identify` looks.  From the DVD's
    /// grub2-2.12-15.mga10.x86_64.rpm, /usr/lib/grub/i386-pc/boot.img:
    /// `BKO_MAGEIA_BOOT_IMG=FILE cargo test mageia_real -- --ignored`.
    #[test]
    #[ignore = "needs BKO_MAGEIA_BOOT_IMG"]
    fn mageia_real_boot_img() {
        let path = std::env::var("BKO_MAGEIA_BOOT_IMG").expect("BKO_MAGEIA_BOOT_IMG");
        let real = std::fs::read(path).unwrap();
        assert_eq!(real.len(), 512);
        let mut installed = real.clone();
        assert_eq!(installed[0x66..0x68], [0xeb, 0x05]);
        installed[0x66..0x68].fill(0x90);
        installed[440..444].fill(0x3a);
        installed[446..462].fill(0x11);
        for s in [&real, &installed] {
            let b = identify(s);
            assert_eq!(b.kind, BootKind::Grub2);
            assert_eq!(b.grub_core_lba, Some(1));
            assert_eq!(b.grub_boot_drive, Some(0xff));
            assert_eq!(b.first_bytes, "eb639000000000000000000000000000");
            assert_eq!(partition_boot_code(&MemSource(s.clone())), Some("grub2"));
        }
        let sample = grub2_boot_img(1);
        for r in [0..3, 0x3e..0x40, 0x5c..0x65, 0x180..0x1a2] {
            assert_eq!(sample[r.clone()], real[r.clone()], "{r:?}");
        }
        assert_eq!(sample[0x65..0x68], installed[0x65..0x68]);
    }

    #[test]
    fn grub_legacy() {
        let mut s = vec![0u8; 512];
        s[0] = 0xeb;
        s[1] = 0x48;
        s[2] = 0x90;
        s[0x3e] = 3;
        s[0x3f] = 2;
        let msg = b"GRUB \0Geom\0Hard Disk\0Read\0 Error\0";
        s[0x17e..0x17e + msg.len()].copy_from_slice(msg);
        assert_eq!(identify(&s).kind, BootKind::GrubLegacy);
    }

    #[test]
    fn other_loaders() {
        let with = |m: &[u8]| {
            let mut s = vec![0u8; 512];
            s[0] = 0xfa;
            s[0x100..0x100 + m.len()].copy_from_slice(m);
            identify(&s).kind
        };
        assert_eq!(
            with(b"Missing operating system.\r\n\0Operating system load error.\r\n"),
            BootKind::Syslinux
        );
        assert_eq!(
            with(b"isolinux.bin missing or corrupt.\r\n"),
            BootKind::Isohybrid
        );
        assert_eq!(with(b"Invalid partition table\0Error loading operating system\0Missing operating system"), BootKind::Windows);
        // Strings past the 440 bytes of code are not code.
        let mut s = vec![0u8; 512];
        s[0] = 1;
        s[446..446 + 5].copy_from_slice(b"GRUB ");
        assert_eq!(identify(&s).kind, BootKind::Unknown);
    }

    #[test]
    fn lilo() {
        let b = identify(&lilo_first_stage());
        assert_eq!(b.kind, BootKind::Lilo);
        assert!(b.first_bytes.starts_with("faeb3113"), "{}", b.first_bytes);
        // Not "LILO" elsewhere in the code.
        let mut s = vec![0u8; 512];
        s[0] = 0xfa;
        s[0x100..0x104].copy_from_slice(b"LILO");
        assert_eq!(identify(&s).kind, BootKind::Unknown);
    }

    #[test]
    fn core_present_and_gap() {
        let mut img = vec![0u8; 512 * 4096];
        img[..512].copy_from_slice(&grub2_boot_img(1));
        img[512..1024].copy_from_slice(&grub2_diskboot_img());
        img[1024..1024 + 100].fill(0x5a);
        let src = MemSource(img);
        assert!(grub_core_present(&src, 1, 512));
        assert!(!grub_core_present(&src, 5, 512));
        assert!(!grub_core_present(&src, u64::MAX, 512));
        let b = identify(&src.read_at(0, 512));
        let j = b.to_json(Some(&src), 512, Some(2048));
        assert_eq!(j.get("kind").and_then(Value::as_str), Some("grub2"));
        assert_eq!(j.get("grub_core_lba").and_then(Value::as_u64), Some(1));
        assert_eq!(
            j.get("grub_boot_drive").and_then(Value::as_str),
            Some("0xff")
        );
        assert_eq!(j.get("grub_core_present"), Some(&Value::Bool(true)));
        assert_eq!(
            j.get("grub_core_in").and_then(Value::as_str),
            Some("post-mbr-gap")
        );
        assert_eq!(
            j.at(&["post_mbr_gap", "sectors"]).and_then(Value::as_u64),
            Some(2047)
        );
        assert_eq!(
            j.at(&["post_mbr_gap", "nonzero_sectors_in_first_mib"])
                .and_then(Value::as_u64),
            Some(2)
        );
        // GPT with a BIOS boot partition: core lives in a partition.
        let b = identify(&grub2_boot_img(34));
        let j = b.to_json(None, 512, Some(34));
        assert_eq!(
            j.get("grub_core_in").and_then(Value::as_str),
            Some("partition")
        );
        assert!(j.get("grub_core_present").unwrap().is_null());
        assert!(j.get("post_mbr_gap").is_none());
    }

    #[test]
    fn partition_sectors() {
        assert_eq!(
            partition_boot_code(&MemSource(grub2_boot_img(100))),
            Some("grub2")
        );
        assert_eq!(partition_boot_code(&MemSource(vec![0u8; 512])), None);
        let mut fat = vec![0u8; 512];
        fat[0] = 0xeb;
        fat[1] = 0x3c;
        fat[3..11].copy_from_slice(b"mkfs.fat");
        fat[0x80..0x80 + 26].copy_from_slice(b"This is not a bootable dis");
        assert_eq!(partition_boot_code(&MemSource(fat)), None);
    }
}
