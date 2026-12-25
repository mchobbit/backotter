//! `OpenMandriva` Lx ROME 26.09 (docs/design/openmandriva.md): Calamares's
//! layout in small, as the QEMU rehearsal's install has it ("What the
//! installer makes"): GPT with the ESP (vfat at /boot/efi, umask=0077) and
//! a LUKS1 container opened as `luks-<UUID>`, holding the ext4 root with
//! /boot inside it; crypttab naming `/crypto_keyfile.bin` (a second
//! keyslot), `calamares-luks.conf` putting it and crypttab in dracut's
//! `/boot/initrd-K.img` (`initrd0.img` a link to it); GRUB 2 in /boot/grub2
//! as grub2-install wrote it with `--bootloader-id=OpenMandriva_Lx_[GRUB]`
//! (no shim, no grub2-efi), its image copied to `EFI/BOOT/bootx64.efi`,
//! the NVRAM entry booting it; dnf5's rpm database.  Mageia's, PCLinuxOS's
//! and Fedora's plans are their own scenarios' and the corpus's golden
//! plans (holt/tests/golden_plans.rs), which this support leaves as they
//! were.

use super::{arr, efi_load_option, luks1_header, plan_text, put, run, s};
use crate::json::Value;
use crate::load::commands::{Built, Cmd, DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_BSDTAR};
use crate::load::{Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// The ISO's kernel (docs/design/openmandriva.md).
const KV: &str = "7.2.7-desktop-1omv2690";
const ESP_PART: &str = "0e1a2b3c-0000-4000-8000-000000000001";
/// `ext::sample::image`'s UUID: the ext4 root inside the container.
const ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const LUKS_UUID: &str = "0e1a2b3c-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// grub2-install's ID, from bootloader.conf's `efiBootloaderId: "OpenMandriva Lx [GRUB]"`
/// through Calamares's `efi_label` (brackets kept).
const EFI_ID: &str = "OpenMandriva_Lx_[GRUB]";
/// `OpenMandriva` Lx ROME 26.09's /usr/lib/os-release (/etc/os-release links
/// to it): no `ID_LIKE`, `VERSION_CODENAME=rome`.
const OS_RELEASE: &str = "NAME=\"OpenMandriva Lx\"\nVERSION=\"26.09 (ROME) Rolling\"\nID=\"openmandriva\"\nVERSION_ID=\"26.09\"\nBUILD_ID=\"20260915.01\"\nPRETTY_NAME=\"OpenMandriva Lx 26.09 (ROME) Rolling\"\nVERSION_CODENAME=\"rome\"\nANSI_COLOR=\"1;43\"\nLOGO=\"openmandriva\"\nCPE_NAME=\"cpe:/o:openmandriva:openmandriva_lx:26.09\"\nHOME_URL=\"http://openmandriva.org/\"\nBUG_REPORT_URL=\"https://github.com/OpenMandrivaAssociation/distribution/issues\"\n";

fn mapper() -> String {
    format!("luks-{LUKS_UUID}")
}

/// The rehearsal's install in small, with `EFI/BOOT/bootx64.efi` a copy of
/// grubx64.efi when FALLBACK (installEFIFallback), else no fallback file.
fn openmandriva(fallback: bool) -> (Tree, FakeRunner) {
    use crate::efi::GLOBAL;
    let t = Tree::new(&format!("scn-openmandriva-{fallback}"));
    let mut img = vec![0u8; 100 * MIB];
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "0e1a2b3c-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 2048, 73727, 0, "EFI"),
                (
                    LINUX,
                    "0e1a2b3c-0000-4000-8000-000000000002",
                    73728,
                    204_766,
                    0,
                    "root",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x0e1a_0001, ""));
    put(&mut img, 73728, &luks1_header(LUKS_UUID));
    let (hex, name) = (LUKS_UUID.replace('-', ""), mapper());
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 131_039, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../vda1")
        .file("/sys/block/vda/device/model", "")
        .disk("dm-0", "253:0", &root_fs, 512)
        .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
        .file(
            "/sys/block/dm-0/dm/uuid",
            format!("CRYPT-LUKS1-{hex}-{name}\n"),
        )
        .file("/sys/block/dm-0/slaves/vda2", "")
        .file("/sys/block/vda/vda2/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{name}"), "../dm-0");
    let k = KV;
    let opts = format!(
        "root=UUID={ROOT} ro quiet rd.luks.uuid={LUKS_UUID} splash logo.nologo audit=0 rd.timeout=120"
    );
    let cfg = format!(
        "insmod part_gpt\ninsmod cryptodisk\ninsmod luks\ninsmod ext2\ncryptomount -u {hex}\nsearch --no-floppy --fs-uuid --set=root {ROOT}\nmenuentry 'OpenMandriva Lx' --class openmandriva {{\n\tlinux\t/boot/vmlinuz-{k} {opts}\n\tinitrd\t/boot/initrd-{k}.img\n}}\n"
    );
    t.file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .symlink("/lib", "usr/lib")
        .file(
            "/etc/fstab",
            format!("UUID=0E1A-0001                            /boot/efi      vfat    defaults,noatime,umask=0077,iocharset=iso8859-1 0 2\n/dev/mapper/{name} /              ext4    defaults,noatime,discard 0 1\ntmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n"),
        )
        .file(
            "/etc/crypttab",
            format!("{name}              UUID={LUKS_UUID}                                      /crypto_keyfile.bin luks\n"),
        )
        .file("/crypto_keyfile.bin", vec![0x5au8; 2048])
        .file(
            "/etc/dracut.conf.d/calamares-luks.conf",
            "install_items+=\" /etc/crypttab /crypto_keyfile.bin \"\n",
        )
        .file(
            "/usr/lib/dracut/dracut.conf.d/50-dracut-distro.conf",
            "hostonly=\"no\"\n",
        )
        .file(
            "/proc/self/mountinfo",
            format!("26 1 253:0 / / rw,noatime shared:1 - ext4 /dev/mapper/{name} rw,discard\n27 26 254:1 / /boot/efi rw,noatime shared:2 - vfat /dev/vda1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=iso8859-1\n40 26 0:5 / /dev rw - devtmpfs devtmpfs rw\n"),
        )
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
        .file(
            "/etc/default/grub",
            format!("GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid={LUKS_UUID} splash logo.nologo audit=0 rd.timeout=120'\nGRUB_DEFAULT=saved\nGRUB_SAVEDEFAULT=true\nGRUB_DISTRIBUTOR='openmandriva'\nGRUB_ENABLE_CRYPTODISK=y\nGRUB_TIMEOUT=5\n"),
        )
        .file("/boot/grub2/grub.cfg", &cfg)
        .file(
            "/boot/grub2/grubenv",
            format!("# GRUB Environment Block\n# WARNING: Do not edit this file by tools other than grub-editenv!!!\nsaved_entry=OpenMandriva Lx\n{}", "#".repeat(940)),
        )
        .file("/boot/grub2/x86_64-efi/normal.mod", "x")
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "omvtest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} {opts}\n"))
        .dir("/var/lib/rpm")
        .file("/etc/dnf/dnf.conf", "[main]\nclean_requirements_on_remove=True\n")
        .file(&format!("/boot/vmlinuz-{k}"), vec![b'k'; 20])
        .file(&format!("/boot/initrd-{k}.img"), vec![b'i'; 21])
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .symlink("/boot/initrd0.img", &format!("initrd-{k}.img"))
        .dir(&format!("/usr/lib/modules/{k}/kernel"));
    // The ESP: grub2-install's image, and its byte copy at the fallback
    // path (installEFIFallback); the firmware booted the entry
    // grub2-install made.
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grubx64 = vec![3u8; 400];
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0000"),
            efi_load_option(
                EFI_ID,
                1,
                2048,
                71680,
                ESP_PART,
                &format!("\\EFI\\{EFI_ID}\\grubx64.efi"),
            ),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 0, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(&format!("/boot/efi/EFI/{EFI_ID}/grubx64.efi"), &grubx64)
        .dir("/boot/efi/EFI/BOOT");
    if fallback {
        t.file("/boot/efi/EFI/BOOT/bootx64.efi", &grubx64);
    }
    let rpms: String = [
        ("grub2", "2.12-30-omv2690", "x86_64"),
        ("dracut", "112-1-omv2690", "x86_64"),
        ("cryptsetup", "2.8.1-1-omv2690", "x86_64"),
        ("efibootmgr", "18-3-omv2690", "x86_64"),
        ("e2fsprogs", "1.47.3-1-omv2690", "x86_64"),
        ("dosfstools", "4.2-6-omv2690", "x86_64"),
        ("kernel-desktop", "7.2.7-1-omv2690", "x86_64"),
        ("dnf5", "5.2.17-1-omv2690", "x86_64"),
        ("bsdtar", "3.8.9-1-omv2690", "x86_64"),
        ("cpio", "3.8.9-1-omv2690", "x86_64"),
    ]
    .iter()
    .map(|(n, v, a)| format!("{n}\t{v}\t{a}\n"))
    .collect();
    let runner = FakeRunner::default().with(
        "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
        &rpms,
    );
    (t, runner)
}

/// V's plan, vda going to vdb, with load's ARGS after the layout's name.
fn plan_of(v: &Value, args: &[&str]) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"]
        .iter()
        .chain(args)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

fn dump(fallback: bool) -> Value {
    let (t, runner) = openmandriva(fallback);
    run(&t, true, runner)
}

fn boot_stage(b: &Built) -> String {
    b.stage(Stage::Boot).iter().map(Cmd::shell).collect()
}

/// The boot stage's check of the new grubx64.efi (`cryptomount_check`).
fn cryptomount_cmd(b: &Built) -> Option<Cmd> {
    b.stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.len() == 3 && c.argv[0] == "sh" && c.argv[2].contains("cryptomount -u"))
        .cloned()
}

/// The dump: supported by its ID and codename; rpm's names; dracut's
/// /boot/initrd-K.img (initrd0.img no kernel of its own); GRUB 2 in
/// /boot/grub2, no shim; the ESP's two files the same bytes; the LUKS1
/// container under / with crypttab's key file.
#[test]
fn openmandriva_dump() {
    let v = dump(true);
    assert_eq!(
        (
            s(&v, &["os", "id"]),
            s(&v, &["os", "version_id"]),
            s(&v, &["os", "version_codename"])
        ),
        ("openmandriva", "26.09", "rome")
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "grub", "dir"]), "/boot/grub2");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    assert_eq!(
        s(
            &v,
            &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]
        ),
        "y"
    );
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(
        (s(esp, &["device"]), s(esp, &["mounted_at"])),
        ("vda1", "/boot/efi")
    );
    let mut files: Vec<&str> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    files.sort_unstable();
    assert_eq!(
        files,
        [
            "EFI/BOOT/bootx64.efi".to_string(),
            format!("EFI/{EFI_ID}/grubx64.efi")
        ]
    );
    let kernels: Vec<(&str, Option<u64>)> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| {
            (
                s(x, &["version"]),
                x.get("initrd_bytes").and_then(Value::as_u64),
            )
        })
        .collect();
    assert_eq!(kernels, [(KV, Some(21))]);
    assert_eq!(s(&v, &["storage", "crypttab", "0", "name"]), mapper());
    assert_eq!(
        s(&v, &["storage", "crypttab", "0", "key_file"]),
        "/crypto_keyfile.bin"
    );
    let c = v
        .at(&["storage", "disks", "0", "partitions", "1", "content"])
        .unwrap();
    assert_eq!(
        (s(c, &["type"]), s(c, &["version"]), s(c, &["uuid"])),
        ("crypto_LUKS", "1", LUKS_UUID)
    );
}

/// The plan (docs/design/openmandriva.md, "Other repo changes"): the LUKS1
/// container made again with its UUID, the passphrase GRUB asks for beside
/// the restored key file's keyslot; each kernel's image remade by dracut
/// read with bsdtar (`DRACUT_EACH_KERNEL_BSDTAR`, never lsinitrd's
/// `DRACUT_EACH_KERNEL`); grub2-install run again with the bracketed ID,
/// quoted, and --no-nvram (never Fedora's keep-the-ESP arm); the new image
/// checked for `cryptomount -u`; the fallback renewed as a copy of it;
/// grub.cfg remade; the NVRAM entry made by efibootmgr.
#[test]
fn openmandriva_uefi_luks1() {
    let v = dump(true);
    let b = plan_of(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
    assert!(
        asm.contains("cryptsetup luksFormat --batch-mode --type=luks1 ")
            && asm.contains(&format!(" --uuid={LUKS_UUID} "))
            && asm.contains("GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y)"),
        "{asm}"
    );
    let bt = boot_stage(&b);
    let key = bt
        .find("--key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb2")
        .expect(&bt);
    let d = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(DRACUT_EACH_KERNEL_BSDTAR)
        ))
        .expect(&bt);
    let g = bt
        .find(&format!("chroot /mnt/bko-target grub2-install --target=x86_64-efi --efi-directory=/boot/efi '--bootloader-id={EFI_ID}' --no-nvram\n"))
        .expect(&bt);
    let check = bt.find("cryptomount -u ").expect(&bt);
    let cp = bt
        .find(&format!("cp '/mnt/bko-target/boot/efi/EFI/{EFI_ID}/grubx64.efi' /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n"))
        .expect(&bt);
    let cfg = bt
        .find("grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    let nvram = bt
        .find(&format!("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label '{EFI_ID}' --loader '\\EFI\\{EFI_ID}\\grubx64.efi'\n"))
        .expect(&bt);
    assert!(
        key < d && d < g && g < check && check < cp && cp < cfg && cfg < nvram,
        "{bt}"
    );
    assert_eq!(bt.matches("grub2-install").count(), 1, "{bt}");
    let all = plan_text(&b);
    assert!(!all.contains(&shell_quote(DRACUT_EACH_KERNEL)), "{all}");
    // Outside the dracut step, whose fallback names lsinitrd's places
    // (/boot/initramfs-K.img) and says "lsinitrd -k" without running it.
    let rest = all.replace(&shell_quote(DRACUT_EACH_KERNEL_BSDTAR), "");
    assert_ne!(rest, all);
    for not in ["shim", "grub-install", "initramfs-", "lsinitrd", "i386-pc"] {
        assert!(!rest.contains(not), "{not}: {rest}");
    }
    let notes = b.notes.join("\n");
    assert!(
        notes.contains(&format!(
            "OpenMandriva: GRUB 2 without shim, so grub2-install writes EFI/{EFI_ID}/grubx64.efi again"
        )),
        "{notes}"
    );
    assert!(!notes.contains("through shim"), "{notes}");
}

/// The check, run: the new grubx64.efi must hold `cryptomount -u` with the
/// container's UUID, without its dashes (grub-probe's) or with them, any
/// case; one naming another container, or none, stops the step with a
/// message.  The image is a stand-in in a tree.
#[test]
fn openmandriva_cryptomount_check_runs() {
    let b = plan_of(&dump(true), &[]);
    let c = cryptomount_cmd(&b).expect("the cryptomount check");
    let t = Tree::new("scn-openmandriva-cryptomount");
    let target = t.p("/mnt/bko-target");
    let script = c.argv[2].replace("/mnt/bko-target", &target.to_string_lossy());
    assert!(script.contains(&*target.to_string_lossy()), "{script}");
    let f = format!("/mnt/bko-target/boot/efi/EFI/{EFI_ID}/grubx64.efi");
    let hex = LUKS_UUID.replace('-', "");
    let try_with = |image: Option<Vec<u8>>| {
        let _ = std::fs::remove_file(t.p(&f));
        if let Some(i) = image {
            t.file(&f, i);
        }
        std::process::Command::new("sh")
            .args(["-c", &script])
            .output()
            .unwrap()
    };
    let embed = |line: &str| {
        let mut i = vec![0u8; 64];
        i.extend(b"\x7fELF");
        i.extend(format!("search.fs_uuid ... \n{line}\nset prefix=($root)'/boot/grub2'\n").bytes());
        i.extend([0u8; 64]);
        i
    };
    for good in [
        format!("cryptomount -u {hex}"),
        format!("cryptomount -u {LUKS_UUID}"),
        format!("cryptomount -u {}", hex.to_ascii_uppercase()),
    ] {
        let o = try_with(Some(embed(&good)));
        assert!(
            o.status.success(),
            "{good}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    for bad in [
        Some(embed("cryptomount -u 0e1a2b3c6b0a4d6c9a2e000000000000")),
        Some(embed("set root=hd0,gpt2")),
        None,
    ] {
        let o = try_with(bad);
        assert!(!o.status.success());
        assert!(
            String::from_utf8_lossy(&o.stderr)
                .contains(&format!("no `cryptomount -u {LUKS_UUID}` in it")),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
}

/// No fallback file on the source: none made (only a copy the source had
/// is renewed).  /boot on no LUKS container GRUB reads
/// (`GRUB_ENABLE_CRYPTODISK` not y): grub2-install still, no cryptomount
/// check.
#[test]
fn openmandriva_without_fallback_or_cryptodisk() {
    let b = plan_of(&dump(false), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    assert!(
        bt.contains(&format!("'--bootloader-id={EFI_ID}' --no-nvram\n"))
            && cryptomount_cmd(&b).is_some(),
        "{bt}"
    );
    assert!(!bt.contains("EFI/BOOT/BOOTX64.EFI"), "{bt}");
    let mut v = dump(true);
    v.at_mut(&["boot", "grub", "default_grub"])
        .unwrap()
        .put("GRUB_ENABLE_CRYPTODISK", "n");
    let b = plan_of(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    assert!(bt.contains("grub2-install --target=x86_64-efi"), "{bt}");
    assert!(cryptomount_cmd(&b).is_none(), "{bt}");
}

/// The source booted through somebody's shim: still `OpenMandriva`'s own
/// GRUB again (never the keep-the-ESP arm), with a note that it is
/// unsigned.
#[test]
fn openmandriva_through_a_shim_of_the_owners() {
    let mut v = dump(true);
    v.at_mut(&["boot", "loader"]).unwrap().put("via_shim", true);
    let b = plan_of(&v, &[]);
    let bt = boot_stage(&b);
    assert!(
        bt.contains(&format!("'--bootloader-id={EFI_ID}' --no-nvram\n")),
        "{bt}"
    );
    let notes = b.notes.join("\n");
    assert!(
        !notes.contains("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)")
            && notes.contains("OpenMandriva: the source booted through shim"),
        "{notes}"
    );
}

/// `OpenMandriva` that isn't ROME (Rock, or no codename): load refuses its
/// dump, as dump refuses the system (osrel::check_supported).
#[test]
fn openmandriva_not_rome_is_refused() {
    for codename in [Some("rock"), None] {
        let mut v = dump(true);
        let os = v.at_mut(&["os"]).unwrap();
        os.put(
            "version_codename",
            codename.map_or(Value::Null, Value::from),
        );
        let e = crate::load::layout::Layout::from_json(v)
            .err()
            .expect("refused");
        assert!(
            e.contains("OpenMandriva Lx 26.09") && e.contains("ROME (VERSION_CODENAME=rome) only"),
            "{e}"
        );
    }
}
