//! Each target's seeds (docs/design/ottergrind2.md §4.1's Seeds column),
//! from the repo: D9's samples (holt/tests/fixtures/d9/samples.txt, the
//! sparse `.d9` devices as they are), the corpus dumps (holt/tests/corpus/
//! */src.json), holt's fixtures, and a few made here where the repo keeps
//! none in a file (EFI load options from efi.rs's own test text, a stick
//! marker, events and lock lines; two corpus dumps given a hidden mount,
//! `covered_seeds`).  `og2-replay seeds TARGET DIR` writes
//! them; a fuzz job starts from them and the merged corpus.  squashfs,
//! grubenv, softraid and atimes start empty (§4.1).

use crate::holt::{bytes::lzma_seed, devices::seed_input, text::arm_of};
use bko_holt::json::{self, Value};
use std::path::{Path, PathBuf};

pub type Seed = (String, Vec<u8>);

/// D9's samples: (name, kind, path).
pub fn d9_samples(root: &Path) -> Vec<(String, String, PathBuf)> {
    let fx = root.join("holt/tests/fixtures");
    let Ok(m) = std::fs::read_to_string(fx.join("d9/samples.txt")) else { return Vec::new() };
    m.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() == 3).then(|| (f[0].to_string(), f[1].to_string(), fx.join(f[2])))
        })
        .collect()
}

fn read(p: &Path) -> Option<Vec<u8>> {
    std::fs::read(p).ok()
}

/// The corpus dumps: (guest, src.json's bytes).
pub fn corpus(root: &Path) -> Vec<(String, Vec<u8>)> {
    let dir = root.join("holt/tests/corpus");
    let mut out: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let g = e.file_name().to_string_lossy().into_owned();
            read(&e.path().join("src.json")).map(|b| (g, b))
        })
        .collect();
    out.sort();
    out
}

/// The corpus's plan documents (`--json` plans): (guest, bytes).
fn corpus_plans(root: &Path) -> Vec<(String, Vec<u8>)> {
    let dir = root.join("holt/tests/corpus");
    let mut out: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read(&e.path().join("plan.json")).map(|b| (e.file_name().to_string_lossy().into_owned(), b)))
        .collect();
    out.sort();
    out
}

/// Files in holt/tests/fixtures/DIR (sorted).
fn fixtures(root: &Path, dir: &str) -> Vec<(String, Vec<u8>)> {
    let d = root.join("holt/tests/fixtures").join(dir);
    let mut v: Vec<_> = std::fs::read_dir(&d)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| read(&e.path()).map(|b| (format!("{dir}-{}", e.file_name().to_string_lossy()), b)))
        .collect();
    v.sort();
    v
}

/// Every subtree of V under KEY.
fn under(v: &Value, key: &str, out: &mut Vec<Value>) {
    match v {
        Value::Obj(kv) => {
            for (k, x) in kv {
                if k == key {
                    out.push(x.clone());
                }
                under(x, key, out);
            }
        }
        Value::Arr(a) => a.iter().for_each(|x| under(x, key, out)),
        _ => {}
    }
}

/// Every multi-line string of V: command output and config files the
/// dumps carry.
fn texts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Str(s) if s.contains('\n') && s.len() >= 16 && s.len() <= 64 << 10 && !out.contains(s) => out.push(s.clone()),
        Value::Obj(kv) => kv.iter().for_each(|(_, x)| texts(x, out)),
        Value::Arr(a) => a.iter().for_each(|x| texts(x, out)),
        _ => {}
    }
}

fn parsed(b: &[u8]) -> Option<Value> {
    json::parse(std::str::from_utf8(b).ok()?).ok()
}

fn prefixed(a: u8, b: &[u8]) -> Vec<u8> {
    let mut v = vec![a];
    v.extend_from_slice(b);
    v
}

/// EFI load options from efi.rs's own test text (`real::BOOT*`), less
/// their 4 attribute bytes, as D9's loadopt samples.
fn efi_load_options(root: &Path) -> Vec<Seed> {
    let Ok(src) = std::fs::read_to_string(root.join("holt/src/efi.rs")) else { return Vec::new() };
    let mut out = Vec::new();
    for l in src.lines() {
        let l = l.trim();
        let Some(rest) = l.strip_prefix("pub(crate) const BOOT") else { continue };
        let Some((name, val)) = rest.split_once(": &str = \"") else { continue };
        let h: String = val.trim_end_matches("\";").chars().filter(char::is_ascii_hexdigit).collect();
        let b: Vec<u8> = (0..h.len() / 2).filter_map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()).collect();
        if b.len() > 4 {
            out.push((format!("efi-boot{}", name.to_ascii_lowercase()), b[4..].to_vec()));
        }
    }
    out
}

/// A tmpfs mounted over the ESP, the last of the dump's mounts: nothing of
/// it is seen (no `seen`), and the backup has no source there.
fn esp_under_tmpfs(d: &mut Value) -> Option<()> {
    let at = "/boot/efi";
    let esp = d.at_mut(&["storage", "mounts"])?.as_array_mut()?.last_mut().filter(|m| m.get_str("target") == Some(at))?;
    // What is asked for its size is what is seen there.
    esp.put("size_bytes", 1u64 << 30);
    esp.put("used_bytes", 0u64);
    esp.put("available_bytes", 1u64 << 30);
    esp.put("covered_by", json::parse(r#"{"target":"/boot/efi","source":"tmpfs","fstype":"tmpfs","device":null,"root":"/"}"#).ok()?);
    d.at_mut(&["storage", "backup_sources"])?.as_array_mut()?.retain(|s| s.get_str("from") != Some(at));
    let said = "vda1 holds vfat \"ESP\" that is mounted at /boot/efi but hidden there by a tmpfs, which is mounted over it: no backup of files has what is on it, and a restore brings back at most the boot loader; if it holds data, unmount what hides it, then dump and back up again, or back it up another way";
    d.at_mut(&["warnings"])?.as_array_mut()?.push(Value::Str(said.into()));
    Some(())
}

/// /home/me bound over /home, a btrfs's subvolume: `seen` is `part`, and the
/// backup's source there is /home still.  The bind is a mount of the dump
/// too, one that nothing hides (null).
fn home_under_bind(d: &mut Value) -> Option<()> {
    let at = "/home";
    let mounts = d.at_mut(&["storage", "mounts"])?.as_array_mut()?;
    let home = mounts.iter_mut().find(|m| m.get_str("target") == Some(at) && m.get_str("root") == Some("/@home"))?;
    let mut bind = home.clone();
    home.put("covered_by", json::parse(r#"{"target":"/home","source":"/dev/vda2","fstype":"btrfs","device":"vda2","root":"/@home/me","subvol":"/@home","seen":"part"}"#).ok()?);
    bind.put("root", "/@home/me");
    bind.put("alias_of", at);
    bind.put("covered_by", Value::Null);
    mounts.push(bind);
    let fs = d.at_mut(&["storage", "btrfs"])?.as_array_mut()?.first_mut()?;
    let of = fs.get_mut("mounted_subvolumes")?.as_array_mut()?;
    let i = of.iter().position(|m| m.get_str("target") == Some(at))?;
    of.insert(i, of[i].clone());
    // Those of a hidden subvolume can't be read.
    fs.get_mut("subvolumes")?.as_array_mut()?.iter_mut().find(|s| s.get_str("path") == Some("<FS_TREE>/@home"))?.put("properties", Value::Null);
    let said = "vda2 holds btrfs whose subvolume @home is mounted at /home but hidden there by /dev/vda2 (btrfs, only its directory /@home/me), which is mounted over it: no backup of files has the rest of what is on it, and a restore won't bring it back; if it holds data, unmount what hides it, then dump and back up again, or back it up another way";
    d.at_mut(&["warnings"])?.as_array_mut()?.push(Value::Str(said.into()));
    Some(())
}

/// `layout`'s dumps with a mount that another one hides (`covered_by`,
/// holt/src/covered.rs), which no corpus dump has: two of those, with what
/// `dump` writes for such a mount.  The mutator (`jsonmut`) has no list of
/// keys to make one from, so load's reader of it (`Cover::from_json`) is
/// reached from these.  A dump that is gone or has other mounts gives none
/// (tests/seeds.rs fails).
pub fn covered_seeds(root: &Path) -> Vec<Seed> {
    type Edit = fn(&mut Value) -> Option<()>;
    let of: [(&str, &str, Edit); 2] = [("debian13-4kn", "esp-under-tmpfs", esp_under_tmpfs), ("garuda", "home-under-bind", home_under_bind)];
    of.into_iter()
        .filter_map(|(g, what, edit)| {
            let mut d = parsed(&read(&root.join("holt/tests/corpus").join(g).join("src.json"))?)?;
            edit(&mut d)?;
            d.at_mut(&["storage"])?.put("covered_by_recorded", true);
            Some((format!("corpus-{g}-{what}"), d.compact().into_bytes()))
        })
        .collect()
}

/// LVM metadata text from D9's lvm sample: its printable runs with a `{`.
fn lvm_texts(root: &Path) -> Vec<Seed> {
    let mut out = Vec::new();
    for (name, kind, path) in d9_samples(root) {
        if kind != "dev" || !name.starts_with("lvm") {
            continue;
        }
        let Some(b) = read(&path) else { continue };
        let d = crate::device::Device::decode(&b);
        for (i, (_, p)) in d.pieces.iter().enumerate() {
            for (j, run) in p.split(|&c| c == 0).enumerate() {
                if run.len() >= 64 && run.contains(&b'{') {
                    out.push((format!("{name}-{i}-{j}"), run.to_vec()));
                }
            }
        }
    }
    out
}

const MARKER: &str = "{\n  \"format\": \"backotter-image\",\n  \"schema\": 1,\n  \"image_id\": \"backotter-live-linux-0.2.6-x86_64\",\n  \"built\": \"2026-11-20T10:00:00Z\",\n  \"platform\": \"linux\",\n  \"system_schemas\": [1],\n  \"dump_schemas\": [1],\n  \"config_partition\": {\"number\": 3, \"sectors\": 32768, \"label\": \"BACKOTTER\", \"fat_serial\": \"3F2A-9C71\"}\n}\n";

/// A few texts for the `text` arms the dumps may not carry.
const TEXTS: &[(&str, &str)] = &[
    ("mounts::parse_mountinfo", "22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n23 22 0:5 / /mnt/my\\040data rw - tmpfs tmpfs rw\n"),
    ("mounts::parse_fstab", "UUID=1234-ABCD /boot/efi vfat umask=0077 0 1\n/dev/mapper/vg-root / ext4 errors=remount-ro 0 1\n"),
    ("mounts::parse_crypttab", "cryptroot UUID=0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 none luks,discard\n"),
    ("mounts::unescape", "/mnt/a\\040b\\011c\\134"),
    ("osrel::parse", "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nID=debian\nVERSION_ID=\"13\"\n"),
    ("blockdev::parse_udev*", "S:disk/by-uuid/0b7e3c52\nS:disk/by-label/root\nL:0\nE:ID_FS_TYPE=ext4\nE:ID_FS_LABEL_ENC=root\\x20fs\n"),
    ("tz*", "CET-1CEST,M3.5.0,M10.5.0/3\n2026-12-08T10:00:00Z\n"),
    ("mounts::parse_mount_p", "/dev/ada0p2\t\t/\t\tufs\trw\t\t1 1\n/dev/ada1p1\t\t/my data\tufs\trw\t\t2 2\nzroot/a name of more than 24 /mnt/a place of more than 24 zfs\trw,noatime,nfsv4acls 0 0\n"),
    ("load::ufsid::parse_id", "6592f1b3a1b2c3d4\n0000000000000000\n"),
];

/// TARGET's seeds, from the repo at ROOT: none over the target's
/// `max_len` (libFuzzer would cut it, and the cut seed is a different
/// input from the one named).
pub fn seeds(target: &str, root: &Path) -> Vec<Seed> {
    let mut v = all_seeds(target, root);
    if let Some(m) = crate::registry::find(target).and_then(|t| t.max_len) {
        v.retain(|(_, b)| b.len() <= m);
    }
    v
}

fn all_seeds(target: &str, root: &Path) -> Vec<Seed> {
    let fx = root.join("holt/tests/fixtures");
    let samples = d9_samples(root);
    let dev = |pick: &dyn Fn(&str) -> bool, modes: &[u8]| -> Vec<Seed> {
        let mut v = Vec::new();
        for (name, kind, path) in &samples {
            if kind == "dev" && pick(name) {
                if let Some(b) = read(path) {
                    for &m in modes {
                        v.push((format!("d9-{name}-m{m}"), seed_input(m, &b)));
                    }
                }
            }
        }
        v
    };
    let kind = |k: &str| -> Vec<Seed> {
        samples.iter().filter(|s| s.1 == k).filter_map(|(n, _, p)| read(p).map(|b| (format!("d9-{n}"), b))).collect()
    };
    let dumps = corpus(root);
    match target {
        "json" => {
            let mut v: Vec<Seed> = dumps.iter().map(|(g, b)| (format!("corpus-{g}"), b.clone())).collect();
            for d in ["dump-sections-json", "recovery-json", "snapshot-layout-json", "status-json", "stick-copy-json", "stick-json"] {
                v.extend(fixtures(root, d));
            }
            for f in ["aeon-synthetic.json", "microos-fresh.json"] {
                v.extend(read(&fx.join(f)).map(|b| (f.to_string(), b)));
            }
            v
        }
        "parttable" => dev(&|n| n.contains("disk") || n.starts_with("gpt") || n.starts_with("mbr") || n.contains("esp"), &[0, 1]),
        "probe" => {
            let mut v = dev(&|_| true, &[0]);
            v.extend(known_seeds(root));
            v
        }
        "fatfs" => dev(&|n| n.starts_with("fat") || n.contains("esp"), &[0]),
        "luks" => dev(&|n| n.starts_with("luks"), &[0]),
        "geli" => {
            let mut v = Vec::new();
            for (g, b) in &dumps {
                let Some(d) = parsed(b) else { continue };
                let mut found = Vec::new();
                under(&d, "geli", &mut found);
                for (i, x) in found.iter().enumerate() {
                    v.push((format!("corpus-{g}-geli{i}"), prefixed(1, x.compact().as_bytes())));
                }
            }
            v
        }
        "nvlist" => kind("nvlist"),
        "lvmtext" => lvm_texts(root),
        "lzma" => read(&fx.join("lzma/plain.lzma1")).map(|b| vec![("lzma-plain".to_string(), lzma_seed(3, 0, 2, 70000, &b))]).unwrap_or_default(),
        "grubprefix" => {
            let mut v: Vec<Seed> = kind("core").into_iter().map(|(n, b)| (n, prefixed(0, &b))).collect();
            v.extend(kind("efi").into_iter().map(|(n, b)| (n, prefixed(1, &b))));
            v
        }
        "efi" => efi_load_options(root),
        "luksfetch" => {
            let mut v = Vec::new();
            for (g, b) in &dumps {
                if b.windows(12).any(|w| w == b"luks_headers") {
                    v.push((format!("corpus-{g}"), prefixed(0, b)));
                }
            }
            v.push(("bytes".into(), prefixed(1, b"LUKS\xba\xbe\0\x02")));
            v
        }
        "jsonin" => {
            let mut v = vec![("marker".to_string(), prefixed(0, MARKER.as_bytes()))];
            let body = b"{\"format\": \"backotter-system\"}";
            let sum = format!("{}  system.json\n", crate::util::sha256_hex(body));
            let mut s = sum.into_bytes();
            s.push(0);
            s.extend_from_slice(body);
            v.push(("checksum".into(), prefixed(1, &s)));
            for (g, b) in &dumps {
                if b.windows(12).any(|w| w == b"luks_headers") {
                    v.push((format!("headers-{g}"), prefixed(2, b)));
                }
            }
            for (g, b) in dumps.iter().take(6) {
                let Some(d) = parsed(b) else { continue };
                let sys = Value::Obj(vec![
                    ("format".into(), Value::Str("backotter-system".into())),
                    ("schema".into(), Value::UInt(1)),
                    ("machine".into(), Value::Obj(vec![("install_id".into(), Value::Str("0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90".into()))])),
                    ("layout".into(), d),
                ]);
                v.push((format!("snapshot-{g}"), prefixed(3, sys.compact().as_bytes())));
            }
            v
        }
        "secrets" => {
            let mut v = vec![
                ("lilo".to_string(), prefixed(0, b"\x80\x01boot=/dev/sda\nimage=/boot/vmlinuz\n  label=linux\n  read-only\n")),
                ("cifs".into(), prefixed(0, b"\x40\x00//nas/share /mnt cifs username=me,vers=3.0 0 0\n")),
                ("keys".into(), prefixed(1, b"key: 12345-67890-12345-67890-12345-67890-12345-67890 used")),
                ("entropy".into(), prefixed(3, &[0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16])),
            ];
            let w = bko_holt::recovery::from_entropy(&[7u8; 16]);
            let words = w.words().join(" ");
            v.push(("words".into(), prefixed(2, words.as_bytes())));
            v.push(("verdict".into(), prefixed(4, words.as_bytes())));
            v
        }
        "text" => {
            let mut all = Vec::new();
            for (_, b) in &dumps {
                if let Some(d) = parsed(b) {
                    texts(&d, &mut all);
                }
            }
            all.truncate(400);
            let n = crate::holt::text::ARMS.len();
            let mut v = Vec::new();
            for (i, s) in all.iter().enumerate() {
                let a = (i % n) as u8;
                v.push((format!("corpus-text{i}-arm{a}"), prefixed(a, s.as_bytes())));
            }
            for (arm, t) in TEXTS {
                if let Some(a) = arm_of(arm) {
                    v.push((format!("text-{}", arm.replace([':', '*', '+'], "_")), prefixed(a, t.as_bytes())));
                }
            }
            v
        }
        "layout" => {
            let mut v: Vec<Seed> = dumps.iter().map(|(g, b)| (format!("corpus-{g}"), b.clone())).collect();
            v.extend(covered_seeds(root));
            v
        }
        "plan_stick" => {
            let mut v: Vec<Seed> = corpus_plans(root).into_iter().map(|(g, b)| (format!("plan-{g}"), prefixed(0, b.lines_first()))).collect();
            v.extend(fixtures(root, "status-json").into_iter().map(|(n, b)| (n, prefixed(1, &b))));
            v.extend(fixtures(root, "stick-json").into_iter().map(|(n, b)| (n, prefixed(2, &b))));
            v
        }
        "repo_restore" => vec![
            ("config".into(), prefixed(0, b"{\"version\":2,\"id\":\"5f0c2a1e9d8b7c6a5f4e3d2c1b0a99887766554433221100ffeeddccbbaa9988\",\"chunker_polynomial\":\"3da3358b4dc173\"}")),
            ("snapshots".into(), prefixed(1, b"[{\"time\":\"2026-11-22T01:00:11.123456789+01:00\",\"tree\":\"ab\",\"paths\":[\"/\"],\"hostname\":\"h\",\"id\":\"0123456789abcdef\",\"short_id\":\"01234567\",\"tags\":[\"bko\"]}]")),
            ("lock".into(), prefixed(2, b"{\"pid\": 4242, \"start\": \"2026-12-08T10:00:00Z\"}\n")),
            ("events".into(), prefixed(3, b"\x00{\"event\":\"start\",\"pid\":77}\n{\"event\":\"stage\"}\n{\"event\":\"end\"}\n")),
            ("login".into(), prefixed(4, b"rest:https://m:p%40s%2Fs@nas.local:8000/r\nerror at rest:https://m:p%40s%2Fs@nas.local:8000/r: login p@s/s refused\n")),
        ],
        "time" => vec![
            ("rfc3339".into(), prefixed(0, b"2026-11-22T01:00:11.123456789+01:00\n2026-12-08T10:00:00Z\n")),
            ("rules".into(), prefixed(1, b"CET-1CEST,M3.5.0,M10.5.0/3\nEST5EDT,M3.2.0,M11.1.0\n<+0330>-3:30\nAEST-10AEDT,M10.1.0,M4.1.0/3\n")),
            ("tzif".into(), prefixed(2, b"TZif2\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\nCET-1CEST,M3.5.0,M10.5.0/3\n")),
        ],
        "keys_term" => {
            let mut v = vec![
                ("keys".to_string(), prefixed(0, b"\x1b[A\x1b[1;5C\x1bOP\x1b[3~\x7f\r\x03\x1b\x1b[200~x\x1b[201~\xc3\xa9")),
                ("lines".into(), prefixed(1, b"utf8\ndec\nascii\nauto\nalways\nnever\n")),
            ];
            for (g, b) in dumps.iter().take(30) {
                let Some(d) = parsed(b) else { continue };
                if let Some(k) = d.get("keyboard") {
                    v.push((format!("keyboard-{g}"), prefixed(2, k.compact().as_bytes())));
                }
            }
            v
        }
        "text_secrets" => vec![
            ("clean".into(), prefixed(0, b"\x20a\x1b[31mb\xc2\x9b1m\x07\x7f\nLodz \xc5\x81\xc3\xb3d\xc5\xba\r\n\xe2\x80\xae")),
            ("bip39".into(), prefixed(1, b"abandon aban act acti zoo zo")),
            ("secret".into(), prefixed(2, b"correct horse battery staple")),
            ("plain".into(), prefixed(3, b"\x001\n")),
            ("plain-input".into(), prefixed(3, b"\x02text\x1b[A\x7f\n")),
        ],
        // S2's properties: their generator's draws, seeded (an empty input is the plainest case).
        t if t.starts_with("prop_") => (0..8u64)
            .map(|i| (format!("gen{i}"), crate::prop::Gen::seeded(i, if i == 0 { 0 } else { 64 << i }).into_bytes()))
            .collect(),
        _ => Vec::new(),
    }
}

trait FirstLine {
    fn lines_first(&self) -> &[u8];
}

impl FirstLine for Vec<u8> {
    /// A plan.json's document (it is one line).
    fn lines_first(&self) -> &[u8] {
        self.split(|&b| b == b'\n').next().unwrap_or(self)
    }
}

/// The probe seeds that hit D9's KNOWN overflows (ext's and xfs's
/// `size_bytes`): ext4's and xfs's samples with their block counts at
/// the top (64-bit ext4).  The KNOWN-survival plant's job starts from
/// them (§10).
pub fn known_seeds(root: &Path) -> Vec<Seed> {
    let mut out = Vec::new();
    for (name, kind, path) in d9_samples(root) {
        if kind != "dev" {
            continue;
        }
        let Some(b) = read(&path) else { continue };
        let mut d = crate::device::Device::decode(&b);
        match name.as_str() {
            "ext4" => {
                // s_feature_incompat |= 64BIT; s_blocks_count_hi all ones.
                let mut sb = d.read(1024, 1024);
                if sb.len() < 1024 {
                    continue;
                }
                sb[96] |= 0x80;
                sb[336..340].copy_from_slice(&[0xff; 4]);
                d.write(1024, &sb);
            }
            "xfs" => {
                let mut sb = d.read(0, 512);
                if sb.len() < 512 {
                    continue;
                }
                sb[8..16].copy_from_slice(&[0xff; 8]);
                d.write(0, &sb);
            }
            _ => continue,
        }
        out.push((format!("known-{name}"), seed_input(0, &d.encode())));
    }
    out
}
