//! An unmounted FAT ESP through the dump's image (`other::esp_image`,
//! `fatfs::used`) and write-table's main: only its metadata and allocated
//! clusters are stored, so leftover bytes in its free clusters (an earlier
//! install's, as on the A100's GhostBSD ESP) neither count against
//! `ESP_IMAGE_MAX` nor come back: the restored ESP has the source's boot
//! sector, FATs, directories and files byte for byte, and zeros in every
//! free cluster.  A FAT whose chains are damaged, and anything not FAT, are
//! kept whole as before; an image from before `esp_image_format` (the
//! whole partition's non-zero runs) still loads; a damaged one doesn't.

use super::*;
use crate::bytes::MemSource;
use crate::fatfs::testimg::{self, Geometry, dir, file};
use crate::fatfs::{Kind, Volume};
use crate::json::Obj;

const MIB: usize = 1 << 20;

fn data_start(g: &Geometry) -> usize {
    (g.reserved + 2 * g.fatsz) * 512 + g.root_entries * 32
}

fn cluster_bytes(g: &Geometry) -> usize {
    g.spc * 512
}

fn clusters(g: &Geometry) -> usize {
    (g.total as usize * 512 - data_start(g)) / cluster_bytes(g)
}

/// Cluster C's bytes in an image of G.
fn cl(g: &Geometry, c: usize) -> std::ops::Range<usize> {
    let o = data_start(g) + (c - 2) * cluster_bytes(g);
    o..o + cluster_bytes(g)
}

/// Cluster C's entry in IMG's first FAT (decoded here, not by fatfs).
fn entry(img: &[u8], g: &Geometry, c: usize) -> u32 {
    let base = g.reserved * 512;
    match g.kind {
        Kind::Fat12 => {
            let o = base + c + c / 2;
            let x = u32::from(u16::from_le_bytes([img[o], img[o + 1]]));
            if c % 2 == 0 { x & 0xfff } else { x >> 4 }
        }
        Kind::Fat16 => u32::from(u16::from_le_bytes([img[base + 2 * c], img[base + 2 * c + 1]])),
        Kind::Fat32 => {
            u32::from_le_bytes(img[base + 4 * c..base + 4 * c + 4].try_into().unwrap()) & 0x0fff_ffff
        }
    }
}

/// Sets cluster C's entry to V in both FATs of IMG.
fn set_entry(img: &mut [u8], g: &Geometry, c: usize, v: u32) {
    for f in 0..2 {
        let base = (g.reserved + f * g.fatsz) * 512;
        match g.kind {
            Kind::Fat12 => {
                let o = base + c + c / 2;
                if c % 2 == 0 {
                    img[o] = v as u8;
                    img[o + 1] = (img[o + 1] & 0xf0) | ((v >> 8) as u8 & 0x0f);
                } else {
                    img[o] = (img[o] & 0x0f) | ((v << 4) as u8);
                    img[o + 1] = (v >> 4) as u8;
                }
            }
            Kind::Fat16 => img[base + 2 * c..base + 2 * c + 2].copy_from_slice(&(v as u16).to_le_bytes()),
            Kind::Fat32 => img[base + 4 * c..base + 4 * c + 4].copy_from_slice(&v.to_le_bytes()),
        }
    }
}

fn free(img: &[u8], g: &Geometry) -> Vec<usize> {
    (2..clusters(g) + 2).filter(|&c| entry(img, g, c) == 0).collect()
}

/// IMG with every free cluster full of old bytes (never zero).
fn dirty(img: &[u8], g: &Geometry) -> Vec<u8> {
    let mut d = img.to_vec();
    for c in free(img, g) {
        for (i, b) in d[cl(g, c)].iter_mut().enumerate() {
            *b = ((c * 7 + i) % 253) as u8 | 0x80;
        }
    }
    d
}

fn nonzero(b: &[u8]) -> usize {
    b.chunks(512).filter(|c| !crate::bytes::is_zero(c)).map(<[u8]>::len).sum()
}

fn pattern(n: usize, k: u32) -> Vec<u8> {
    (0..n as u32).map(|i| ((i * k) % 251) as u8 | 1).collect()
}

fn tree() -> Vec<testimg::Node> {
    vec![
        dir(
            "EFI",
            vec![
                dir("BOOT", vec![file("BOOTX64.EFI", pattern(40_000, 3))]),
                dir("ghostbsd", vec![file("loader.efi", pattern(20_000, 5))]),
            ],
        ),
        file("README.txt", b"BackOtter"),
    ]
}

fn geometries() -> Vec<(&'static str, Geometry)> {
    let g = |kind, total, spc, reserved, fatsz, root_entries| Geometry {
        kind,
        total,
        spc,
        reserved,
        fatsz,
        root_entries,
        first: 2,
    };
    vec![
        ("FAT12", g(Kind::Fat12, 4096, 4, 4, 8, 512)),
        ("FAT16", g(Kind::Fat16, 32768, 4, 4, 64, 512)),
        ("FAT32", g(Kind::Fat32, 65536, 8, 32, 65, 0)),
    ]
}

/// The dump's keys for ESP (`esp_image`, `esp_image_format` or
/// `esp_image_too_big`), the partition 1 MiB into a disk.
fn dump(esp: &[u8]) -> Value {
    let mut disk = vec![0u8; MIB];
    disk.extend_from_slice(esp);
    disk.extend(vec![0u8; MIB]);
    let mut json = Obj::new();
    json.put("type", crate::parttable::ESP);
    let f = crate::other::Found {
        name: "nda0p1".into(),
        number: 1,
        start: MIB as u64,
        size: esp.len() as u64,
        json,
        contents: vec![],
    };
    let mut extra = Obj::new();
    crate::other::esp_image(&MemSource(disk), &f, &[], &mut extra);
    extra.build()
}

/// The disk of `dump`, its partition with the keys in KEYS.
fn disk(len: usize, keys: &Value) -> Value {
    let size = len + 2 * MIB;
    let mut extra = String::new();
    for k in ["esp_image", "esp_image_format"] {
        if let Some(v) = keys.get(k) {
            extra.push_str(&format!(r#", "{k}": {}"#, v.compact()));
        }
    }
    crate::json::parse(&format!(
        r#"{{"name": "nda0", "size_bytes": {size}, "partition_table": {{"type": "dos", "sector_size": 512}},
          "partitions": [{{"number": 1, "start_lba": 2048, "sectors": {}, "size_bytes": {len}, "type": "0xef",
            "content": {{"type": "vfat"}}{extra}}}]}}"#,
        len / 512
    ))
    .unwrap()
}

/// D through write-table's main onto a device full of old bytes: the
/// partition's bytes after.
fn restore(d: &Value, len: usize) -> Vec<u8> {
    let size = len + 2 * MIB;
    let t = crate::testutil::TempDir::new("writetable-esp-fat");
    let dev = t.path().join("dev");
    let junk: Vec<u8> = (0..size).map(|i| (i % 249) as u8 | 0x40).collect();
    std::fs::write(&dev, &junk).unwrap();
    let layout = t.path().join("layout.json");
    std::fs::write(&layout, format!(r#"{{"storage": {{"disks": [{}]}}}}"#, d.compact())).unwrap();
    let arg = |p: &std::path::Path| p.to_string_lossy().into_owned();
    assert_eq!(main(&[arg(&layout), "nda0".into(), arg(&dev), size.to_string()]), 0);
    let out = std::fs::read(&dev).unwrap();
    assert!(out[MIB + len..] == junk[MIB + len..], "past the ESP");
    out[MIB..MIB + len].to_vec()
}

fn format_of(keys: &Value) -> &Value {
    keys.get("esp_image_format").expect("an esp_image_format")
}

fn num(v: &Value, k: &str) -> u64 {
    v.get_u64_lenient(k).unwrap_or_else(|| panic!("no {k}: {}", v.compact()))
}

/// Every file of `tree` reads back from IMG as it was written.
fn files_read_back(img: &[u8]) {
    let src = MemSource(img.to_vec());
    let v = Volume::open(&src).unwrap();
    for (path, want) in [
        ("EFI/BOOT/BOOTX64.EFI", pattern(40_000, 3)),
        ("EFI/ghostbsd/loader.efi", pattern(20_000, 5)),
        ("README.txt", b"BackOtter".to_vec()),
    ] {
        let e = v.find(path).unwrap().unwrap_or_else(|| panic!("no {path}"));
        assert_eq!(v.read_file(&e, 1 << 20).unwrap(), want, "{path}");
    }
}

/// FAT12, FAT16 and FAT32: free clusters full of old bytes aren't stored
/// (the image is its metadata and files, a fraction of the partition's
/// non-zero bytes), and come back zeros; everything else, boot sector,
/// FATs, root and every allocated cluster, comes back byte for byte, so
/// the restored ESP is the clean source exactly, and its own dump's image
/// is the source's (what bs1-verify compares).
#[test]
fn free_clusters_are_not_stored_and_come_back_zeros() {
    for (name, g) in geometries() {
        let clean = testimg::fat(g, 0x1a2b_3c4d, "ESP", &tree());
        let src = dirty(&clean, &g);
        let keys = dump(&src);
        let f = format_of(&keys);
        assert_eq!(f.get("kind").and_then(Value::as_str), Some("fat"), "{name}");
        assert_eq!(f.get("fat").and_then(Value::as_str), Some(name));
        assert_eq!(num(f, "version"), crate::other::ESP_IMAGE_VERSION);
        let used = clusters(&g) - free(&clean, &g).len();
        assert_eq!(num(f, "allocated_clusters"), used as u64, "{name}");
        let stored = num(f, "stored_bytes") as usize;
        assert_eq!(stored, nonzero(&clean), "{name}: the clean source's non-zero bytes");
        assert!(stored * 4 < nonzero(&src), "{name}: {stored} of {}", nonzero(&src));
        let out = restore(&disk(src.len(), &keys), src.len());
        assert_eq!(out[..data_start(&g)], src[..data_start(&g)], "{name}: boot sector, FATs, root");
        for c in 2..clusters(&g) + 2 {
            if entry(&src, &g, c) == 0 {
                assert!(crate::bytes::is_zero(&out[cl(&g, c)]), "{name}: free cluster {c}");
            } else {
                assert_eq!(out[cl(&g, c)], src[cl(&g, c)], "{name}: cluster {c}");
            }
        }
        assert!(out == clean, "{name}: the restored ESP is the clean source");
        files_read_back(&out);
        let again = dump(&out);
        assert_eq!(again.get("esp_image"), keys.get("esp_image"), "{name}");
        assert_eq!(num(format_of(&again), "crc32"), num(f, "crc32"));
    }
}

/// A file whose chain jumps: a cluster moved far up the volume, its old
/// place now free (and holding its old bytes).  The jump is followed: the
/// file comes back whole, its old place zeros.
#[test]
fn a_fragmented_file_comes_back_whole() {
    for (name, g) in geometries() {
        let mut img = testimg::fat(g, 0x1a2b_3c4d, "ESP", &tree());
        let first = {
            let src = MemSource(img.clone());
            let v = Volume::open(&src).unwrap();
            v.find("EFI/BOOT/BOOTX64.EFI").unwrap().unwrap().cluster as usize
        };
        let (prev, mid) = (first + 1, first + 2);
        assert_eq!(entry(&img, &g, prev), mid as u32);
        let far = clusters(&g) - 3;
        assert_eq!(entry(&img, &g, far), 0);
        let data = img[cl(&g, mid)].to_vec();
        img[cl(&g, far)].copy_from_slice(&data);
        let next = entry(&img, &g, mid);
        set_entry(&mut img, &g, prev, far as u32);
        set_entry(&mut img, &g, far, next);
        set_entry(&mut img, &g, mid, 0);
        let clean = {
            let mut c = img.clone();
            c[cl(&g, mid)].fill(0);
            c
        };
        let src = dirty(&clean, &g);
        assert!(src[cl(&g, mid)] != data[..], "{name}: its old place has old bytes");
        let keys = dump(&src);
        assert_eq!(format_of(&keys).get("kind").and_then(Value::as_str), Some("fat"));
        let out = restore(&disk(src.len(), &keys), src.len());
        files_read_back(&out);
        assert!(crate::bytes::is_zero(&out[cl(&g, mid)]), "{name}: its old place");
        assert_eq!(out[cl(&g, far)], data[..], "{name}: its new place");
        assert!(out == clean, "{name}");
    }
}

/// A chain that loops (or a boot sector that isn't FAT's, exFAT's here):
/// nothing is guessed, the whole partition's non-zero bytes are kept
/// (kind raw, saying why), and the restore is the source exactly, old
/// bytes and all.
#[test]
fn a_damaged_fat_or_not_fat_is_kept_whole() {
    let (_, g) = geometries()[1];
    let clean = testimg::fat(g, 0x1a2b_3c4d, "ESP", &tree());
    let readme = {
        let src = MemSource(clean.clone());
        let v = Volume::open(&src).unwrap();
        v.find("README.txt").unwrap().unwrap().cluster as usize
    };
    let mut looped = dirty(&clean, &g);
    set_entry(&mut looped, &g, readme, readme as u32);
    let mut exfat = dirty(&clean, &g);
    exfat[3..11].copy_from_slice(b"EXFAT   ");
    for (src, why) in [(looped, "loops"), (exfat, "exFAT")] {
        let keys = dump(&src);
        let f = format_of(&keys);
        assert_eq!(f.get("kind").and_then(Value::as_str), Some("raw"));
        let w = f.get("why").and_then(Value::as_str).unwrap();
        assert!(w.contains(why), "{w}");
        assert_eq!(num(f, "stored_bytes") as usize, nonzero(&src));
        assert!(restore(&disk(src.len(), &keys), src.len()) == src, "{why}");
    }
}

/// An image from before `esp_image_format` (the whole partition's
/// non-zero 512-byte runs, no checksum) still loads, old bytes and all.
/// One that has the format is checked: a changed byte, another version, an
/// unknown kind, no crc32 or the wrong size are refused before anything
/// is written.
#[test]
fn old_images_load_and_damaged_ones_are_refused() {
    let (_, g) = geometries()[1];
    let src = dirty(&testimg::fat(g, 0x1a2b_3c4d, "ESP", &tree()), &g);
    let mut old = Vec::new();
    for (i, c) in src.chunks(512).enumerate() {
        if !crate::bytes::is_zero(c) {
            old.push(
                Obj::new()
                    .set("offset", (i * 512) as u64)
                    .set("b64", crate::bytes::base64(c))
                    .build(),
            );
        }
    }
    let old = Obj::new().set("esp_image", Value::Arr(old)).build();
    assert!(restore(&disk(src.len(), &old), src.len()) == src, "an old image");
    let keys = dump(&src);
    let size = (src.len() + 2 * MIB) as u64;
    assert!(plan(&disk(src.len(), &keys), size).is_ok());
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut k = keys.clone();
        edit(&mut k);
        plan(&disk(src.len(), &k), size).unwrap_err()
    };
    let set_fmt = |k: &mut Value, key: &str, v: Value| {
        let Some(Value::Obj(f)) = k.get_mut("esp_image_format") else { panic!() };
        f.retain(|(x, _)| x != key);
        if !v.is_null() {
            f.push((key.to_string(), v));
        }
    };
    let e = with(&|k| {
        let Some(Value::Arr(chunks)) = k.get_mut("esp_image") else { panic!() };
        let Some(Value::Obj(c)) = chunks.last_mut() else { panic!() };
        for (key, v) in c.iter_mut() {
            if key == "b64" {
                let mut b = unbase64(v.as_str().unwrap()).unwrap();
                b[0] ^= 1;
                *v = Value::Str(crate::bytes::base64(&b));
            }
        }
    });
    assert!(e.contains("damaged") && e.contains("partition 1"), "{e}");
    let e = with(&|k| set_fmt(k, "version", Value::from(3u64)));
    assert!(e.contains("version 3"), "{e}");
    let e = with(&|k| set_fmt(k, "kind", Value::from("zip")));
    assert!(e.contains("kind"), "{e}");
    let e = with(&|k| set_fmt(k, "crc32", Value::Null));
    assert!(e.contains("no crc32"), "{e}");
    let e = with(&|k| set_fmt(k, "stored_bytes", Value::from(1u64)));
    assert!(e.contains("damaged"), "{e}");
}

/// The A100's case: a 100 MiB FAT32 ESP of a few files with 70 MiB of an
/// earlier install's bytes in its free clusters is imaged (its old bytes
/// aren't stored), where the whole partition's 70 MiB would be over
/// `ESP_IMAGE_MAX`; 70 MiB of files is still too big, and so is a damaged
/// one's 70 MiB of old bytes, kept whole.
#[test]
fn the_cap_is_on_the_bytes_stored() {
    let g = Geometry {
        kind: Kind::Fat32,
        total: 204_800,
        spc: 8,
        reserved: 32,
        fatsz: 200,
        root_entries: 0,
        first: 2,
    };
    let clean = testimg::fat(g, 0x1a2b_3c4d, "ESP", &tree());
    let mut src = clean.clone();
    let junk = 70 * MIB / cluster_bytes(&g);
    for c in free(&clean, &g).into_iter().take(junk) {
        src[cl(&g, c)].fill(0xa5);
    }
    assert!(nonzero(&src) > crate::other::ESP_IMAGE_MAX);
    let keys = dump(&src);
    assert!(keys.get("esp_image_too_big").is_none(), "{}", format_of(&keys).compact());
    assert_eq!(num(format_of(&keys), "stored_bytes") as usize, nonzero(&clean));
    assert!(restore(&disk(src.len(), &keys), src.len()) == clean);
    // Damaged: kept whole, so too big.
    let first = {
        let s = MemSource(clean.clone());
        let v = Volume::open(&s).unwrap();
        v.find("README.txt").unwrap().unwrap().cluster as usize
    };
    set_entry(&mut src, &g, first, first as u32);
    let keys = dump(&src);
    assert_eq!(keys.get("esp_image_too_big"), Some(&Value::Bool(true)));
    assert!(keys.get("esp_image").is_none());
    assert_eq!(format_of(&keys).get("kind").and_then(Value::as_str), Some("raw"));
    // 70 MiB of files.
    let big = testimg::fat(
        g,
        0x1a2b_3c4d,
        "ESP",
        &[file("BIG.BIN", pattern(70 * MIB, 7))],
    );
    let keys = dump(&big);
    assert_eq!(keys.get("esp_image_too_big"), Some(&Value::Bool(true)));
    let f = format_of(&keys);
    assert_eq!(f.get("kind").and_then(Value::as_str), Some("fat"));
    assert_eq!(num(f, "stored_bytes_over") as usize, crate::other::ESP_IMAGE_MAX);
}

/// Every file under DIR of V, path and bytes, depth first.
fn walk(v: &Volume<'_>, dir: Option<&crate::fatfs::Entry>, at: &str, out: &mut Vec<(String, Vec<u8>)>) {
    for e in v.read_dir(dir).unwrap() {
        let p = format!("{at}/{}", e.name);
        if e.dir {
            walk(v, Some(&e), &p, out);
        } else {
            out.push((p, v.read_file(&e, 1 << 30).unwrap()));
        }
    }
}

/// A real ESP's bytes (a raw partition image a FreeBSD or GhostBSD
/// installer made, in `BKO_ESP_IMAGE`, a comma-separated list): imaged as
/// a FAT, restored onto old bytes, its files and directories read back
/// the same and every sector the source's or zeros; with its free
/// clusters dirtied first, the restore is the same.  By hand only:
/// `BKO_ESP_IMAGE=a.img,b.img cargo test -- --ignored real_esps_round_trip`.
#[test]
#[ignore = "needs BKO_ESP_IMAGE"]
fn real_esps_round_trip() {
    let list = std::env::var("BKO_ESP_IMAGE").expect("BKO_ESP_IMAGE");
    for path in list.split(',') {
        let src = std::fs::read(path).unwrap();
        let keys = dump(&src);
        let f = format_of(&keys);
        assert_eq!(f.get("kind").and_then(Value::as_str), Some("fat"), "{path}: {}", f.compact());
        let out = restore(&disk(src.len(), &keys), src.len());
        let (a, b) = (MemSource(src.clone()), MemSource(out.clone()));
        let (va, vb) = (Volume::open(&a).unwrap(), Volume::open(&b).unwrap());
        let (mut fa, mut fb) = (Vec::new(), Vec::new());
        walk(&va, None, "", &mut fa);
        walk(&vb, None, "", &mut fb);
        assert!(!fa.is_empty() && fa == fb, "{path}: the files");
        let (mut same, mut zeroed) = (0usize, 0usize);
        for (x, y) in src.chunks(512).zip(out.chunks(512)) {
            if x == y {
                same += 1;
            } else {
                assert!(crate::bytes::is_zero(y), "{path}: a sector neither the source's nor zeros");
                zeroed += 1;
            }
        }
        // Its free space dirtied: the same restore.
        let u = crate::fatfs::used::used(&a).unwrap();
        let mut dirty = vec![0xa5u8; src.len()];
        for &(o, l) in &u.spans {
            dirty[o as usize..(o + l) as usize].copy_from_slice(&src[o as usize..(o + l) as usize]);
        }
        let dk = dump(&dirty);
        assert_eq!(dk.get("esp_image"), keys.get("esp_image"), "{path}: dirtied, the same image");
        assert!(restore(&disk(dirty.len(), &dk), dirty.len()) == out, "{path}: dirtied, the same restore");
        eprintln!(
            "{path}: {} {} bytes, {} files ({} bytes), {} of {} clusters allocated; stored {} bytes in {} runs (non-zero in the source {}, dirtied {}); restore: {same} sectors the source's, {zeroed} zeroed; crc32 {:#010x}",
            f.get("fat").and_then(Value::as_str).unwrap_or("?"),
            src.len(),
            fa.len(),
            fa.iter().map(|(_, b)| b.len()).sum::<usize>(),
            num(f, "allocated_clusters"),
            num(f, "clusters"),
            num(f, "stored_bytes"),
            keys.get("esp_image").and_then(Value::as_array).map_or(0, Vec::len),
            nonzero(&src),
            nonzero(&dirty),
            num(f, "crc32"),
        );
    }
}
