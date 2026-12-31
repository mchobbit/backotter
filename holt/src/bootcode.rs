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
    /// A sector of zeros with each of `parts` written at its offset.
    pub(super) fn sector(parts: &[(usize, &[u8])]) -> Vec<u8> {
        let mut s = vec![0u8; 512];
        for &(at, bytes) in parts {
            s[at..][..bytes.len()].copy_from_slice(bytes);
        }
        s
    }

    /// A sector shaped like GRUB 2's boot.img: jump to 0x65, kernel sector
    /// at 0x5c, boot drive at 0x64, and its message strings.
    pub(crate) fn grub2_boot_img(core_lba: u64) -> Vec<u8> {
        // autorewritten
        sector(&[
            (0, &[0xeb, 0x63, 0x90]),
            (0x5c, &core_lba.to_le_bytes()),
            (0x64, &[0xff]),
            (
                0x65,
                &[
                    0xfa, 0x90, 0x90, 0xf6, 0xc2, 0x80, 0x74, 0x05, 0xf6, 0xc2, 0x70,
                ],
            ),
            (0x180, b"GRUB \0Geom\0Hard Disk\0Read\0 Error\r\n\0"),
            (510, &[0x55, 0xaa]),
        ])
    }

    /// The start of LILO 24.2's first stage as Slackware 15.0's /sbin/lilo
    /// writes it to the MBR: cli, jmp, size, "LILO", version 24.2.
    pub(crate) fn lilo_first_stage() -> Vec<u8> {
        sector(&[
            (0, &[0xfa, 0xeb, 0x31, 0x13, 0, 0]),
            (6, b"LILO"),
            (10, &[0x18, 0x02, 0x10, 0, 0x01, 0]),
            (0x1c, &[0x5e, 0xac, 0x08, 0xc0]),
            (510, &[0x55, 0xaa]),
        ])
    }

    /// GRUB Legacy's stage1: its jump, its version and its messages.
    pub(crate) fn grub_legacy_stage1() -> Vec<u8> {
        sector(&[
            (0, &[0xeb, 0x48, 0x90]),
            (0x3e, &[3, 2]),
            (0x17e, b"GRUB \0Geom\0Hard Disk\0Read\0 Error\0"),
        ])
    }

    /// A sector shaped like GRUB 2's diskboot.img, the first of core.img.
    pub(crate) fn grub2_diskboot_img() -> Vec<u8> {
        sector(&[
            (0, &[0x52]),
            (0x100, b"loading\0.\0\r\n\0Geom\0Read\0 Error\0"),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;
    use crate::bytes::MemSource;
    use std::cell::RefCell;

    const ISOLINUX: &[u8] = b"isolinux.bin missing or corrupt";
    const SYSLINUX: &[u8] = b"Missing operating system.";
    const SYSLINUX_LOAD: &[u8] = b"Operating system load error";
    const WINDOWS_TABLE: &[u8] = b"Invalid partition table";
    const WINDOWS_MISSING: &[u8] = b"Missing operating system";

    /// A disk that writes down every read: offset and length.
    struct Recorder {
        disk: MemSource,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl Recorder {
        fn new(disk: Vec<u8>) -> Self {
            Self {
                disk: MemSource(disk),
                reads: RefCell::default(),
            }
        }
    }

    impl ByteSource for Recorder {
        fn size(&self) -> u64 {
            self.disk.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            self.disk.read_at(offset, len)
        }
    }

    fn kind(parts: &[(usize, &[u8])]) -> BootKind {
        identify(&sector(parts)).kind
    }

    #[test]
    fn kind_names() {
        // autorewritten
        // RustAudit1 H2-07: the names the report writes, unchanged.
        for (kind, name) in [
            (BootKind::None, "none"),
            (BootKind::Grub2, "grub2"),
            (BootKind::GrubLegacy, "grub-legacy"),
            (BootKind::Syslinux, "syslinux"),
            (BootKind::Lilo, "lilo"),
            (BootKind::Isohybrid, "isohybrid"),
            (BootKind::Windows, "windows"),
            (BootKind::Unknown, "unknown"),
        ] {
            assert_eq!(kind.as_str(), name);
            assert_eq!(kind.to_string(), name);
            assert_eq!(format!("{kind:>20}"), name, "a width is ignored");
            assert_eq!(Value::from(kind), Value::from(name));
        }
    }

    #[test]
    fn empty_and_unknown() {
        // autorewritten
        let b = identify(&[]);
        assert_eq!((b.kind, b.first_bytes.as_str()), (BootKind::None, ""));
        let b = identify(&[0; 512]);
        assert_eq!(b.kind, BootKind::None);
        assert_eq!(b.first_bytes, "0".repeat(32));

        let b = identify(&sector(&[(0, &[0x33, 0xc0]), (15, &[0xAB, 0xcd])]));
        assert_eq!(b.kind, BootKind::Unknown);
        assert_eq!(b.first_bytes, "33c000000000000000000000000000ab");
        assert_eq!((b.grub_core_lba, b.grub_boot_drive), (None, None));
    }

    #[test]
    fn only_the_first_440_bytes_are_code() {
        // autorewritten
        // The disk signature, the partition table and 0x55AA aren't.
        assert_eq!(kind(&[(439, &[1])]), BootKind::Unknown);
        assert_eq!(kind(&[(440, &[0x11; 72])]), BootKind::None);

        // A sector cut short has no code at all, not the part that is there.
        let grub = grub2_boot_img(1);
        assert_eq!(identify(&grub[..440]), identify(&grub));
        let cut = identify(&grub[..439]);
        assert_eq!((cut.kind, cut.first_bytes.as_str()), (BootKind::None, ""));
        assert_eq!((cut.grub_core_lba, cut.grub_boot_drive), (None, None));

        // A message counts if it ends with the code, not if it runs past it.
        let messages: [(&[u8], &[u8], BootKind); 7] = [
            (b"GRUB ", b"Geom", BootKind::Grub2),
            (b"Geom", b"GRUB ", BootKind::Grub2),
            (ISOLINUX, b"", BootKind::Isohybrid),
            (SYSLINUX, b"", BootKind::Syslinux),
            (SYSLINUX_LOAD, b"", BootKind::Syslinux),
            (WINDOWS_TABLE, WINDOWS_MISSING, BootKind::Windows),
            (WINDOWS_MISSING, WINDOWS_TABLE, BootKind::Windows),
        ];
        for (last, other, loader) in messages {
            let name = last.escape_ascii();
            let at = 440 - last.len();
            assert_eq!(kind(&[(0x80, other), (at, last)]), loader, "{name}");
            assert_eq!(
                kind(&[(0x80, other), (at + 1, last)]),
                BootKind::Unknown,
                "{name}"
            );
        }
    }

    #[test]
    fn grub2() {
        // autorewritten
        let b = identify(&grub2_boot_img(1));
        assert_eq!(b.kind, BootKind::Grub2);
        assert_eq!(b.grub_core_lba, Some(1));
        assert_eq!(b.grub_boot_drive, Some(0xff));
        assert_eq!(b.first_bytes, "eb639000000000000000000000000000");

        // All eight bytes of the LBA, the low one first.
        let b = identify(&grub2_boot_img(0x0102_0304_0506_0708));
        assert_eq!(b.grub_core_lba, Some(0x0102_0304_0506_0708));

        // Zeros are numbers too.
        let b = identify(&sector(&[(0x100, b"Geom GRUB ")]));
        assert_eq!(b.kind, BootKind::Grub2);
        assert_eq!((b.grub_core_lba, b.grub_boot_drive), (Some(0), Some(0)));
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
        // autorewritten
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
        // autorewritten
        let stage1 = grub_legacy_stage1();
        let b = identify(&stage1);
        assert_eq!(b.kind, BootKind::GrubLegacy);
        assert_eq!((b.grub_core_lba, b.grub_boot_drive), (None, None));

        // Its jump and its version, or it's GRUB 2.
        for at in [0, 1, 0x3e, 0x3f] {
            let mut s = stage1.clone();
            s[at] ^= 1;
            assert_eq!(identify(&s).kind, BootKind::Grub2, "byte {at:#x}");
        }
    }

    #[test]
    fn other_loaders() {
        // autorewritten
        let with = |message: &[u8]| kind(&[(0, &[0xfa]), (0x100, message)]);
        for (message, loader) in [
            (
                &b"Missing operating system.\r\n\0Operating system load error.\r\n"[..],
                BootKind::Syslinux,
            ),
            (SYSLINUX, BootKind::Syslinux),
            (SYSLINUX_LOAD, BootKind::Syslinux),
            (b"isolinux.bin missing or corrupt.\r\n", BootKind::Isohybrid),
            (
                b"Invalid partition table\0Error loading operating system\0\
                  Missing operating system",
                BootKind::Windows,
            ),
            // The dot makes it syslinux's message.
            (
                b"Invalid partition table\0Missing operating system.",
                BootKind::Syslinux,
            ),
            // Half of a pair names nobody, and case counts.
            (b"GRUB ", BootKind::Unknown),
            (b"Geom", BootKind::Unknown),
            (b"GRUB\0Geom", BootKind::Unknown),
            (b"GRUB geom", BootKind::Unknown),
            (WINDOWS_TABLE, BootKind::Unknown),
            (WINDOWS_MISSING, BootKind::Unknown),
            (b"missing operating system.", BootKind::Unknown),
        ] {
            assert_eq!(with(message), loader, "{}", message.escape_ascii());
        }
    }

    #[test]
    fn the_first_match_wins() {
        // autorewritten
        // Every loader's marks in one sector, in the order they are asked for:
        // without the first ones, the next one has it.
        let marks: [(usize, &[u8]); 6] = [
            (6, b"LILO"),
            (0x70, b"GRUB Geom"),
            (0x90, ISOLINUX),
            (0xc0, SYSLINUX_LOAD),
            (0x100, b"Invalid partition table\0Missing operating system"),
            (0x150, b"other code"),
        ];
        let winners = [
            BootKind::Lilo,
            BootKind::Grub2,
            BootKind::Isohybrid,
            BootKind::Syslinux,
            BootKind::Windows,
            BootKind::Unknown,
        ];
        for (gone, winner) in winners.into_iter().enumerate() {
            assert_eq!(kind(&marks[gone..]), winner);
        }
    }

    #[test]
    fn lilo() {
        let b = identify(&lilo_first_stage());
        assert_eq!(b.kind, BootKind::Lilo);
        assert_eq!(b.first_bytes, "faeb311300004c494c4f180210000100");
        assert_eq!((b.grub_core_lba, b.grub_boot_drive), (None, None));
        // Not "LILO" elsewhere in the code.
        for at in [5, 7, 0x100] {
            assert_eq!(kind(&[(0, &[0xfa]), (at, b"LILO")]), BootKind::Unknown);
        }
    }

    #[test]
    fn partition_sectors() {
        // autorewritten
        let fat = sector(&[
            (0, &[0xeb, 0x3c]),
            (3, b"mkfs.fat"),
            (0x80, b"This is not a bootable dis"),
        ]);
        let windows = sector(&[(0x80, WINDOWS_TABLE), (0x100, WINDOWS_MISSING)]);
        for (first_sector, name) in [
            (grub2_boot_img(100), Some("grub2")),
            (grub2_boot_img(100)[..440].to_vec(), Some("grub2")),
            (grub2_boot_img(100)[..439].to_vec(), None),
            (grub_legacy_stage1(), Some("grub-legacy")),
            (sector(&[(0x80, SYSLINUX)]), Some("syslinux")),
            (lilo_first_stage(), None),
            (sector(&[(0x80, ISOLINUX)]), None),
            (windows, None),
            (fat, None),
            (vec![0; 512], None),
        ] {
            let src = Recorder::new(first_sector);
            assert_eq!(partition_boot_code(&src), name);
            assert_eq!(src.reads.take(), [(0, 512)]);
        }
    }

    #[test]
    fn core_present() {
        // autorewritten
        let mut img = vec![0u8; 3 * 4096];
        img[512..1024].copy_from_slice(&grub2_diskboot_img());
        img[4096..4608].copy_from_slice(&grub2_diskboot_img());
        let src = Recorder::new(img);
        assert!(grub_core_present(&src, 1, 512));
        assert!(!grub_core_present(&src, 2, 512));
        assert!(!grub_core_present(&src, 500, 512), "past the end");
        // 512 bytes, whatever the sector size.
        assert!(grub_core_present(&src, 1, 4096));
        assert_eq!(
            src.reads.take(),
            [(512, 512), (1024, 512), (256_000, 512), (4096, 512)]
        );
        // An offset past u64 is not read.
        assert!(!grub_core_present(&src, u64::MAX, 512));
        assert_eq!(src.reads.take(), []);

        // Both messages, in LBA 0 and in a short read too; case counts.
        let has_core = |sector: &[u8]| grub_core_present(&MemSource(sector.to_vec()), 0, 512);
        assert!(has_core(b"Geom loading"));
        assert!(!has_core(b"loading"));
        assert!(!has_core(b"Geom"));
        assert!(!has_core(b"Loading Geom"));
        assert!(!has_core(b"loading geom"));
    }

    #[test]
    fn json_of_a_grub_disk() {
        // autorewritten
        let mut img = vec![0u8; 512 * 4096];
        img[..512].copy_from_slice(&grub2_boot_img(1));
        img[512..1024].copy_from_slice(&grub2_diskboot_img());
        img[1024..1124].fill(0x5a);
        let src = Recorder::new(img);
        let b = identify(&src.disk.read_at(0, 512));
        assert_eq!(
            b.to_json(Some(&src), 512, Some(2048)).compact(),
            concat!(
                r#"{"kind":"grub2","first_bytes":"eb639000000000000000000000000000","#,
                r#""grub_core_lba":1,"grub_boot_drive":"0xff","#,
                r#""grub_core_present":true,"grub_core_in":"post-mbr-gap","#,
                r#""post_mbr_gap":{"sectors":2047,"nonzero_sectors_in_first_mib":2}}"#,
            )
        );
        // The core's sector, then the gap.
        assert_eq!(src.reads.take(), [(512, 512), (512, 2047 * 512)]);

        // GPT with a BIOS boot partition: core lives in a partition.  With no
        // disk to look at, whether it's there is null, not false.
        let b = BootCode {
            grub_boot_drive: Some(0),
            ..identify(&grub2_boot_img(34))
        };
        assert_eq!(
            b.to_json(None, 512, Some(34)).compact(),
            concat!(
                r#"{"kind":"grub2","first_bytes":"eb639000000000000000000000000000","#,
                r#""grub_core_lba":34,"grub_boot_drive":"0x00","#,
                r#""grub_core_present":null,"grub_core_in":"partition"}"#,
            )
        );
    }

    #[test]
    fn where_the_core_is() {
        // autorewritten
        for (core, first_partition, place) in [
            (0, Some(2048), "partition"),
            (1, Some(2048), "post-mbr-gap"),
            (2047, Some(2048), "post-mbr-gap"),
            (2048, Some(2048), "partition"),
            (1, None, "partition"),
        ] {
            let j = identify(&grub2_boot_img(core)).to_json(None, 512, first_partition);
            assert_eq!(j.get_str("grub_core_in"), Some(place), "{core}");
        }
    }

    #[test]
    fn json_without_grub() {
        // autorewritten
        let j = |first| {
            let src = Recorder::new(vec![0; 4096]);
            let j = identify(&[]).to_json(Some(&src), 512, first);
            (j.compact(), src.reads.take())
        };
        let bare = r#"{"kind":"none","first_bytes":""}"#;
        // No partition known, or no room before it: nothing is read.
        for first in [None, Some(0), Some(1)] {
            assert_eq!(j(first), (bare.to_string(), vec![]), "{first:?}");
        }
        // A disk with no boot code has a gap all the same.
        let gap = r#","post_mbr_gap":{"sectors":1,"nonzero_sectors_in_first_mib":0}}"#;
        assert_eq!(j(Some(2)), (bare.replace('}', gap), vec![(512, 512)]));
    }

    #[test]
    fn the_gap_after_the_mbr() {
        // autorewritten
        const MIB: usize = 1 << 20;
        // A disk of `len` bytes, all in use: the gap's sectors, those of them
        // that hold anything, and the one read.
        let gap = |len: usize, ss: u64, first: u64| {
            let src = Recorder::new(vec![0xff; len]);
            let j = identify(&[]).to_json(Some(&src), ss, Some(first));
            let gap = j.get("post_mbr_gap").map(|gap| {
                let number = |key| gap.get_u64(key).unwrap();
                (number("sectors"), number("nonzero_sectors_in_first_mib"))
            });
            (gap, src.reads.take())
        };
        // Up to 1 MiB is looked at; the gap's own size is told in full.
        let disk = 3 * MIB;
        assert_eq!(gap(disk, 512, 2049), (Some((2048, 2048)), vec![(512, MIB)]));
        assert_eq!(gap(disk, 512, 5000), (Some((4999, 2048)), vec![(512, MIB)]));
        assert_eq!(
            gap(disk, 4096, 256),
            (Some((255, 255)), vec![(4096, MIB - 4096)])
        );
        assert_eq!(
            gap(disk, 4096, 5000),
            (Some((4999, 256)), vec![(4096, MIB)])
        );
        // A disk that ends in the gap: what came counts, a part of a sector as one.
        assert_eq!(gap(1024, 512, 9), (Some((8, 1)), vec![(512, 4096)]));
        assert_eq!(gap(1025, 512, 9), (Some((8, 2)), vec![(512, 4096)]));
        assert_eq!(gap(512, 512, 9), (Some((8, 0)), vec![(512, 4096)]));
        // A sector of 1 MiB still fits, a larger one doesn't.
        let mib = MIB as u64;
        assert_eq!(gap(disk, mib, 9), (Some((8, 1)), vec![(mib, MIB)]));
        assert_eq!(gap(disk, mib + 1, 9), (None, vec![]));
        assert_eq!(gap(disk, u64::MAX, u64::MAX), (None, vec![]));
    }
}
