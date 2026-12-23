use super::*;
use crate::json::Obj;
use crate::sysupdate::tests::{
    GN_A_HASH, GN_A_USR, GN_A_VER, GN_B_HASH, GN_B_USR, GN_B_VER, addon, gnome_uki,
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
fn parts() -> Vec<(u32, &'static str, &'static str, &'static str, &'static str)> {
    vec![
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
    ]
}

/// The restored table's entries: the dump's.
fn entries() -> Entries {
    parts()
        .into_iter()
        .map(|(n, l, t, u, _)| (n, u.to_string(), l.to_string(), t.to_string()))
        .collect()
}

fn slot(v: &str, usr: &str, ver: &str, hash: &str, booted: bool) -> Value {
    let p = |d: &str, u: &str| Obj::new().set("device", d).set("partuuid", u).build();
    Obj::new()
        .set("version", v)
        .set("empty", false)
        .set(
            "usr",
            p(usr, if usr == "vda3" { GN_A_USR } else { GN_B_USR }),
        )
        .set(
            "verity",
            p(ver, if ver == "vda2" { GN_A_VER } else { GN_B_VER }),
        )
        .set("roothash", hash)
        .set("booted", booted)
        .build()
}

fn uki(path: &str, v: &str, hash: &str, slot: Option<&str>) -> Value {
    Obj::new()
        .set("path", path)
        .set("version", v)
        .set("usrhashes", vec![hash])
        .set("slots", vec![slot])
        .set("blessed", true)
        .build()
}

/// The dump of gnomeos51-tpm as far as the check reads it: its disks,
/// `boot.sysupdate.gnomeos` and the ESP's file list (sizes as the restored
/// files below have them).
fn layout() -> crate::load::layout::Layout {
    let ps: Vec<Value> = parts()
        .into_iter()
        .map(|(n, l, t, u, c)| {
            Obj::new()
                .set("name", format!("vda{n}"))
                .set("number", u64::from(n))
                .set("partlabel", l)
                .set("type", t)
                .set("uuid", u)
                .set("start_lba", u64::from(n) * 2048)
                .set("sectors", 2048u64)
                .set("content", Obj::new().set("type", c).build())
                .build()
        })
        .collect();
    let disk = Obj::new()
        .set("name", "vda")
        .set("size_bytes", 53_687_091_200u64)
        .set("logical_sector_size", 512u64)
        .set("partition_table", Obj::new().set("type", "gpt").build())
        .set("partitions", ps)
        .build();
    let g = Obj::new()
        .set("layout", LAYOUT_V1)
        .set("booted_version", "51.1-66")
        .set(
            "slots",
            vec![
                slot("51.1", "vda3", "vda2", GN_A_HASH, false),
                slot("51.1-66", "vda5", "vda4", GN_B_HASH, true),
            ],
        )
        .set(
            "ukis",
            vec![
                uki(
                    "EFI/Linux/gnomeos_51.1-66.efi",
                    "51.1-66",
                    GN_B_HASH,
                    Some("51.1-66"),
                ),
                uki(
                    "EFI/Linux/gnomeos_51.1.efi",
                    "51.1",
                    GN_A_HASH,
                    Some("51.1"),
                ),
            ],
        )
        .set(
            "esp",
            Obj::new()
                .set("device", "vda1")
                .set("mounted_at", "/boot")
                .set("shim", SHIM)
                .set("systemd_boot", true),
        )
        .build();
    let file = |p: &str, n: u64| Obj::new().set("path", p).set("size", n).build();
    let esps = vec![
        Obj::new()
            .set("device", "vda1")
            .set("mounted_at", "/boot")
            .set(
                "contents",
                Obj::new().set(
                    "files",
                    vec![
                        file("EFI/BOOT/BOOTX64.EFI", 64),
                        file(SHIM, 64),
                        file(SYSTEMD_BOOT, 32),
                        file("EFI/Linux/gnomeos_51.1-66.efi", 1),
                        file("loader/random-seed", 32),
                    ],
                ),
            )
            .build(),
    ];
    let v = Obj::new()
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
                .set("esps", esps)
                .set("sysupdate", Obj::new().set("gnomeos", g)),
        )
        .build();
    crate::load::layout::Layout::from_json(v).unwrap()
}

/// The restored ESP at /esp: shim, systemd-boot, the two UKIs (each with
/// its "Safe mode" profile), the random seed.
fn esp() -> Tree {
    let t = Tree::new("gnomeos-check");
    t.file(
        "/esp/EFI/Linux/gnomeos_51.1-66.efi",
        gnome_uki("51.1-66", GN_B_HASH),
    )
    .file(
        "/esp/EFI/Linux/gnomeos_51.1.efi",
        gnome_uki("51.1", GN_A_HASH),
    )
    .file(&format!("/esp/{SHIM}"), vec![1u8; 64])
    .file("/esp/EFI/BOOT/BOOTX64.EFI", vec![1u8; 64])
    .file(&format!("/esp/{SYSTEMD_BOOT}"), vec![2u8; 32])
    .file("/esp/loader/random-seed", vec![3u8; 32]);
    t
}

fn sys(t: &Tree) -> Sys {
    Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true)
}

#[test]
fn uki_versions() {
    assert_eq!(
        uki_version("gnomeos_51.1-66.efi").as_deref(),
        Some("51.1-66")
    );
    assert_eq!(
        uki_version("EFI/Linux/gnomeos_51.1+3-0.efi").as_deref(),
        Some("51.1")
    );
    assert_eq!(
        uki_version("gnomeos_51.1-70+2.efi").as_deref(),
        Some("51.1-70")
    );
    assert_eq!(uki_version("kde-linux_1.efi"), None);
    assert_eq!(uki_version("gnomeos_.efi"), None);
    assert_eq!(uki_version("gnomeos_51.1.conf"), None);
}

/// The restored gnomeos51-tpm as it should be: each UKI and its Safe mode
/// profile on its own slot, read off the restored table's PARTUUIDs.
#[test]
fn check_passes() {
    let t = esp();
    let c = check(&sys(&t), &layout(), "/esp", &entries());
    assert!(c.errors.is_empty() && c.warnings.is_empty(), "{c:?}");
    assert_eq!(
        c.summary,
        "2 UKIs, each usrhash= a restored slot's root hash (slots 51.1, 51.1-66); the booted version 51.1-66's UKI is there"
    );
    // The boot counter in a name: the same version.
    std::fs::rename(
        t.p("/esp/EFI/Linux/gnomeos_51.1.efi"),
        t.p("/esp/EFI/Linux/gnomeos_51.1+2-1.efi"),
    )
    .unwrap();
    let c = check(&sys(&t), &layout(), "/esp/", &entries());
    assert!(c.errors.is_empty(), "{c:?}");
}

/// A PARTUUID or a GPT name that isn't the dump's (a table made another
/// way): the slot's root hash moves, and the UKIs booting it boot nothing.
#[test]
fn check_reads_the_restored_table() {
    let t = esp();
    let mut e = entries();
    e[4].1 = "86464952-06f3-fb47-0a57-84bcb1447aee".into();
    e[1].2 = "gnomeos_usr_v_51.2".into();
    let c = check(&sys(&t), &layout(), "/esp", &e);
    let all = c.errors.join("\n");
    for want in [
        "partition 5 (51.1-66's usr) has PARTUUID 86464952-06f3-fb47-0a57-84bcb1447aee, the dump's was 86464952-06f3-fb47-0a57-84bcb1447aed",
        "partition 2 (51.1's verity) is named \"gnomeos_usr_v_51.2\", the dump's was \"gnomeos_usr_v_51.1\"",
        "the 51.1-66 slot's restored PARTUUIDs make root hash",
        &format!(
            "EFI/Linux/gnomeos_51.1-66.efi: profile 0 (main)'s usrhash={GN_B_HASH} is no restored slot's root hash"
        ),
        &format!(
            "EFI/Linux/gnomeos_51.1-66.efi: profile 1 (Safe mode)'s usrhash={GN_B_HASH} is no restored slot's root hash"
        ),
        "EFI/Linux/gnomeos_51.1-66.efi, the booted version's UKI, doesn't boot the booted version's slot",
    ] {
        assert!(all.contains(want), "{want}\n{all}");
    }
    // A partition the table hasn't.
    let no5: Entries = entries().into_iter().filter(|e| e.0 != 5).collect();
    let c = check(&sys(&t), &layout(), "/esp", &no5);
    assert!(
        c.errors
            .iter()
            .any(|x| x == "the restored table has no partition 5 (vda5, 51.1-66's usr)"),
        "{c:?}"
    );
}

/// Every command line counts: a profile's or an addon's usrhash= that no
/// slot has fails, as does a UKI with none, or an addon's in loader/addons.
#[test]
fn check_reads_profiles_and_addons() {
    let t = esp();
    t.file(
        "/esp/EFI/Linux/gnomeos_51.1-66.efi.extra.d/debug.addon.efi",
        addon(&format!("usrhash={}", "ab".repeat(32))),
    );
    let c = check(&sys(&t), &layout(), "/esp", &entries());
    assert_eq!(
        c.errors,
        [format!(
            "EFI/Linux/gnomeos_51.1-66.efi: addon EFI/Linux/gnomeos_51.1-66.efi.extra.d/debug.addon.efi's usrhash={} is no restored slot's root hash: it would boot no /usr",
            "ab".repeat(32)
        )]
    );
    // An addon for every UKI, in loader/addons: both fail.
    std::fs::remove_dir_all(t.p("/esp/EFI/Linux/gnomeos_51.1-66.efi.extra.d")).unwrap();
    t.file(
        "/esp/loader/addons/x.addon.efi",
        addon(&format!("usrhash={GN_A_HASH}")),
    );
    let c = check(&sys(&t), &layout(), "/esp", &entries());
    assert!(c.errors.is_empty(), "{c:?}");
    assert_eq!(
        c.warnings,
        [
            "EFI/Linux/gnomeos_51.1-66.efi (version 51.1-66): addon loader/addons/x.addon.efi boots the slot of version 51.1"
        ]
    );
    // A UKI with no usrhash= anywhere.
    t.file(
        "/esp/EFI/Linux/gnomeos_51.0.efi",
        crate::sysupdate::tests::pe(&[
            (".linux", vec![0u8; 0x400]),
            (".cmdline", b"quiet".to_vec()),
        ]),
    );
    // A global addon leading nowhere: as the source had it (the dump
    // doesn't list them), a warning.
    t.file(
        "/esp/loader/addons/x.addon.efi",
        addon(&format!("usrhash={}", "ef".repeat(32))),
    );
    let c = check(&sys(&t), &layout(), "/esp", &entries());
    assert!(c.errors.is_empty(), "{c:?}");
    assert!(
        c.warnings
            .iter()
            .any(|w| w.contains("addon loader/addons/x.addon.efi's usrhash=")
                && w.contains("an addon for every UKI")),
        "{c:?}"
    );
    std::fs::remove_file(t.p("/esp/loader/addons/x.addon.efi")).unwrap();
    let c = check(&sys(&t), &layout(), "/esp", &entries());
    assert_eq!(
        c.errors,
        ["EFI/Linux/gnomeos_51.0.efi has no usrhash=: the /usr it boots can't be told"]
    );
}

/// A half version the dump warned about stays a warning; the booted
/// version's UKI gone, shim gone, systemd-boot replaced (bootctl install)
/// fail; a loader/ file of another size is a warning.
#[test]
fn check_the_esp() {
    let t = esp();
    let mut l = layout();
    let g =
        l.v.at_mut(&["boot", "sysupdate", "gnomeos", "ukis", "1"])
            .unwrap();
    *g = uki("EFI/Linux/gnomeos_51.1.efi", "51.1", &"cd".repeat(32), None);
    t.file(
        "/esp/EFI/Linux/gnomeos_51.1.efi",
        gnome_uki("51.1", &"cd".repeat(32)),
    );
    let c = check(&sys(&t), &l, "/esp", &entries());
    assert!(c.errors.is_empty(), "{c:?}");
    assert_eq!(c.warnings.len(), 2, "{c:?}");
    assert!(
        c.warnings[0].contains("is no slot's, as on the source (a half version, kept as is)"),
        "{c:?}"
    );
    std::fs::remove_file(t.p("/esp/EFI/Linux/gnomeos_51.1-66.efi")).unwrap();
    std::fs::remove_file(t.p(&format!("/esp/{SHIM}"))).unwrap();
    t.file(&format!("/esp/{SYSTEMD_BOOT}"), vec![2u8; 40])
        .file("/esp/loader/random-seed", vec![3u8; 16])
        .file(
            "/esp/EFI/Linux/gnomeos_51.1.efi",
            gnome_uki("51.1", GN_A_HASH),
        );
    let c = check(&sys(&t), &layout(), "/esp", &entries());
    assert_eq!(
        c.errors,
        [
            "the booted version 51.1-66 has no UKI on the restored ESP".to_string(),
            format!("{SHIM} isn't on the restored ESP"),
            format!("{SYSTEMD_BOOT} is 40 bytes, the dump's 32"),
        ]
    );
    assert_eq!(
        c.warnings,
        ["loader/random-seed is 16 bytes, the dump's 32"]
    );
    // No UKI at all.
    std::fs::remove_file(t.p("/esp/EFI/Linux/gnomeos_51.1.efi")).unwrap();
    let c = check(&sys(&t), &layout(), "/esp", &entries());
    assert_eq!(
        c.errors[0],
        "the restored ESP has no EFI/Linux/gnomeos_*.efi"
    );
}

/// A UKI booting the empty slot fails (sysupdate may overwrite it).
#[test]
fn check_an_empty_slot() {
    let t = esp();
    let mut l = layout();
    let sl =
        l.v.at_mut(&["boot", "sysupdate", "gnomeos", "slots", "0"])
            .unwrap();
    *sl = Obj::new()
        .set("version", Value::Null)
        .set("empty", true)
        .set("usr", Obj::new().set("device", "vda3"))
        .set("verity", Obj::new().set("device", "vda2"))
        .set("roothash", GN_A_HASH)
        .build();
    let c = check(&sys(&t), &l, "/esp", &entries());
    assert_eq!(
        c.errors,
        [
            format!(
                "EFI/Linux/gnomeos_51.1.efi: profile 0 (main)'s usrhash={GN_A_HASH} is the empty slot, which is empty"
            ),
            format!(
                "EFI/Linux/gnomeos_51.1.efi: profile 1 (Safe mode)'s usrhash={GN_A_HASH} is the empty slot, which is empty"
            ),
        ]
    );
    assert!(
        c.summary.contains("(slots 51.1-66; one empty)"),
        "{}",
        c.summary
    );
}

/// The subcommand: a table on a file standing in for the target disk.
#[test]
fn main_reads_the_device() {
    use crate::parttable::build::{GptSpec, write_gpt};
    let t = esp();
    let mut img = vec![0u8; 16 << 20];
    let ps = parts();
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "11111111-2222-4333-8444-555555555555",
            parts: ps
                .iter()
                .map(|(n, l, ty, u, _)| {
                    (
                        *ty,
                        *u,
                        u64::from(*n) * 2048,
                        u64::from(*n) * 2048 + 2047,
                        0,
                        *l,
                    )
                })
                .collect(),
        },
    );
    t.file("/disk", img).file("/l.json", layout().v.compact());
    let p = |x: &str| t.p(x).to_string_lossy().into_owned();
    // The ESP path is a host path: the test's tree is under its root.
    let code = main(&[p("/l.json"), p("/esp"), p("/disk")]);
    assert_eq!(code, 0);
    assert_eq!(main(&[p("/l.json"), p("/esp")]), 2);
    assert_eq!(main(&[p("/l.json"), p("/esp"), p("/nope")]), 3);
}

#[test]
fn reseal_is_51s() {
    assert!(RESEAL.iter().all(|c| !c.contains("policyref")));
    assert!(RESEAL[1].contains("--location=770 --pcr=0+1+2+3+4+5+7+11+14+15"));
}
