//! FreeBSD's GELI (`geom_eli`) metadata, at the start of the provider's last
//! sector (`struct g_eli_metadata` in `sys/geom/eli/g_eli.h`): what `geli init`
//! needs to make the same provider again.  Only the fields before the salt
//! are read (offsets 0..47); the salt, the encrypted master keys and the
//! MD5 hash after them never leave `read`.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, le16, le32, le64};
use crate::json::{Obj, Value};

pub const MAGIC: &[u8] = b"GEOM::ELI";
/// `G_ELI_VERSION` in FreeBSD 15: the newest metadata version there is.
pub const VERSION_MAX: u32 = 7;
/// The bytes of the sector that are decoded: the salt starts here.
const KEPT: usize = 47;

/// The decoded fields: every one `geli init` takes, and the key slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    pub version: u32,
    pub flags: u32,
    pub ealgo: u16,
    pub keylen: u16,
    /// Version 0 has no aalgo.
    pub aalgo: Option<u16>,
    pub provsize: u64,
    pub sectorsize: u32,
    /// The key slots in use, a bit for each.
    pub keys: u8,
    /// -1: no passphrase (`geli init -P`).
    pub iterations: i32,
}

/// The metadata in `src`'s last sector, if it holds GELI's.  `src` doesn't
/// say how big its sectors are, so that's the last 512 bytes or, on a 4Kn
/// disk, the last 4096.  With 512-byte sectors the latter are the provider's
/// data: metadata there counts only when it's of a provider of `src`'s very
/// size, as FreeBSD wants of any.
pub fn read(src: &dyn ByteSource) -> Option<Meta> {
    let size = src.size();
    let in_last = |sector: u64| decode(&src.read_exact_at(size.checked_sub(sector)?, 512)?);
    in_last(512).or_else(|| in_last(4096).filter(|m| m.provsize == size))
}

/// The fields of a metadata sector, or of its first 47 bytes: nothing from
/// the salt on is looked at.
pub fn decode(b: &[u8]) -> Option<Meta> {
    // autorewritten
    let b = b.get(..KEPT)?;
    // The magic's field is 16 bytes long, the rest of it NULs.
    let padding = b.get(..16)?.strip_prefix(MAGIC)?;
    if !crate::bytes::is_zero(padding) {
        return None;
    }
    let version = le32(b, 16);
    let flags = le32(b, 20);
    if version > VERSION_MAX {
        // A newer version's layout isn't known; still GELI's.
        return Some(Meta {
            version,
            flags,
            ealgo: 0,
            keylen: 0,
            aalgo: None,
            provsize: 0,
            sectorsize: 0,
            keys: 0,
            iterations: 0,
        });
    }
    // Version 0 has no aalgo, so its later fields sit two bytes earlier.
    let (aalgo, rest) = if version == 0 {
        (None, b.get(28..)?)
    } else {
        (Some(le16(b, 28)), b.get(30..)?)
    };
    Some(Meta {
        version,
        flags,
        ealgo: le16(b, 24),
        keylen: le16(b, 26),
        aalgo,
        provsize: le64(rest, 0),
        sectorsize: le32(rest, 8),
        keys: crate::bytes::u8_at(rest, 12),
        iterations: le32(rest, 13) as i32,
    })
}

/// `md_flags`' bits that are kept on disk (`g_eli.h`'s "on-disk" flags), by
/// the names `geli list` prints them under.
pub const FLAGS: [(u32, &str); 10] = [
    (0x001, "ONETIME"),
    (0x002, "BOOT"),
    (0x004, "W-DETACH"),
    (0x008, "RW-DETACH"),
    (0x010, "AUTH"),
    (0x020, "READ-ONLY"),
    (0x040, "NODELETE"),
    (0x080, "GELIBOOT"),
    (0x100, "GELIDISPLAYPASS"),
    (0x200, "AUTORESIZE"),
];
pub const FLAG_BOOT: u32 = 0x002;
pub const FLAG_AUTH: u32 = 0x010;
pub const FLAG_NODELETE: u32 = 0x040;
pub const FLAG_GELIBOOT: u32 = 0x080;
pub const FLAG_GELIDISPLAYPASS: u32 = 0x100;
pub const FLAG_AUTORESIZE: u32 = 0x200;

/// The encryption algorithms GELI has used: sys/opencrypto/cryptodev.h's
/// numbers, with geli's names for them (`g_eli_algo2str`).  3DES and
/// Blowfish are older releases'; FreeBSD 15's geli makes neither.
pub const EALGOS: [(u16, &str); 6] = [
    (2, "3DES-CBC"),
    (3, "Blowfish-CBC"),
    (11, "AES-CBC"),
    (16, "NULL"),
    (21, "CAMELLIA-CBC"),
    (22, "AES-XTS"),
];
/// The authentication algorithms, likewise.  HMAC/MD5 is older releases'.
pub const AALGOS: [(u16, &str); 6] = [
    (6, "HMAC/MD5"),
    (7, "HMAC/SHA1"),
    (8, "HMAC/RIPEMD160"),
    (18, "HMAC/SHA256"),
    (19, "HMAC/SHA384"),
    (20, "HMAC/SHA512"),
];
/// What FreeBSD 15's kernel takes (`eli_metadata_crypto_supported`), so what
/// the rescue system's geli can make.
pub const EALGOS_MADE: [u16; 4] = [11, 16, 21, 22];
pub const AALGOS_MADE: [u16; 5] = [7, 8, 18, 19, 20];

pub fn ealgo_name(n: u16) -> Option<&'static str> {
    name_in(&EALGOS, n)
}

pub fn aalgo_name(n: u16) -> Option<&'static str> {
    name_in(&AALGOS, n)
}

fn name_in(algos: &[(u16, &'static str)], n: u16) -> Option<&'static str> {
    algos.iter().find(|(id, _)| *id == n).map(|(_, name)| *name)
}

impl Meta {
    /// The flags by name, then the bits that have none as one hex number.
    pub fn flag_names(&self) -> Vec<String> {
        // autorewritten
        let mut names = Vec::new();
        let mut unnamed = self.flags;
        for (bit, name) in FLAGS {
            if self.flags & bit != 0 {
                names.push(name.to_string());
                unnamed &= !bit;
            }
        }
        if unnamed != 0 {
            names.push(format!("{unnamed:#x}"));
        }
        names
    }

    pub fn auth(&self) -> bool {
        self.flags & FLAG_AUTH != 0
    }

    /// The key slots in use (`md_keys`' bits): GELI has two.
    pub fn slots(&self) -> Vec<u64> {
        (0..2).filter(|i| self.keys & (1 << i) != 0).collect()
    }

    /// The fields as the report has them: each algorithm by geli's name
    /// (null where it isn't one) and its number.  An aalgo is in use, and so
    /// named, only with the AUTH flag.
    pub fn details(&self) -> Obj {
        // autorewritten
        let aalgo_used = self.aalgo.filter(|_| self.auth());
        Obj::new()
            .set("flags", self.flag_names())
            .set("flags_raw", format!("{:#x}", self.flags))
            .set("ealgo", ealgo_name(self.ealgo))
            .set("ealgo_id", self.ealgo)
            .set("keylen", self.keylen)
            .set("aalgo", aalgo_used.and_then(aalgo_name))
            .set("aalgo_id", self.aalgo)
            .set("provsize", self.provsize)
            .set("sectorsize", self.sectorsize)
            .set("keys", self.slots())
            .set("iterations", self.iterations)
    }
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let m = read(src)?;
    Some(Content {
        kind: "geli".into(),
        usage: "crypto",
        uuid: None,
        label: None,
        version: Some(m.version.to_string()),
        details: m.details(),
        extra: None,
    })
}

/// A report's geli fields read back (the partition's content, or its
/// `geli` record): what load needs of them.
pub fn from_json(v: &Value) -> Option<Meta> {
    // autoreviewed: original kept
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    let version: u32 = match v.get("version")? {
        Value::Str(s) => s.parse().ok()?,
        x => x.as_u64()? as u32,
    };
    let flags = match v.get("flags_raw").and_then(Value::as_str) {
        Some(h) => u32::from_str_radix(h.trim_start_matches("0x"), 16).ok()?,
        None => v
            .get("flags")
            .and_then(Value::as_array)?
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|f| FLAGS.iter().find(|(_, n)| *n == f).map(|(b, _)| *b))
            .sum(),
    };
    let ealgo = n("ealgo_id").map(|x| x as u16).or_else(|| {
        v.get("ealgo").and_then(Value::as_str).and_then(|s| {
            EALGOS
                .iter()
                .find(|(_, n)| n.eq_ignore_ascii_case(s))
                .map(|(i, _)| *i)
        })
    })?;
    let aalgo = n("aalgo_id").map(|x| x as u16).or_else(|| {
        v.get("aalgo").and_then(Value::as_str).and_then(|s| {
            AALGOS
                .iter()
                .find(|(_, n)| n.eq_ignore_ascii_case(s))
                .map(|(i, _)| *i)
        })
    });
    let keys = v.get("keys").and_then(Value::as_array).map_or(1, |a| {
        a.iter()
            .filter_map(Value::as_u64)
            .filter(|&i| i < 2)
            .fold(0u8, |m, i| m | (1 << i))
    });
    Some(Meta {
        version,
        flags,
        ealgo,
        keylen: n("keylen")? as u16,
        aalgo,
        provsize: n("provsize").unwrap_or(0),
        sectorsize: n("sectorsize")? as u32,
        keys,
        iterations: v.get("iterations").and_then(Value::as_i64).unwrap_or(-1) as i32,
    })
}

#[cfg(test)]
pub mod sample {
    /// A metadata sector as `geli init` writes it: the given fields, then a
    /// salt, two master-key slots and a hash of the bytes in `secret`.
    #[allow(clippy::too_many_arguments)]
    pub fn sector(
        version: u32,
        flags: u32,
        ealgo: u16,
        keylen: u16,
        aalgo: u16,
        provsize: u64,
        sectorsize: u32,
        keys: u8,
        iterations: i32,
        secret: u8,
    ) -> Vec<u8> {
        // autorewritten
        let mut s = super::MAGIC.to_vec();
        s.resize(16, 0);
        s.extend(version.to_le_bytes());
        s.extend(flags.to_le_bytes());
        s.extend(ealgo.to_le_bytes());
        s.extend(keylen.to_le_bytes());
        if version != 0 {
            s.extend(aalgo.to_le_bytes());
        }
        s.extend(provsize.to_le_bytes());
        s.extend(sectorsize.to_le_bytes());
        s.push(keys);
        s.extend(iterations.to_le_bytes());
        s.resize(512, secret);
        s
    }

    /// The freebsd15-geli guest's provider (vtbd0p3), its metadata at the
    /// end of a `size`-byte image.
    pub fn guest(size: usize) -> Vec<u8> {
        // autorewritten
        let metadata = sector(
            7,
            0x282,
            22,
            256,
            0,
            14_757_658_624,
            4096,
            1,
            3_031_038,
            0xa5,
        );
        let mut img = vec![0u8; size - metadata.len()];
        img.extend(metadata);
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use std::cell::RefCell;

    /// The guest's metadata, as `read` and `from_json` give it.
    const GUEST: Meta = Meta {
        version: 7,
        flags: 0x282,
        ealgo: 22,
        keylen: 256,
        aalgo: Some(0),
        provsize: 14_757_658_624,
        sectorsize: 4096,
        keys: 1,
        iterations: 3_031_038,
    };

    fn json(text: &str) -> Value {
        crate::json::parse(text).expect(text)
    }

    // ---- the tables

    /// Each written out a second time: a slip here would put another name into
    /// the dump, or make another provider.
    #[test]
    fn the_tables() {
        // autorewritten
        assert_eq!((MAGIC, VERSION_MAX), (&b"GEOM::ELI"[..], 7));
        assert_eq!(
            FLAGS.map(|(_, name)| name).join(" "),
            "ONETIME BOOT W-DETACH RW-DETACH AUTH READ-ONLY NODELETE GELIBOOT GELIDISPLAYPASS AUTORESIZE"
        );
        // The ten lowest bits, in order.
        assert_eq!(
            FLAGS.map(|(bit, _)| bit),
            std::array::from_fn(|i| 1u32 << i)
        );
        for named in [
            (FLAG_BOOT, "BOOT"),
            (FLAG_AUTH, "AUTH"),
            (FLAG_NODELETE, "NODELETE"),
            (FLAG_GELIBOOT, "GELIBOOT"),
            (FLAG_GELIDISPLAYPASS, "GELIDISPLAYPASS"),
            (FLAG_AUTORESIZE, "AUTORESIZE"),
        ] {
            assert!(FLAGS.contains(&named), "{named:?}");
        }
        assert_eq!(
            format!("{EALGOS:?}"),
            r#"[(2, "3DES-CBC"), (3, "Blowfish-CBC"), (11, "AES-CBC"), (16, "NULL"), (21, "CAMELLIA-CBC"), (22, "AES-XTS")]"#
        );
        assert_eq!(
            format!("{AALGOS:?}"),
            r#"[(6, "HMAC/MD5"), (7, "HMAC/SHA1"), (8, "HMAC/RIPEMD160"), (18, "HMAC/SHA256"), (19, "HMAC/SHA384"), (20, "HMAC/SHA512")]"#
        );
        // FreeBSD 15 makes all but 3DES and Blowfish, and all but HMAC/MD5.
        assert_eq!(EALGOS_MADE, [11, 16, 21, 22]);
        assert_eq!(AALGOS_MADE, [7, 8, 18, 19, 20]);
    }

    #[test]
    fn an_algorithms_name() {
        for (id, name) in EALGOS {
            assert_eq!((ealgo_name(id), aalgo_name(id)), (Some(name), None));
        }
        for (id, name) in AALGOS {
            assert_eq!((ealgo_name(id), aalgo_name(id)), (None, Some(name)));
        }
        assert_eq!((ealgo_name(0), aalgo_name(0)), (None, None));
    }

    // ---- decode

    #[test]
    fn the_guests_metadata() {
        // autorewritten
        let img = sample::guest(1 << 20);
        // The bytes themselves: `sector` and `decode` can't be wrong together.
        assert_eq!(
            img[(1 << 20) - 512..][..47],
            *b"GEOM::ELI\0\0\0\0\0\0\0\
               \x07\0\0\0\x82\x02\0\0\x16\0\x00\x01\0\0\
               \0\0\xa0\x6f\x03\0\0\0\0\x10\0\0\x01\xfe\x3f\x2e\0"
        );
        let src = MemSource(img);
        assert_eq!(read(&src), Some(GUEST));
        let c = probe(&src).unwrap();
        assert_eq!(
            (c.kind.as_str(), c.usage, c.version.as_deref()),
            ("geli", "crypto", Some("7"))
        );
        assert_eq!((c.uuid, c.label, c.extra), (None, None, None));
        let mut details = c.details.build();
        assert_eq!(
            details.compact(),
            r#"{"flags":["BOOT","GELIBOOT","AUTORESIZE"],"flags_raw":"0x282","ealgo":"AES-XTS","ealgo_id":22,"keylen":256,"aalgo":null,"aalgo_id":0,"provsize":14757658624,"sectorsize":4096,"keys":[0],"iterations":3031038}"#
        );
        // Read back, as load reads it.
        details.put("version", "7");
        assert_eq!(from_json(&details), Some(GUEST));
    }

    /// Version 0 has no aalgo, and the rest two bytes earlier; every later
    /// version has the layout of 7.
    #[test]
    fn both_layouts() {
        // autorewritten
        for version in 0..=VERSION_MAX {
            let sector = sample::sector(
                version,
                0x8000_0012,
                99,
                128,
                18,
                0x0123_4567_89ab_cdef,
                0x1020_3040,
                0xfe,
                -1,
                0xa5,
            );
            // Nothing is checked: load says what it can't make.
            let want = Meta {
                version,
                flags: 0x8000_0012,
                ealgo: 99,
                keylen: 128,
                aalgo: (version != 0).then_some(18),
                provsize: 0x0123_4567_89ab_cdef,
                sectorsize: 0x1020_3040,
                keys: 0xfe,
                iterations: -1,
            };
            assert_eq!(decode(&sector), Some(want.clone()));
            // The 47 bytes before the salt are enough, but no fewer.
            assert_eq!(decode(&sector[..47]), Some(want));
            for len in 0..47 {
                assert_eq!(decode(&sector[..len]), None, "{len} bytes");
            }
        }
    }

    /// A version this decoder doesn't know is GELI's all the same, so that
    /// load can refuse it by its number; its fields are left out.
    #[test]
    fn a_newer_version() {
        // autorewritten
        for version in [8, u32::MAX] {
            let sector = sample::sector(version, 0x12, 22, 256, 18, 1, 4096, 1, 1, 0);
            let want = Meta {
                version,
                flags: 0x12,
                ealgo: 0,
                keylen: 0,
                aalgo: None,
                provsize: 0,
                sectorsize: 0,
                keys: 0,
                iterations: 0,
            };
            assert_eq!(decode(&sector), Some(want));
        }
    }

    #[test]
    fn not_geli() {
        // autorewritten
        // The magic, and the NULs that fill its field up: GEOM::ELIX isn't it.
        for i in 0..16 {
            let mut sector = sample::guest(512);
            sector[i] ^= 0x20;
            assert_eq!(decode(&sector), None, "byte {i}");
        }
        // A glabel's sector, and a blank one.
        let mut label = vec![0u8; 8192];
        label[8192 - 512..8192 - 500].copy_from_slice(b"GEOM::LABEL\0");
        assert!(probe(&MemSource(label)).is_none());
        assert!(probe(&MemSource(vec![0u8; 8192])).is_none());
        // The metadata 512 bytes from a truncated provider's end isn't there.
        let mut img = sample::guest(8192);
        img.truncate(8192 - 100);
        assert!(probe(&MemSource(img)).is_none());
    }

    // ---- read

    /// An `N`-byte provider with metadata where a 4096-byte last sector starts.
    const N: usize = 1 << 20;
    fn at_4096(version: u32, provsize: usize) -> Vec<u8> {
        let provsize = provsize as u64;
        let metadata = sample::sector(version, 0x200, 22, 256, 0, provsize, 4096, 1, 1000, 0xa5);
        let mut img = vec![0u8; N];
        img[N - 4096..][..512].copy_from_slice(&metadata);
        img
    }

    /// A 4Kn disk's last sector is 4096 bytes.  On another disk that place
    /// is the provider's data, so metadata counts there only when it's of a
    /// provider of this very size.
    #[test]
    fn the_last_sector_of_4096_bytes() {
        // autorewritten
        for version in [0, 1, 7] {
            let m = read(&MemSource(at_4096(version, N))).expect("4096-byte sectors");
            assert_eq!(
                (m.version, m.provsize, m.sectorsize, m.iterations),
                (version, N as u64, 4096, 1000)
            );
            // Another provider's (a file `geli backup` wrote, say).
            for other in [N - 4096, N - 512, N + 4096, 0] {
                assert_eq!(read(&MemSource(at_4096(version, other))), None, "{other}");
            }
        }
        // A newer version's size isn't known, so it can't be this one.
        assert_eq!(read(&MemSource(at_4096(8, N))), None);
    }

    /// With 512-byte sectors, the last one's metadata is the provider's,
    /// whatever size it has and whatever lies at 4096.
    #[test]
    fn the_last_512_bytes_come_first() {
        let mut img = at_4096(7, N);
        img[N - 512..].copy_from_slice(&sample::guest(512));
        assert_eq!(read(&MemSource(img.clone())), Some(GUEST));
        img[N - 512] = b'g';
        let m = read(&MemSource(img)).expect("the one at 4096");
        assert_eq!((m.provsize, m.iterations), (N as u64, 1000));
    }

    /// A source that notes its reads, and gives one byte too few at `bad`.
    struct Watched {
        img: MemSource,
        bad: Option<u64>,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl ByteSource for Watched {
        fn size(&self) -> u64 {
            self.img.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            let cut = usize::from(self.bad == Some(offset));
            self.img.read_at(offset, len - cut)
        }
    }

    /// What `read` finds in IMG, and the (offset, length) of its reads.
    fn watch(img: Vec<u8>, bad: Option<u64>) -> (Option<Meta>, Vec<(u64, usize)>) {
        let src = Watched {
            img: MemSource(img),
            bad,
            reads: RefCell::default(),
        };
        (read(&src), src.reads.into_inner())
    }

    /// Whole 512-byte sectors, the last one first, and none that would start
    /// before the provider does.
    #[test]
    fn where_it_reads() {
        // autorewritten
        for (size, reads) in [
            (0, vec![]),
            (511, vec![]),
            (512, vec![(0, 512)]),
            (4095, vec![(3583, 512)]),
            (4096, vec![(3584, 512), (0, 512)]),
            (8192, vec![(7680, 512), (4096, 512)]),
        ] {
            assert_eq!(watch(vec![0u8; size], None), (None, reads), "{size}");
        }
        // Found at once: no second read.
        for size in [512, 8192] {
            let last = size as u64 - 512;
            let found = (Some(GUEST), vec![(last, 512)]);
            assert_eq!(watch(sample::guest(size), None), found, "{size}");
        }
        // A provider of one 4096-byte sector.  In a smaller one there is none,
        // and its start isn't taken for one.
        let provider = |size: usize| {
            let mut img = sample::sector(7, 0, 22, 256, 0, size as u64, 4096, 1, 1000, 0);
            img.resize(size, 0);
            MemSource(img)
        };
        assert!(read(&provider(4096)).is_some());
        assert!(read(&provider(4095)).is_none());
        assert!(read(&provider(1024)).is_none());
    }

    /// A sector that can't be read whole holds nothing, even when the part
    /// before the salt was read; the other place still counts.
    #[test]
    fn a_sector_cut_short() {
        assert_eq!(watch(sample::guest(8192), Some(8192 - 512)).0, None);
        let (last, at_4k) = (N as u64 - 512, N as u64 - 4096);
        assert_eq!(watch(at_4096(7, N), Some(at_4k)).0, None);
        assert!(watch(at_4096(7, N), Some(last)).0.is_some());
    }

    // ---- the details

    #[test]
    fn the_flags_names() {
        // autorewritten
        let names = |flags| Meta { flags, ..GUEST }.flag_names();
        assert!(names(0).is_empty());
        for (bit, name) in FLAGS {
            assert_eq!(names(bit), [name]);
        }
        // Bits without a name: together, last, in hex.
        let mut all: Vec<&str> = FLAGS.iter().map(|(_, name)| *name).collect();
        all.push("0xfffffc00");
        assert_eq!(names(u32::MAX), all);
        assert_eq!(names(0x4002), ["BOOT", "0x4000"]);
        assert_eq!(names(0x400), ["0x400"]);
    }

    #[test]
    fn the_key_slots() {
        // autorewritten
        for (keys, slots) in [
            (0, vec![]),
            (1, vec![0]),
            (2, vec![1]),
            (3, vec![0, 1]),
            // GELI has two: the other bits are no slots.
            (0xfe, vec![1]),
        ] {
            assert_eq!(Meta { keys, ..GUEST }.slots(), slots, "{keys}");
        }
    }

    #[test]
    fn the_details() {
        // autorewritten
        // An aalgo is named only with AUTH, but its number is always there;
        // one that isn't known has its number alone.
        let aalgo = |flags, aalgo| {
            let m = Meta {
                flags,
                aalgo,
                ..GUEST
            };
            let d = m.details().build();
            let shown = [d.get("aalgo").cloned(), d.get("aalgo_id").cloned()];
            (m.auth(), Value::from(shown.to_vec()).compact())
        };
        for (flags, id, auth, shown) in [
            (0x10, Some(18), true, r#"["HMAC/SHA256",18]"#),
            (0x10, Some(99), true, "[null,99]"),
            (0x10, None, true, "[null,null]"),
            (!0x10, Some(18), false, "[null,18]"),
            (!0x10, None, false, "[null,null]"),
        ] {
            assert_eq!(aalgo(flags, id), (auth, shown.to_string()));
        }
        // An unknown ealgo, no flags, no passphrase.
        let m = Meta {
            flags: 0,
            ealgo: 99,
            iterations: -1,
            ..GUEST
        };
        assert_eq!(
            m.details().build().compact(),
            r#"{"flags":[],"flags_raw":"0x0","ealgo":null,"ealgo_id":99,"keylen":256,"aalgo":null,"aalgo_id":0,"provsize":14757658624,"sectorsize":4096,"keys":[0],"iterations":-1}"#
        );
    }

    #[test]
    fn the_salt_and_master_keys_never_reach_the_json() {
        // autorewritten
        // Recognisable bytes everywhere from the salt on.
        let mut img = sample::guest(4096);
        for (b, secret) in img[4096 - 512 + 47..]
            .iter_mut()
            .zip(b"SECRETKEYBYTES".iter().cycle())
        {
            *b = *secret;
        }
        let c = probe(&MemSource(img)).unwrap();
        let text = crate::probe::content_json(&[c]).compact();
        // As text, in hex, in base64.
        for needle in ["SECRET", "KEYBYTES", "534543524554", "U0VDUkVU"] {
            assert!(!text.contains(needle), "{needle} in {text}");
        }
        // Nothing past offset 47 changes the result.
        let guest = probe(&MemSource(sample::guest(4096))).unwrap();
        assert_eq!(text, crate::probe::content_json(&[guest]).compact());
    }

    // ---- from_json

    /// A sound record.  Its names say something else than its numbers, to
    /// show which of them counts.
    const RECORD: &str = r#"{"version": 7, "flags": ["BOOT"], "flags_raw": "0x210",
        "ealgo": "NULL", "ealgo_id": 22, "keylen": 256, "aalgo": "HMAC/SHA1", "aalgo_id": 18,
        "provsize": 1048576, "sectorsize": 4096, "keys": [0, 1], "iterations": 1000}"#;
    const RECORDS: Meta = Meta {
        version: 7,
        flags: 0x210,
        ealgo: 22,
        keylen: 256,
        aalgo: Some(18),
        provsize: 1_048_576,
        sectorsize: 4096,
        keys: 3,
        iterations: 1000,
    };

    /// `from_json` of `RECORD` with KEY's value another (JSON).
    fn with(key: &str, value: &str) -> Option<Meta> {
        let mut record = json(RECORD);
        record.put(key, json(value));
        from_json(&record)
    }

    /// `from_json` of `RECORD` without these keys.
    fn without(keys: &[&str]) -> Option<Meta> {
        let mut record = json(RECORD);
        if let Value::Obj(fields) = &mut record {
            fields.retain(|(key, _)| !keys.contains(&key.as_str()));
        }
        from_json(&record)
    }

    #[test]
    fn a_record_read_back() {
        // autorewritten
        assert_eq!(from_json(&json(RECORD)), Some(RECORDS));
        for not_a_record in ["null", "7", "[]", "{}"] {
            assert_eq!(from_json(&json(not_a_record)), None);
        }
        // What load can't do without, and what it can.
        for needed in ["version", "keylen", "sectorsize"] {
            assert_eq!(without(&[needed]), None, "{needed}");
        }
        assert_eq!(without(&["flags", "flags_raw"]), None);
        assert_eq!(without(&["ealgo", "ealgo_id"]), None);
        let least = Meta {
            aalgo: None,
            provsize: 0,
            keys: 1,
            iterations: -1,
            ..RECORDS
        };
        assert_eq!(
            without(&["aalgo", "aalgo_id", "provsize", "keys", "iterations"]),
            Some(least)
        );
        // A key that is there twice: the first counts.
        let twice = RECORD.replacen('{', r#"{"keylen": 128,"#, 1);
        assert_eq!(from_json(&json(&twice)).map(|m| m.keylen), Some(128));
    }

    /// Whatever `details` writes of a sector comes back the same.
    #[test]
    fn every_versions_details_read_back() {
        // autorewritten
        for version in [0, 1, 7, 8] {
            for (flags, iterations) in [(0, 0), (0x4012, -1), (u32::MAX, i32::MAX)] {
                let sector =
                    sample::sector(version, flags, 21, 192, 20, 1 << 40, 512, 2, iterations, 0);
                let m = decode(&sector).unwrap();
                let mut details = m.details().build();
                details.put("version", version);
                assert_eq!(from_json(&details), Some(m));
            }
        }
    }

    /// Only a JSON number that isn't negative and has no fraction is one.
    /// (The version may be a text too, and `iterations` negative.)
    #[test]
    fn what_is_no_number() {
        // autorewritten
        for no in ["null", "true", "-1", "7.0", r#""256""#, "[256]"] {
            for needed in ["version", "keylen", "sectorsize"] {
                if (needed, no) != ("version", r#""256""#) {
                    assert_eq!(with(needed, no), None, "{needed}: {no}");
                }
            }
            assert_eq!(with("provsize", no).unwrap().provsize, 0, "{no}");
            // An algorithm then goes by its name.
            assert_eq!(with("ealgo_id", no).unwrap().ealgo, 16, "{no}");
            assert_eq!(with("aalgo_id", no).unwrap().aalgo, Some(7), "{no}");
        }
        for no in ["null", "7.0", r#""256""#, "9223372036854775808"] {
            assert_eq!(with("iterations", no).unwrap().iterations, -1, "{no}");
        }
        assert_eq!(with("iterations", "-5").unwrap().iterations, -5);
        assert_eq!(with("iterations", "0").unwrap().iterations, 0);
    }

    /// `RustAudit1` H2-05: such a number should be refused one day; until
    /// then it's cut to its field's low bits.
    #[test]
    fn a_number_too_big_is_cut() {
        // autorewritten
        assert_eq!(with("version", "4294967303").unwrap().version, 7);
        assert_eq!(with("ealgo_id", "65558").unwrap().ealgo, 22);
        assert_eq!(with("keylen", "65792").unwrap().keylen, 256);
        assert_eq!(with("aalgo_id", "65554").unwrap().aalgo, Some(18));
        assert_eq!(with("sectorsize", "4294971392").unwrap().sectorsize, 4096);
        for (number, cut) in [("4294967295", -1), ("2147483648", i32::MIN)] {
            assert_eq!(with("iterations", number).unwrap().iterations, cut);
        }
        // These fit.
        let max = u64::MAX;
        assert_eq!(with("provsize", &max.to_string()).unwrap().provsize, max);
        assert_eq!(with("version", "4294967295").unwrap().version, u32::MAX);
    }

    #[test]
    fn the_version_may_be_a_text() {
        // autorewritten
        for (text, version) in [
            ("7", Some(7)),
            ("+7", Some(7)),
            ("0", Some(0)),
            // A newer one is load's to refuse.
            ("8", Some(8)),
            ("4294967295", Some(u32::MAX)),
            ("4294967296", None),
            ("", None),
            (" 7", None),
            ("-1", None),
            ("0x7", None),
        ] {
            let quoted = format!("\"{text}\"");
            assert_eq!(with("version", &quoted).map(|m| m.version), version);
        }
    }

    #[test]
    fn the_flags_from_hex() {
        // autorewritten
        for (raw, flags) in [
            ("0x282", Some(0x282)),
            ("282", Some(0x282)),
            ("0xAbC", Some(0xabc)),
            ("0x0", Some(0)),
            ("0xffffffff", Some(u32::MAX)),
            ("0x0x282", Some(0x282)),
            ("0x+282", Some(0x282)),
            // Not these, though `flags` has names.
            ("0x100000000", None),
            ("0X282", None),
            ("0x", None),
            ("", None),
            ("-0x1", None),
            ("0x-1", None),
            (" 0x282", None),
            ("BOOT", None),
        ] {
            let quoted = format!("\"{raw}\"");
            assert_eq!(with("flags_raw", &quoted).map(|m| m.flags), flags, "{raw}");
        }
    }

    #[test]
    fn the_flags_from_names() {
        // autorewritten
        // No text in `flags_raw`: as if it weren't there.
        for no_text in ["642", "null", "[]"] {
            assert_eq!(with("flags_raw", no_text).unwrap().flags, 0x2);
        }
        let by_names = |names: &str| {
            let mut record = json(RECORD);
            record.put("flags_raw", Value::Null);
            record.put("flags", json(names));
            from_json(&record).map(|m| m.flags)
        };
        for (bit, name) in FLAGS {
            assert_eq!(by_names(&format!("[\"{name}\"]")), Some(bit), "{name}");
        }
        for (names, flags) in [
            ("[]", Some(0)),
            (r#"["AUTORESIZE", "BOOT", "GELIBOOT"]"#, Some(0x282)),
            // What isn't a name is skipped.
            (r#"["BOOT", "boot", "0x4000", "", 16, null]"#, Some(0x2)),
            // Added up, not OR-ed.
            (r#"["BOOT", "BOOT"]"#, Some(0x4)),
            ("null", None),
            (r#""BOOT""#, None),
        ] {
            assert_eq!(by_names(names), flags, "{names}");
        }
    }

    #[test]
    fn an_algorithm_by_number_or_name() {
        // autorewritten
        // An unknown number is load's to refuse.
        assert_eq!(with("ealgo_id", "99").unwrap().ealgo, 99);
        assert_eq!(with("aalgo_id", "0").unwrap().aalgo, Some(0));
        let by_names = |ealgo: &str, aalgo: &str| {
            let mut record = json(RECORD);
            for (key, value) in [("ealgo", ealgo), ("aalgo", aalgo)] {
                record.put(key, value);
                record.put(&format!("{key}_id"), Value::Null);
            }
            from_json(&record).map(|m| (m.ealgo, m.aalgo))
        };
        for (id, name) in EALGOS {
            assert_eq!(by_names(name, ""), Some((id, None)));
            assert_eq!(by_names(&name.to_lowercase(), ""), Some((id, None)));
        }
        for (id, name) in AALGOS {
            assert_eq!(by_names("NULL", name), Some((16, Some(id))));
            let lower = name.to_lowercase();
            assert_eq!(by_names("null", &lower), Some((16, Some(id))));
        }
        // Without an ealgo there is nothing to make; an aalgo may be missing.
        for unknown in ["", "ROT13", "AES", " AES-XTS", "HMAC/SHA1"] {
            assert_eq!(by_names(unknown, "HMAC/SHA1"), None, "{unknown}");
        }
        assert_eq!(by_names("AES-XTS", "AES-XTS"), Some((22, None)));
    }

    #[test]
    fn the_key_slots_from_a_list() {
        // autorewritten
        for (list, keys) in [
            ("[0]", 0b01),
            ("[1]", 0b10),
            ("[1, 0]", 0b11),
            ("[1, 1]", 0b10),
            ("[]", 0),
            // Slots that can't be are skipped, however big.
            (r#"[2, 8, 64, 256, -1, "0", null, 1]"#, 0b10),
            // No list: slot 0.
            ("null", 0b01),
            ("2", 0b01),
        ] {
            assert_eq!(with("keys", list).unwrap().keys, keys, "{list}");
        }
    }
}
