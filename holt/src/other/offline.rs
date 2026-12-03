//! `bko-holt dump --disk DEV...` on Linux: the report of a system that
//! can't run bko-holt itself, read off its disks from a Linux rescue system
//! (Redox, whose sshd serves no logins and whose libc this doesn't build
//! for, and Sculpt OS, Genode, which has no shell).  The system is told by
//! what's on the disks: `RedoxFS` is Redox's; a GPT partition named GENODE*
//! holding ext2 is Sculpt's.  Neither has an fstab: the report makes up one
//! line, its root filesystem's.  Raw boot areas (a BIOS boot partition, an
//! ESP that nothing mounts, the MBR's code) are kept byte for byte, for
//! load to write back.
//!
//! Nothing on the disks says which firmware booted the machine, but they say
//! which can: `firmware.boots` lists "bios" (there is MBR boot code) and
//! "uefi" (an ESP holds EFI/BOOT/BOOTX64.EFI, what firmware boots with no
//! NVRAM entry).  Sculpt's and Redox's images have both.  `firmware.mode`
//! keeps its one value, "uefi" only where UEFI is all the disks boot with:
//! load does the same for either, as it writes both boot areas back.

use super::{Family, RawDisk, found_json, read_disk};
use crate::bytes::{ByteSource, FileSource, OffsetSource};
use crate::fatfs::Volume;
use crate::json::{Obj, Value};
use crate::parttable::Table;

use crate::sys::Sys;

/// GPT's BIOS boot partition (GRUB's core, Redox's stage 2).
pub const BIOS_BOOT: &str = "21686148-6449-6e6f-744e-656564454649";

/// The EFI loader firmware boots off a disk with no NVRAM entry.
const FALLBACK: &str = "EFI/BOOT/BOOTX64.EFI";

pub fn report(sys: &Sys, devs: &[String], generated: &str) -> Result<Value, String> {
    let mut disks_json = Vec::new();
    let mut fam: Option<Family> = None;
    let mut root: Option<(String, String, Option<String>)> = None;
    let (mut bios, mut uefi) = (false, false);
    let mut evidence =
        vec!["read off the disks: their boot areas are kept byte for byte".to_string()];
    for dev in devs {
        let src = FileSource::open(&sys.p(dev)).map_err(|e| format!("{dev}: {e}"))?;
        let name = dev.trim_start_matches("/dev/").to_string();
        let d = RawDisk {
            name: name.clone(),
            path: dev.clone(),
            size: src.size(),
            sector: 512,
            model: None,
            serial: None,
        };
        let nm = name.clone();
        let (table, found) = read_disk(&src, &d, &|n, _| {
            crate::load::commands::part_path(&nm, n)
                .trim_start_matches("/dev/")
                .to_string()
        });
        let mut parts = Vec::new();
        for f in &found {
            let mut extra = Obj::new();
            let ty = f.field("type").unwrap_or("").to_ascii_lowercase();
            let label = f.field("partlabel").unwrap_or("").to_string();
            if ty == BIOS_BOOT {
                extra.put(
                    "boot_code",
                    Obj::new().set("kind", "bios-boot").set(
                        "image_b64",
                        super::image_b64(&OffsetSource {
                            inner: &src,
                            start: f.start,
                            len: f.size,
                        }),
                    ),
                );
            }
            super::esp_image(&src, f, &[], &mut extra);
            if ty == crate::parttable::ESP || ty == "0xef" {
                let esp = OffsetSource {
                    inner: &src,
                    start: f.start,
                    len: f.size,
                };
                match Volume::open(&esp).and_then(|v| v.find(FALLBACK)) {
                    Ok(Some(e)) if !e.dir => {
                        uefi = true;
                        evidence.push(format!("{}: {FALLBACK}", f.name));
                    }
                    Ok(_) => {}
                    Err(e) => sys.warn(format!(
                        "{}: the ESP can't be read ({e}), so whether UEFI boots it isn't known",
                        f.name
                    )),
                }
            }
            let c = f.contents.first();
            if c.is_some_and(|c| c.kind == "redoxfs") {
                fam = Some(Family::Redox);
                root = Some((
                    f.name.clone(),
                    "redoxfs".into(),
                    c.and_then(|c| c.uuid.clone()),
                ));
            } else if label.starts_with("GENODE") && c.is_some_and(|c| c.kind.starts_with("ext")) {
                fam = fam.or(Some(Family::Genode));
                root = root.or(Some((
                    f.name.clone(),
                    c.map(|c| c.kind.clone()).unwrap_or_default(),
                    c.and_then(|c| c.uuid.clone()),
                )));
            }
            parts.push(found_json(f, vec![], extra));
        }
        let mut o = super::disk_obj(&d, "disk", Obj::new())
            .set("partition_table", super::table_json(table.as_ref(), &d))
            .set("partitions", parts);
        if let Some(t) = &table {
            let code = t.boot_code();
            if !crate::bytes::is_zero(code) {
                bios = true;
                evidence.push(format!(
                    "{name}: MBR boot code ({})",
                    crate::bootcode::identify(code).kind
                ));
            }
            o.put(
                "boot_code",
                super::boot_code_json(t)
                    // GRUB's core.img in the gap after the MBR, when there is one.
                    .set(
                        "gap_b64",
                        match t {
                            Table::Mbr(m) => m
                                .parts
                                .iter()
                                .map(|p| u64::from(p.start))
                                .min()
                                .filter(|&s| s > 1)
                                .map(|s| {
                                    super::image_b64(&OffsetSource {
                                        inner: &src,
                                        start: 512,
                                        len: (s - 1) * 512,
                                    })
                                }),
                            _ => None,
                        },
                    ),
            );
        }
        o.put("mounted_at", Vec::<String>::new());
        disks_json.push(o.build());
    }
    let fam = fam.ok_or("the disks hold neither RedoxFS (Redox) nor a GENODE partition with ext2 (Sculpt OS): bko-holt dump --disk reads only those")?;
    let (rootdev, rootfs, _uuid) = root.unwrap_or_default();
    let (id, name) = match fam {
        Family::Redox => ("redox", "Redox"),
        _ => ("sculpt", "Sculpt OS"),
    };
    let os = Obj::new()
        .set("family", fam.name())
        .set("id", id)
        .set("version_id", Value::Null)
        .set("pretty_name", name)
        .set("read_offline", true)
        .set("architecture", "x86_64");
    let fstab = vec![
        Obj::new()
            // The device, not the UUID: RedoxFS's newfs makes a new one.
            .set("spec", format!("/dev/{rootdev}"))
            .set("file", "/")
            .set("type", rootfs.as_str())
            .set("options", "")
            .set("freq", 0)
            .set("passno", 0)
            .set("resolves_to", rootdev.as_str())
            .set("made_up", true)
            .build(),
    ];
    let storage = Obj::new()
        .set("disks", disks_json)
        .set("mounts", Vec::<Value>::new())
        .set("swaps", Vec::<Value>::new())
        .set("fstab", fstab);
    let mode = if uefi && !bios { "uefi" } else { "bios" };
    let boots: Vec<String> = [(bios, "bios"), (uefi, "uefi")]
        .into_iter()
        .filter(|(b, _)| *b)
        .map(|(_, m)| m.to_string())
        .collect();
    let boot = Obj::new().set(
        "loader",
        Obj::new()
            .set("name", id)
            .set("firmware", mode)
            .set("evidence", evidence),
    );
    let mut out = Obj::new()
        .set("format", crate::report::FORMAT)
        .set("schema", crate::report::SCHEMA)
        .set(
            "tool",
            Obj::new()
                .set("name", "bko-holt")
                .set("version", env!("CARGO_PKG_VERSION")),
        )
        .set("generated", generated)
        .set("privileged", sys.privileged)
        .set("host", Obj::new().set("hostname", Value::Null))
        .set("os", os)
        .set("firmware", Obj::new().set("mode", mode).set("boots", boots))
        .set("storage", storage)
        .set("boot", boot);
    out.put("warnings", sys.warnings());
    Ok(out.build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fatfs::Kind;
    use crate::fatfs::testimg::{Geometry, Node, dir, fat, file};
    use crate::load::layout::Layout;
    use crate::parttable::build::{GptSpec, write_gpt};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// The dump of a Sculpt disk laid out as its image is (a BIOS boot
    /// partition, a 2.5 MiB FAT12 ESP holding ESP's nodes, GENODE* with
    /// ext2), with MBR boot code or none.
    fn sculpt(mbr: bool, esp: &[u8]) -> Value {
        let mut img = vec![0u8; 8 << 20];
        let spec = GptSpec {
            disk_guid: "11111111-2222-3333-4444-555555555555",
            parts: vec![
                (
                    BIOS_BOOT,
                    "aaaaaaaa-0000-0000-0000-000000000001",
                    40,
                    140,
                    0,
                    "BIOSBOOT",
                ),
                (
                    crate::parttable::ESP,
                    "aaaaaaaa-0000-0000-0000-000000000002",
                    141,
                    5255,
                    0,
                    "GRUB2",
                ),
                (
                    "0fc63daf-8483-4772-8e79-3d69d8477de4",
                    "aaaaaaaa-0000-0000-0000-000000000003",
                    5552,
                    16000,
                    0,
                    "GENODE*",
                ),
            ],
        };
        write_gpt(&mut img, 512, &spec);
        if mbr {
            img[..3].copy_from_slice(&[0xeb, 0x63, 0x90]);
        }
        img[141 * 512..141 * 512 + esp.len()].copy_from_slice(esp);
        let ext = crate::probe::ext::sample::image(0, 2, 1, "GENODE");
        img[5552 * 512..5552 * 512 + ext.len()].copy_from_slice(&ext);
        let t = Tree::new("offline");
        t.file("/dev/vdb", &img);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        report(&sys, &["/dev/vdb".to_string()], "2026-12-03T00:00:00Z").unwrap()
    }

    fn esp(nodes: &[Node]) -> Vec<u8> {
        let g = Geometry {
            kind: Kind::Fat12,
            total: 5088,
            spc: 4,
            reserved: 1,
            fatsz: 4,
            root_entries: 512,
            first: 2,
        };
        fat(g, 1, "GRUB2", nodes)
    }

    fn loader() -> Vec<u8> {
        esp(&[dir(
            "efi",
            vec![dir("boot", vec![file("bootx64.efi", "MZ")])],
        )])
    }

    /// (`firmware.mode`, `firmware.boots`, what the plan calls it); the
    /// loader's own `firmware` says the same as the mode.
    fn firmware(v: &Value) -> (String, Vec<String>, String) {
        let l = Layout::from_json(v.clone()).unwrap();
        let mode = l.str_at(&["firmware", "mode"]).unwrap().to_string();
        assert_eq!(l.str_at(&["boot", "loader", "firmware"]), Some(&*mode));
        let boots = l
            .arr(&["firmware", "boots"])
            .iter()
            .map(|b| b.as_str().unwrap().to_string())
            .collect();
        (mode, boots, l.boots())
    }

    /// What the disks boot with is read off them: Sculpt's image (GRUB in
    /// the MBR and in the ESP) both ways.
    #[test]
    fn firmware_read_off_the_disk() {
        let f = |m: &str, b: &[&str], p: &str| {
            (
                m.to_string(),
                b.iter().map(ToString::to_string).collect::<Vec<_>>(),
                p.to_string(),
            )
        };
        let v = sculpt(true, &loader());
        assert_eq!(firmware(&v), f("bios", &["bios", "uefi"], "BIOS or UEFI"));
        let ev = v.at(&["boot", "loader", "evidence"]).unwrap().compact();
        assert!(ev.contains("vdb2: EFI/BOOT/BOOTX64.EFI"), "{ev}");
        assert!(ev.contains("vdb: MBR boot code"), "{ev}");
        assert_eq!(
            firmware(&sculpt(false, &loader())),
            f("uefi", &["uefi"], "UEFI")
        );
        // An ESP with no loader, or one that's a directory, doesn't boot.
        for e in [
            esp(&[dir("efi", vec![])]),
            esp(&[dir(
                "efi",
                vec![dir("boot", vec![dir("bootx64.efi", vec![])])],
            )]),
        ] {
            assert_eq!(firmware(&sculpt(true, &e)), f("bios", &["bios"], "BIOS"));
        }
        assert_eq!(firmware(&sculpt(false, &esp(&[]))), f("bios", &[], "BIOS"));
    }

    /// An ESP this can't read is said, not taken for one with no loader.
    #[test]
    fn unreadable_esp_is_said() {
        let v = sculpt(true, &[0u8; 512]);
        assert_eq!(firmware(&v).1, ["bios"]);
        let w = v.get("warnings").unwrap().compact();
        assert!(w.contains("vdb2: the ESP can't be read"), "{w}");
    }
}
