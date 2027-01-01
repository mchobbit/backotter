use super::*;
use crate::json::Obj;
use crate::load::layout::Layout;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::sysupdate::tests::{
    GN_A_HASH, GN_A_USR, GN_A_VER, GN_B_HASH, GN_B_USR, GN_B_VER, addon, gnome_uki, pe,
};
use crate::testutil::Tree;

const USR_TY: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
const VER_TY: &str = "77ff5f63-e7b6-4633-acf4-1565b864c0e6";
const ROOT_TY: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";
const ESP_TY: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const ESP_UUID: &str = "bac8f1cf-bf29-446a-a3bb-36f102bc2c5a";
const ROOT_UUID: &str = "6968bddf-9f64-4038-a67c-4f296395d7ad";

/// gnomeos51-tpm's table as dumped (GN4's re-dump, 2026-12-09): the ESP,
/// A (51.1) on vda2/vda3, B (51.1-66, booted) on vda4/vda5, the root.
/// (number, GPT name, type, PARTUUID, content)
const PARTS: [(u32, &str, &str, &str, &str); 6] = [
    (1, "esp", ESP_TY, ESP_UUID, "vfat"),
    (2, "gnomeos_usr_v_51.1", VER_TY, GN_A_VER, "DM_verity_hash"),
    (3, "gnomeos_usr_51.1", USR_TY, GN_A_USR, "erofs"),
    (
        4,
        "gnomeos_usr_v_51.1-66",
        VER_TY,
        GN_B_VER,
        "DM_verity_hash",
    ),
    (5, "gnomeos_usr_51.1-66", USR_TY, GN_B_USR, "erofs"),
    (6, "root", ROOT_TY, ROOT_UUID, "btrfs"),
];

const UKI_A: &str = "EFI/Linux/gnomeos_51.1.efi";
const UKI_B: &str = "EFI/Linux/gnomeos_51.1-66.efi";

/// Root hashes no slot has: two, as a UKI in the dump can have several
/// (`check_a_half_version`).
const STRAY_HASH: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
const OTHER_STRAY_HASH: &str = "abababababababababababababababababababababababababababababababab";

fn slot(version: &str, usr: (&str, &str), verity: (&str, &str), hash: &str) -> Value {
    // autorewritten
    let part = |(dev, uuid): (&str, &str)| Obj::new().set("device", dev).set("partuuid", uuid);
    Obj::new()
        .set("version", version)
        .set("empty", false)
        .set("usr", part(usr))
        .set("verity", part(verity))
        .set("roothash", hash)
        .set("booted", version == "51.1-66")
        .build()
}

fn uki(path: &str, version: &str, hash: &str, slot: Option<&str>) -> Value {
    Obj::new()
        .set("path", path)
        .set("version", version)
        .set("usrhashes", vec![hash])
        .set("slots", vec![slot])
        .set("blessed", true)
        .build()
}

fn listed(path: &str, size: u64) -> Value {
    Obj::new().set("path", path).set("size", size).build()
}

/// The dump of gnomeos51-tpm as far as the check reads it: its disks, of
/// SECTOR bytes a sector, `boot.sysupdate.gnomeos` and the ESP's file list
/// (sizes as `Restored::new`'s files have them).
fn dump(sector: u64) -> Value {
    // autorewritten
    let parts = PARTS.map(|(n, label, ty, uuid, content)| {
        Obj::new()
            .set("name", format!("vda{n}"))
            .set("number", u64::from(n))
            .set("partlabel", label)
            .set("type", ty)
            .set("uuid", uuid)
            .set("start_lba", u64::from(n) * 2048)
            .set("sectors", 2048u64)
            .set("content", Obj::new().set("type", content))
            .build()
    });
    let disk = Obj::new()
        .set("name", "vda")
        .set("size_bytes", 53_687_091_200u64)
        .set("logical_sector_size", sector)
        .set("partition_table", Obj::new().set("type", "gpt"))
        .set("partitions", parts.to_vec())
        .build();
    let slots = vec![
        slot("51.1", ("vda3", GN_A_USR), ("vda2", GN_A_VER), GN_A_HASH),
        slot("51.1-66", ("vda5", GN_B_USR), ("vda4", GN_B_VER), GN_B_HASH),
    ];
    let ukis = vec![
        uki(UKI_B, "51.1-66", GN_B_HASH, Some("51.1-66")),
        uki(UKI_A, "51.1", GN_A_HASH, Some("51.1")),
    ];
    let gnomeos = Obj::new()
        .set("layout", LAYOUT_V1)
        .set("booted_version", "51.1-66")
        .set("slots", slots)
        .set("ukis", ukis)
        .set(
            "esp",
            Obj::new()
                .set("device", "vda1")
                .set("mounted_at", "/boot")
                .set("shim", SHIM)
                .set("systemd_boot", true),
        );
    let files = vec![
        listed("EFI/BOOT/BOOTX64.EFI", 64),
        listed(SHIM, 64),
        listed(SYSTEMD_BOOT, 32),
        // Not its size: the check reads what a UKI boots, not its length.
        listed(UKI_B, 1),
        listed("loader/random-seed", 32),
    ];
    let esp = Obj::new()
        .set("device", "vda1")
        .set("mounted_at", "/boot")
        .set("contents", Obj::new().set("files", files))
        .build();
    Obj::new()
        .set("format", crate::report::FORMAT)
        .set("schema", 1u64)
        .set("privileged", true)
        .set(
            "os",
            Obj::new()
                .set("id", "org.gnome.os")
                .set("version_id", "51")
                .set("machine", "x86_64"),
        )
        .set("storage", Obj::new().set("disks", vec![disk]))
        .set(
            "boot",
            Obj::new()
                .set("esps", vec![esp])
                .set("sysupdate", Obj::new().set("gnomeos", gnomeos)),
        )
        .build()
}

/// gnomeos51-tpm restored as it should be; each test spoils its own.
struct Restored {
    t: Tree,
    layout: Layout,
    /// .0 is the number, .1 the PARTUUID, .2 the GPT name, .3 the type GUID.
    entries: Entries,
}

impl Restored {
    /// The ESP at /esp: shim, systemd-boot, the two UKIs (each with its
    /// "Safe mode" profile), the random seed.  The table is the dump's.
    fn new() -> Self {
        // autorewritten
        let r = Self {
            t: Tree::new("gnomeos-check"),
            layout: Layout::from_json(dump(512)).unwrap(),
            entries: PARTS
                .iter()
                .map(|(n, label, ty, uuid, _)| {
                    let [uuid, label, ty] = [uuid, label, ty].map(ToString::to_string);
                    (*n, uuid, label, ty)
                })
                .collect(),
        };
        r.file(UKI_B, gnome_uki("51.1-66", GN_B_HASH));
        r.file(UKI_A, gnome_uki("51.1", GN_A_HASH));
        r.file(SHIM, [1; 64]);
        r.file("EFI/BOOT/BOOTX64.EFI", [1; 64]);
        r.file(SYSTEMD_BOOT, [2; 32]);
        r.file("loader/random-seed", [3; 32]);
        r
    }

    /// Writes a file of the ESP.
    fn file(&self, path: &str, content: impl AsRef<[u8]>) {
        self.t.file(&format!("/esp/{path}"), content);
    }

    /// Writes an addon that sets `usrhash=HASH`.
    fn addon(&self, path: &str, hash: &str) {
        self.file(path, addon(&format!("usrhash={hash}")));
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.t.p(&format!("/esp/{path}"))).unwrap();
    }

    fn rename(&self, from: &str, to: &str) {
        let p = |path: &str| self.t.p(&format!("/esp/{path}"));
        std::fs::rename(p(from), p(to)).unwrap();
    }

    /// Sets the dump's value at PATH, below `boot.sysupdate.gnomeos`.
    fn dumped(&mut self, path: &[&str], v: impl Into<Value>) {
        let path = [&["boot", "sysupdate", "gnomeos"], path].concat();
        *self.layout.v.at_mut(&path).unwrap() = v.into();
    }

    fn check_at(&self, esp: &str) -> Checked {
        let runner = Box::new(crate::sys::FakeRunner::default());
        let sys = Sys::new(self.t.root(), runner, true);
        check(&sys, &self.layout, esp, &self.entries)
    }

    /// The check finds these errors and warnings, in this order, no others.
    #[track_caller]
    fn finds(&self, errors: &[&str], warnings: &[&str]) -> Checked {
        let c = self.check_at("/esp");
        assert_eq!(c.errors, errors, "errors");
        assert_eq!(c.warnings, warnings, "warnings");
        c
    }
}

#[test]
fn only_an_object_is_gnome_os() {
    let mut v = dump(512);
    assert!(of(&v).is_some());
    for other in [Value::Null, Value::from(true), Value::from("gnomeos")] {
        *v.at_mut(&["boot", "sysupdate", "gnomeos"]).unwrap() = other;
        assert_eq!(of(&v), None);
        assert_eq!(esp_at(&v), None);
    }
}

#[test]
fn uki_versions() {
    // autorewritten
    for (name, version) in [
        ("gnomeos_51.1-66.efi", Some("51.1-66")),
        ("EFI/Linux/gnomeos_51.1+3-0.efi", Some("51.1")),
        ("gnomeos_51.1-70+2.efi", Some("51.1-70")),
        // Not a boot counter.
        ("gnomeos_a+x.efi", Some("a+x")),
        ("kde-linux_1.efi", None),
        ("gnomeos_.efi", None),
        ("gnomeos_+3.efi", None),
        ("gnomeos_51.1.conf", None),
        ("gnomeos_51.1.EFI", None),
        ("gnomeos_51.1.efi/x", None),
    ] {
        assert_eq!(uki_version(name).as_deref(), version, "{name}");
    }
}

/// The ESP's backup source says where it is; `mounted_at` only without one,
/// or when it has no path.
#[test]
fn where_the_esp_is() {
    // autorewritten
    let source = |dev: &str, fstype: &str, path: &str| {
        Obj::new()
            .set("device", dev)
            .set("fstype", fstype)
            .set("path", path)
            .build()
    };
    let at = |sources: Vec<Value>| {
        let mut v = dump(512);
        v.at_mut(&["storage"])
            .unwrap()
            .put("backup_sources", sources);
        esp_at(&v)
    };
    let root = source("vda6", "btrfs", "/");
    let raw = source("vda1", "raw", "/raw.img");
    assert_eq!(at(vec![]).as_deref(), Some("/boot"));
    assert_eq!(
        at(vec![root.clone(), raw.clone()]).as_deref(),
        Some("/boot")
    );
    let efi = source("vda1", "vfat", "/efi");
    let later = source("vda1", "vfat", "/later");
    assert_eq!(at(vec![root, raw, efi, later]).as_deref(), Some("/efi"));
    let no_path = Obj::new().set("device", "vda1").set("fstype", "vfat");
    assert_eq!(at(vec![no_path.build()]).as_deref(), Some("/boot"));
    // No place to mount it at: `mounted_at` doesn't step in.
    for path in ["/", "", "efi"] {
        assert_eq!(at(vec![source("vda1", "vfat", path)]), None, "{path:?}");
    }
    let mut v = dump(512);
    *v.at_mut(&["boot", "sysupdate", "gnomeos", "esp", "device"])
        .unwrap() = Value::Null;
    assert_eq!(esp_at(&v), None);
}

#[test]
fn verity_devices_and_their_slaves() {
    // autorewritten
    let dm = |name: Option<&str>, target: &str, slaves: Vec<&str>| {
        Obj::new()
            .set("name", name)
            .set("dm", Obj::new().set("target", target))
            .set("slaves", slaves)
            .build()
    };
    let mut l = Layout::from_json(dump(512)).unwrap();
    assert_eq!(verity_devices(&l), []);
    let devices = vec![
        dm(Some("dm-0"), "verity", vec!["vda4", "vda5"]),
        dm(Some("dm-1"), "crypt", vec!["vda6"]),
        dm(None, "verity", vec!["vda2"]),
        dm(Some("dm-2"), "verity", vec![]),
    ];
    l.v.at_mut(&["storage"]).unwrap().put("dm_devices", devices);
    assert_eq!(
        verity_devices(&l),
        [
            ("dm-0".to_string(), vec!["vda4".into(), "vda5".into()]),
            ("dm-2".to_string(), vec![]),
        ]
    );
}

/// The restored gnomeos51-tpm as it should be: each UKI and its Safe mode
/// profile on its own slot, read off the restored table's PARTUUIDs.
#[test]
fn check_passes() {
    // autorewritten
    let r = Restored::new();
    let c = r.finds(&[], &[]);
    assert_eq!(
        c.summary,
        "2 UKIs, each usrhash= a restored slot's root hash (slots 51.1, 51.1-66); the booted version 51.1-66's UKI is there"
    );
    assert_eq!(r.check_at("/esp//"), c);
    // The boot counter in a name: the same version.
    r.rename(UKI_A, "EFI/Linux/gnomeos_51.1+2-1.efi");
    r.rename(UKI_B, "EFI/Linux/gnomeos_51.1-66+3.efi");
    assert_eq!(r.check_at("/esp"), c);
}

#[test]
fn check_wants_gnome_os() {
    let mut r = Restored::new();
    r.dumped(&[], Value::Null);
    let c = r.finds(
        &["the layout isn't GNOME OS's (no boot.sysupdate.gnomeos)"],
        &[],
    );
    assert_eq!(c.summary, "");
}

/// A PARTUUID, GPT name or type that isn't the dump's (a table made another
/// way).  With the PARTUUID the slot's root hash moves, and the UKIs booting
/// it boot nothing.
#[test]
fn check_reads_the_restored_table() {
    // autorewritten
    let mut r = Restored::new();
    let moved = "86464952-06f3-fb47-0a57-84bcb1447aee";
    r.entries[4].1 = moved.into();
    r.entries[4].3 = ROOT_TY.into();
    r.entries[1].2 = "gnomeos_usr_v_51.2".into();
    let made = format!("{}{}", moved.replace('-', ""), GN_B_VER.replace('-', ""));
    let c = r.finds(
        &[
            "partition 2 (51.1's verity) is named \"gnomeos_usr_v_51.2\", the dump's was \"gnomeos_usr_v_51.1\": sysupdate finds a version by its GPT name",
            &format!("partition 5 (51.1-66's usr) has PARTUUID {moved}, the dump's was {GN_B_USR}"),
            &format!("partition 5 (51.1-66's usr) has type {ROOT_TY}, the dump's was {USR_TY}"),
            &format!("the 51.1-66 slot's restored PARTUUIDs make root hash {made}, the dump's was {GN_B_HASH}"),
            &format!("{UKI_B}: profile 0 (main)'s usrhash={GN_B_HASH} is no restored slot's root hash: it would boot no /usr"),
            &format!("{UKI_B}: profile 1 (Safe mode)'s usrhash={GN_B_HASH} is no restored slot's root hash: it would boot no /usr"),
            &format!("{UKI_B}, the booted version's UKI, doesn't boot the booted version's slot"),
        ],
        &[],
    );
    assert!(c.summary.contains("(slots 51.1, 51.1-66)"), "{}", c.summary);
}

/// A slot with a partition that can't be found is no slot, whatever its
/// other one is; the other one is checked all the same.
#[test]
fn check_wants_both_partitions() {
    // autorewritten
    let boots_nothing = |uki: &str, hash: &str| {
        ["0 (main)", "1 (Safe mode)"].map(|profile| format!("{uki}: profile {profile}'s usrhash={hash} is no restored slot's root hash: it would boot no /usr"))
    };
    let mut r = Restored::new();
    r.entries[3].2 = "x".into();
    r.entries.remove(4);
    r.dumped(&["slots", "0", "usr"], Value::Null);
    r.dumped(&["slots", "0", "verity", "device"], "sda2");
    let [b0, b1] = boots_nothing(UKI_B, GN_B_HASH);
    let [a0, a1] = boots_nothing(UKI_A, GN_A_HASH);
    let c = r.finds(
        &[
            "the dump's 51.1 slot has no usr partition",
            "sda2 (51.1's verity) isn't on the dump's disks",
            "the restored table has no partition 5 (vda5, 51.1-66's usr)",
            "partition 4 (51.1-66's verity) is named \"x\", the dump's was \"gnomeos_usr_v_51.1-66\": sysupdate finds a version by its GPT name",
            &b0,
            &b1,
            &format!("{UKI_B}, the booted version's UKI, doesn't boot the booted version's slot"),
            &a0,
            &a1,
        ],
        &[],
    );
    assert!(c.summary.contains("(slots );"), "{}", c.summary);
}

/// The dump's PARTUUIDs, types and root hashes count without case, as does a
/// UKI's usrhash=; a GPT name the dump doesn't have isn't compared.
#[test]
fn check_ignores_case() {
    // autorewritten
    let mut r = Restored::new();
    for p in &mut r.layout.disks[0].parts {
        p.uuid = p.uuid.as_ref().map(|u| u.to_uppercase());
        p.ptype = p.ptype.to_uppercase();
    }
    r.layout.disks[0].parts[2].label = None;
    r.entries[2].2 = "any".into();
    r.dumped(&["slots", "0", "roothash"], GN_A_HASH.to_uppercase());
    r.file(UKI_A, gnome_uki("51.1", &GN_A_HASH.to_uppercase()));
    r.finds(&[], &[]);
    // The type is told as the dump has it.
    r.entries[2].3 = VER_TY.into();
    let want = USR_TY.to_uppercase();
    r.finds(
        &[&format!(
            "partition 3 (51.1's usr) has type {VER_TY}, the dump's was {want}"
        )],
        &[],
    );
}

/// Each command line is told by the profile it belongs to; the last
/// usrhash= of one counts.
#[test]
fn check_reads_profiles() {
    // autorewritten
    let r = Restored::new();
    let cmdline = |hash: &str| (".cmdline", format!("rw usrhash={hash}").into_bytes());
    let profile = |text: &str| (".profile", text.as_bytes().to_vec());
    r.file(
        UKI_A,
        pe(&[
            (
                ".cmdline",
                format!("usrhash={STRAY_HASH} usrhash={GN_B_HASH}").into_bytes(),
            ),
            profile("ID=main\nTITLE=Later"),
            cmdline(GN_B_HASH),
            profile("X=1\nTITLE=\"Quoted\"\nID=q"),
            cmdline(GN_B_HASH),
            profile("X=1"),
            (".cmdline", b"quiet".to_vec()),
            cmdline(""),
            profile("ID=other"),
            cmdline(STRAY_HASH),
        ]),
    );
    r.finds(
        &[
            &format!("{UKI_A}: profile 2 ()'s usrhash= is no restored slot's root hash: it would boot no /usr"),
            &format!("{UKI_A}: profile 3 (other)'s usrhash={STRAY_HASH} is no restored slot's root hash: it would boot no /usr"),
        ],
        &[
            &format!("{UKI_A} (version 51.1): its command line boots the slot of version 51.1-66"),
            &format!("{UKI_A} (version 51.1): profile 0 (main) boots the slot of version 51.1-66"),
            &format!("{UKI_A} (version 51.1): profile 1 (Quoted) boots the slot of version 51.1-66"),
        ],
    );
}

/// Every addon counts: one of a UKI's own that leads nowhere fails, and one
/// in loader/addons is every UKI's.
#[test]
fn check_reads_addons() {
    // autorewritten
    let r = Restored::new();
    let own = format!("{UKI_B}.extra.d/debug.addon.efi");
    r.addon(&own, STRAY_HASH);
    r.file(&format!("{UKI_B}.extra.d/no-addon.efi"), addon("usrhash=1"));
    // The directory's name has no boot counter.
    r.rename(UKI_B, "EFI/Linux/gnomeos_51.1-66+3-0.efi");
    r.finds(
        &[&format!("EFI/Linux/gnomeos_51.1-66+3-0.efi: addon {own}'s usrhash={STRAY_HASH} is no restored slot's root hash: it would boot no /usr")],
        &[],
    );
    r.rename("EFI/Linux/gnomeos_51.1-66+3-0.efi", UKI_B);
    r.remove(&own);

    // One that boots a slot is right for that slot's UKI only.
    r.addon("loader/addons/x.ADDON.EFI", GN_A_HASH);
    r.finds(
        &[],
        &[&format!("{UKI_B} (version 51.1-66): addon loader/addons/x.ADDON.EFI boots the slot of version 51.1")],
    );
    r.remove("loader/addons/x.ADDON.EFI");

    // Leading nowhere: as the source had it (the dump doesn't list them), a
    // warning, in the order of their names and after the UKI's own addons.
    let own = format!("{UKI_A}.extra.d/z.addon.efi");
    r.addon(&own, GN_B_HASH);
    r.addon("loader/addons/x10.addon.efi", STRAY_HASH);
    r.addon("loader/addons/x9.addon.efi", STRAY_HASH);
    let nowhere = |uki: &str, x: &str| {
        format!(
            "{uki}: addon loader/addons/{x}.addon.efi's usrhash={STRAY_HASH} is no slot's (an addon for every UKI, restored as the source had it): it boots nothing"
        )
    };
    r.finds(
        &[],
        &[
            &nowhere(UKI_B, "x9"),
            &nowhere(UKI_B, "x10"),
            &format!("{UKI_A} (version 51.1): addon {own} boots the slot of version 51.1-66"),
            &nowhere(UKI_A, "x9"),
            &nowhere(UKI_A, "x10"),
        ],
    );
}

/// A UKI with no usrhash= anywhere, or that is no PE at all; an addon's is
/// enough.
#[test]
fn check_wants_a_usrhash() {
    // autorewritten
    let r = Restored::new();
    r.file(
        "EFI/Linux/gnomeos_51.0.efi",
        pe(&[(".linux", vec![0; 0x400]), (".cmdline", b"quiet".to_vec())]),
    );
    r.file(UKI_B, "no PE");
    let c = r.finds(
        &[
            "EFI/Linux/gnomeos_51.0.efi has no usrhash=: the /usr it boots can't be told",
            &format!("{UKI_B} has no usrhash=: the /usr it boots can't be told"),
            "the booted version 51.1-66 has no UKI on the restored ESP",
        ],
        &[],
    );
    assert!(c.summary.starts_with("3 UKIs, "), "{}", c.summary);
    r.remove("EFI/Linux/gnomeos_51.0.efi");
    let own = format!("{UKI_B}.extra.d/hash.addon.efi");
    r.addon(&own, GN_B_HASH);
    r.finds(&[], &[]);
    r.remove(&own);
    r.addon("loader/addons/hash.addon.efi", GN_B_HASH);
    r.finds(
        &[],
        &[&format!("{UKI_A} (version 51.1): addon loader/addons/hash.addon.efi boots the slot of version 51.1-66")],
    );
}

/// Which files are UKIs, and in what order: by name, byte by byte.
#[test]
fn check_finds_the_ukis() {
    // autorewritten
    let r = Restored::new();
    for name in ["gnomeos_9.efi", "gnomeos_10.efi", "gnomeos_51.1.EFI"] {
        r.file(
            &format!("EFI/Linux/{name}"),
            pe(&[(".cmdline", format!("usrhash={GN_A_HASH}").into())]),
        );
    }
    // No UKIs of GNOME OS, by the prefix, the ending, and as a directory.
    let boots_a = gnome_uki("x", GN_A_HASH);
    r.file("EFI/Linux/gnome_1.efi", &boots_a);
    r.file("EFI/Linux/gnomeos_1.efi.old", &boots_a);
    r.file("EFI/Linux/gnomeos_1.efi/x", &boots_a);
    let c = r.finds(
        &[],
        &[
            "EFI/Linux/gnomeos_10.efi (version 10): its command line boots the slot of version 51.1",
            "EFI/Linux/gnomeos_51.1.EFI (version ): its command line boots the slot of version 51.1",
            "EFI/Linux/gnomeos_9.efi (version 9): its command line boots the slot of version 51.1",
        ],
    );
    assert!(c.summary.starts_with("5 UKIs, "), "{}", c.summary);
}

/// A half version the dump warned about stays a warning, for the UKI and
/// the hash it warned of.
#[test]
fn check_a_half_version() {
    // autorewritten
    let mut r = Restored::new();
    r.dumped(&["ukis", "1"], uki(UKI_A, "51.1", STRAY_HASH, None));
    let hash = STRAY_HASH.to_uppercase();
    r.file(UKI_A, gnome_uki("51.1", &hash));
    let half = |profile: &str| {
        format!(
            "{UKI_A}: profile {profile}'s usrhash={hash} is no slot's, as on the source (a half version, kept as is): it boots nothing"
        )
    };
    r.finds(&[], &[&half("0 (main)"), &half("1 (Safe mode)")]);

    // Each hash has its own slot; what isn't text is no hash, and no slot.
    let two = Obj::new()
        .set("path", UKI_A)
        .set(
            "usrhashes",
            vec![Value::Null, OTHER_STRAY_HASH.into(), STRAY_HASH.into()],
        )
        .set("slots", vec!["51.1".into(), Value::from(7u64)])
        .build();
    r.dumped(&["ukis", "1"], two);
    r.finds(&[], &[&half("0 (main)"), &half("1 (Safe mode)")]);

    // On the source the hash led to a slot, or another UKI had it.
    let [main, safe_mode] = ["0 (main)", "1 (Safe mode)"].map(|profile| {
        format!("{UKI_A}: profile {profile}'s usrhash={hash} is no restored slot's root hash: it would boot no /usr")
    });
    r.dumped(&["ukis", "1"], uki(UKI_A, "51.1", STRAY_HASH, Some("51.1")));
    r.finds(&[&main, &safe_mode], &[]);
    r.dumped(&["ukis", "1"], uki(UKI_B, "51.1", STRAY_HASH, None));
    r.finds(&[&main, &safe_mode], &[]);
}

/// The booted version's UKI must be there and boot its slot, by one of its
/// command lines at least.
#[test]
fn check_the_booted_version() {
    // autorewritten
    let mut r = Restored::new();
    r.file(UKI_B, gnome_uki("51.1-66", GN_A_HASH));
    let [main, safe_mode] = ["0 (main)", "1 (Safe mode)"].map(|profile| {
        format!("{UKI_B} (version 51.1-66): profile {profile} boots the slot of version 51.1")
    });
    r.finds(
        &[&format!(
            "{UKI_B}, the booted version's UKI, doesn't boot the booted version's slot"
        )],
        &[&main, &safe_mode],
    );
    r.addon(&format!("{UKI_B}.extra.d/hash.addon.efi"), GN_B_HASH);
    r.finds(&[], &[&main, &safe_mode]);
    r.remove(UKI_B);
    r.finds(
        &["the booted version 51.1-66 has no UKI on the restored ESP"],
        &[],
    );
    // A dump that doesn't say what was booted.
    r.dumped(&["booted_version"], Value::Null);
    r.finds(&[], &[]);
    r.remove(UKI_A);
    let no_uki = "the restored ESP has no EFI/Linux/gnomeos_*.efi";
    r.finds(&[no_uki], &[]);
    // Told instead of the booted version's UKI missing.
    r.dumped(&["booted_version"], "51.1-66");
    r.finds(&[no_uki], &[]);
}

/// A UKI booting the empty slot fails (sysupdate may overwrite it).
#[test]
fn check_an_empty_slot() {
    // autorewritten
    let mut r = Restored::new();
    r.dumped(&["slots", "0", "version"], Value::Null);
    r.dumped(&["slots", "0", "empty"], true);
    let empty = |profile: &str| {
        format!(
            "{UKI_A}: profile {profile}'s usrhash={GN_A_HASH} is the empty slot, which is empty"
        )
    };
    let c = r.finds(&[&empty("0 (main)"), &empty("1 (Safe mode)")], &[]);
    assert!(
        c.summary.contains("(slots 51.1-66; one empty)"),
        "{}",
        c.summary
    );
    // The booted slot empty: its UKI doesn't boot it either.
    r.dumped(&["slots", "0", "empty"], false);
    r.dumped(&["slots", "1", "empty"], true);
    let errors = r.check_at("/esp").errors;
    let last = format!("{UKI_B}, the booted version's UKI, doesn't boot the booted version's slot");
    assert_eq!(errors.last(), Some(&last), "{errors:?}");
}

/// shim gone, systemd-boot replaced (`bootctl install`) fail; a loader/ file
/// gone or of another size is a warning.  The UKIs' errors come first.
#[test]
fn check_the_esps_files() {
    // autorewritten
    let r = Restored::new();
    r.remove(UKI_B);
    let no_booted_uki = "the booted version 51.1-66 has no UKI on the restored ESP";
    r.remove(SHIM);
    r.file(SYSTEMD_BOOT, [2; 40]);
    r.file("loader/random-seed", [3; 16]);
    r.finds(
        &[
            no_booted_uki,
            // Once, though it is a listed file too.
            &format!("{SHIM} isn't on the restored ESP"),
            &format!("{SYSTEMD_BOOT} is 40 bytes, the dump's 32"),
        ],
        &["loader/random-seed is 16 bytes, the dump's 32"],
    );
    r.remove(SYSTEMD_BOOT);
    r.remove("loader/random-seed");
    r.remove("EFI/BOOT/BOOTX64.EFI");
    r.finds(
        &[
            no_booted_uki,
            &format!("{SHIM} isn't on the restored ESP"),
            &format!("{SYSTEMD_BOOT} isn't on the restored ESP"),
            "EFI/BOOT/BOOTX64.EFI isn't on the restored ESP",
        ],
        &["loader/random-seed isn't on the restored ESP"],
    );
}

/// A loader the source hadn't isn't missed, nor a file of another ESP or
/// one listed without its size; UKIs aren't compared by their files.
#[test]
fn check_only_what_the_dump_listed() {
    // autorewritten
    let mut r = Restored::new();
    r.remove(SHIM);
    r.remove(SYSTEMD_BOOT);
    let files = vec![
        Obj::new().set("path", "EFI/no-size").build(),
        listed("EFI/Linux/gnomeos_50.efi", 1),
        listed("EFI/Linux/other.efi", 1),
        listed("EFI.old/gnomeos_50.efi", 1),
    ];
    let other_esps = vec![listed("EFI/on-vdb1", 1)];
    let esps = [("vda1", files), ("vdb1", other_esps)].map(|(dev, files)| {
        Obj::new()
            .set("device", dev)
            .set("contents", Obj::new().set("files", files))
            .build()
    });
    r.layout
        .v
        .at_mut(&["boot"])
        .unwrap()
        .put("esps", esps.to_vec());
    let error = "EFI/Linux/other.efi isn't on the restored ESP";
    let warning = "EFI.old/gnomeos_50.efi isn't on the restored ESP";
    r.finds(
        &[
            &format!("{SHIM} isn't on the restored ESP"),
            &format!("{SYSTEMD_BOOT} isn't on the restored ESP"),
            error,
        ],
        &[warning],
    );
    r.dumped(&["esp", "shim"], Value::Null);
    r.dumped(&["esp", "systemd_boot"], "true");
    r.finds(&[error], &[warning]);
}

/// A disk of 16 MiB with `PARTS`' table, in sectors of SS bytes.  With 4096
/// most partitions lie beyond its end; only the table is read.
fn disk(ss: usize) -> Vec<u8> {
    // autorewritten
    let mut img = vec![0; 16 << 20];
    let parts = PARTS.map(|(n, label, ty, uuid, _)| {
        let start = u64::from(n) * 2048;
        (ty, uuid, start, start + 2047, 0, label)
    });
    let spec = GptSpec {
        disk_guid: "11111111-2222-4333-8444-555555555555",
        parts: parts.to_vec(),
    };
    write_gpt(&mut img, ss, &spec);
    img
}

/// The subcommand's exit codes: a table on a file standing in for the
/// target disk.
#[test]
fn main_reads_the_device() {
    // autorewritten
    let r = Restored::new();
    r.t.file("/disk", disk(512))
        .file("/l.json", dump(512).compact())
        .file("/disk4k", disk(4096))
        .file("/l4k.json", dump(4096).compact())
        .file("/not.json", "{")
        .file("/not-a-dump.json", "{}");
    // The ESP path is a host path: the test's tree is under its root.
    let run = |args: &[&str]| {
        let args: Vec<String> = args
            .iter()
            .map(|a| r.t.p(a).to_string_lossy().into_owned())
            .collect();
        main(&args)
    };
    assert_eq!(run(&["/l.json", "/esp", "/disk"]), 0);
    // The table is read in the source disk's sectors.
    assert_eq!(run(&["/l4k.json", "/esp", "/disk4k"]), 0);
    assert_eq!(run(&["/l.json", "/esp", "/disk4k"]), 3);
    // An ESP that isn't there is a mismatch.
    assert_eq!(run(&["/l.json", "/none", "/disk"]), 1);
    assert_eq!(run(&["/l.json", "/esp"]), 2);
    assert_eq!(run(&["/l.json", "/esp", "/disk", "/disk"]), 2);
    assert_eq!(run(&["/l.json", "/esp", "/nope"]), 3);
    assert_eq!(run(&["/l.json", "/esp", "/l.json"]), 3);
    for layout in ["/nope", "/not.json", "/not-a-dump.json"] {
        assert_eq!(run(&[layout, "/esp", "/disk"]), 3, "{layout}");
    }
    // Warnings alone are no mismatch.
    r.remove("loader/random-seed");
    assert_eq!(run(&["/l.json", "/esp", "/disk"]), 0);
}

/// The check compares PARTUUIDs and types in lower case, names as they are.
#[test]
fn entries_in_lower_case() {
    // autorewritten
    let src = crate::bytes::MemSource(disk(512));
    let mut gpt = crate::parttable::read_gpt(&src, 512).unwrap();
    assert_eq!(entries_of(&gpt), Restored::new().entries);
    let p = &mut gpt.parts[5];
    p.uuid = ROOT_UUID.to_uppercase();
    p.type_guid = ROOT_TY.to_uppercase();
    p.name = "Root".into();
    let root = (6, ROOT_UUID.into(), "Root".into(), ROOT_TY.into());
    assert_eq!(entries_of(&gpt)[5], root);
}

#[test]
fn reseal_is_51s() {
    assert!(RESEAL.iter().all(|c| !c.contains("policyref")));
    assert!(RESEAL[1].contains("--location=770 --pcr=0+1+2+3+4+5+7+11+14+15"));
}

/// Only --no-nvram leaves the UEFI entry out, and the notes say so:
/// --removable alone changes no step.
#[test]
fn the_nvram_notes_say_what_boot_does() {
    use crate::load::{Parsed, Stage, commands, parse_args, target::Mapping};
    let dump = include_str!("../../../tests/corpus/gnomeos51/src.json");
    let layout = Layout::from_json(crate::json::parse(dump).unwrap()).unwrap();
    // The boot stage's commands, and the notes that name either option.
    let plan = |args: &[&str]| {
        let args = [&["l.json", "--target", "/mnt/t"], args].concat();
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let Ok(Parsed::Run(opts)) = parse_args(&args) else {
            panic!("{args:?}");
        };
        let mapping = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        let b = commands::build(&layout, &opts, &mapping);
        let steps: Vec<Vec<String>> = b
            .stage(Stage::Boot)
            .iter()
            .map(|c| c.argv.clone())
            .collect();
        let named = |n: &String| n.contains("--no-nvram") || n.contains("--removable");
        let notes: Vec<String> = b.notes.iter().filter(|n| named(n)).cloned().collect();
        (steps, notes)
    };
    let makes_entry = |steps: &[Vec<String>]| {
        let create = |c: &Vec<String>| c[0] == "efibootmgr" && c.iter().any(|a| a == "--create");
        steps.iter().filter(|c| !c.is_empty()).any(create)
    };
    let no_entry = "GNOME OS: with --no-nvram no UEFI entry is made";
    let no_change = "GNOME OS: --removable changes nothing";

    let (usual, notes) = plan(&[]);
    assert!(makes_entry(&usual), "{usual:#?}");
    assert_eq!(notes, [""; 0]);

    let (steps, notes) = plan(&["--removable"]);
    assert_eq!(steps, usual);
    assert_eq!(notes.len(), 1, "{notes:#?}");
    assert!(notes[0].starts_with(no_change), "{notes:#?}");

    let (without, notes) = plan(&["--no-nvram"]);
    assert!(!makes_entry(&without), "{without:#?}");
    assert_eq!(notes.len(), 1, "{notes:#?}");
    assert!(notes[0].starts_with(no_entry), "{notes:#?}");

    let (steps, notes) = plan(&["--no-nvram", "--removable"]);
    assert_eq!(steps, without);
    assert_eq!(notes.len(), 2, "{notes:#?}");
    assert!(notes[0].starts_with(no_entry) && notes[1].starts_with(no_change));
}
