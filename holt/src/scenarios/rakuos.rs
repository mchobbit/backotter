//! `RakuOS` 45 (docs/design/rakuos-support.md), as the two guests that its own
//! installer made show it (R4, 2026-12-28): `rakuos45`, and `rakuos45-luks`
//! with a passphrase.  The text files, the mounts and the identifiers are
//! theirs; the disk is smaller, and each file system no more than its
//! superblock.  What the tests expect of device, UUID and subvolume is
//! written by hand from the guests' `lsblk`, `blkid` and `findmnt`.

use super::ostree::{kinoite_ostree, kinoite_runner};
use super::{LINUX, MIB, arr, plan_text_of, put, refusals, run, s, set_in};
use crate::efi::real::unhex;
use crate::json::Value;
use crate::load::codes::{Notes, Problem};
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Options, Parsed, Stage, parse_args, rawlist};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, ext, fat, luks, lvm};
use crate::sys::{FakeRunner, Runner, SourceChroot, Sys};
use crate::testutil::Tree;

const CSUM: &str = "13f1519abab6ee88be329f442d64aeff1b139a0a98c071df6fd2ae1c8138a776";
const BOOTCSUM: &str = "2463e743c6a823c49bf69a4267e1a7eeba08a7c66de46dd8ae4610859b10c728";
const KERNEL: &str = "7.3.10-rakuos.1.v2.fc45.x86_64";

/// What tells the two guests apart.
struct Guest {
    host: &'static str,
    /// The PARTUUIDs of the EFI partition, /boot and the root's.
    parts: [&'static str; 3],
    /// The UUIDs of the file systems on them.
    esp: &'static str,
    boot: &'static str,
    root: &'static str,
    /// The root's device, as the mounts name it.
    root_on: &'static str,
    /// The words that only an encrypted install's entries have.
    luks_words: &'static str,
    /// The firmware's entry `RakuOS`, which the installer made.
    boot_entry: &'static str,
}
const PLAIN: Guest = Guest {
    host: "rakuos45",
    parts: [
        "7fc92ac8-2d94-483f-9ea5-088ba1b0a071",
        "191230c4-9326-4356-8ff6-b09d6ba99785",
        "15c4f960-ff3d-4020-9835-30a46f1eafcf",
    ],
    esp: "9A6E-A887",
    boot: BOOT,
    root: ROOT,
    root_on: "/dev/vda3",
    luks_words: "",
    boot_entry: "010000006200520061006b0075004f005300000004012a000100000000080000000000000000100000000000c82ac97f942d3f489ea5088ba1b0a0710202040434005c004500460049005c006600650064006f00720061005c007300680069006d007800360034002e0065006600690000007fff0400",
};
const ENCRYPTED: Guest = Guest {
    host: "rakuos45-luks",
    parts: [
        "980458fe-a088-4bd1-b97d-a454e6ffe797",
        "eafb0246-d8cd-47f5-a9c5-65ba588aa213",
        "01355deb-81dc-49e4-9654-ac72e653e16f",
    ],
    esp: "D5BE-5770",
    boot: "7772c3e5-c75b-42aa-a069-291fbbd1b25b",
    root: "f7bc8c2a-3658-4223-b63f-48fabe8328d1",
    root_on: "/dev/mapper/root",
    luks_words: LUKS_WORDS,
    boot_entry: "010000006200520061006b0075004f005300000004012a000100000000080000000000000000100000000000fe58049888a0d14bb97da454e6ffe7970202040434005c004500460049005c006600650064006f00720061005c007300680069006d007800360034002e0065006600690000007fff0400",
};
/// The unencrypted guest's /boot and root.
const BOOT: &str = "41bca681-580b-488e-97b8-635c8f938818";
const ROOT: &str = "25cbf270-c31a-4e59-bde5-59e2d997537a";
/// The other one's container.
const LUKS: &str = "bbac1853-72ae-4634-bc87-8c8bc6a5b093";
const LUKS_WORDS: &str = "rd.luks.name=bbac1853-72ae-4634-bc87-8c8bc6a5b093=root rd.luks.options=bbac1853-72ae-4634-bc87-8c8bc6a5b093=discard ";
/// The word that every install's entries have.
const DISCARD: &str = "rd.luks.options=discard";

const OS_RELEASE: &str = "NAME=\"RakuOS KDE\"\nVERSION=\"45 (Chojiro)\"\nRELEASE_TYPE=stable\nID=rakuos\nID_LIKE=\"fedora\"\nVERSION_ID=45\nVERSION_CODENAME=\"Chojiro\"\nPRETTY_NAME=\"RakuOS KDE 45 (Chojiro)\"\nPLATFORM_ID=\"platform:f45\"\nVARIANT=\"bootc\"\nVARIANT_ID=kde\n";
const ESP_MOUNT: &str = "2 82 254:1 / /boot/efi ro,relatime shared:700 - vfat /dev/vda1 ro,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n";

fn guest(encrypted: bool) -> &'static Guest {
    if encrypted { &ENCRYPTED } else { &PLAIN }
}

/// G's kernel words, `OSTREE` standing for the deployment's.
fn options(g: &Guest) -> String {
    format!(
        "root=UUID={} rootflags=subvol=/@ rw boot=UUID={} OSTREE {}rhgb quiet {DISCARD} console=tty0 console=ttyS0,115200",
        g.root, g.boot, g.luks_words
    )
}

/// OPTIONS for the deployment SERIAL.
fn with_ostree(options: &str, serial: u32) -> String {
    let ostree = format!("ostree=/ostree/boot.0/default/{BOOTCSUM}/{serial}");
    if options.contains("OSTREE") {
        options.replace("OSTREE", &ostree)
    } else {
        format!("{options} {ostree}")
    }
}

/// The two deployments' entries with OPTIONS, the test guests' own
/// `bko.rollback=1` on the one that is running.
fn entries(t: &Tree, options: &str) {
    for (n, serial, more) in [(1, 1, ""), (2, 0, " bko.rollback=1")] {
        t.file(
            &format!("/boot/loader.0/entries/ostree-{n}.conf"),
            format!(
                "title RakuOS KDE 45 (Chojiro) (ostree:{serial})\nversion {n}\noptions {}{more}\nlinux /boot/ostree/default-{BOOTCSUM}/vmlinuz-{KERNEL}\ninitrd /boot/ostree/default-{BOOTCSUM}/initramfs-{KERNEL}.img\n",
                with_ostree(options, serial)
            ),
        );
    }
}

fn edit(t: &Tree, path: &str, change: impl Fn(String) -> String) {
    let text = std::fs::read_to_string(t.p(path)).unwrap();
    t.file(path, change(text));
}

/// IMAGE with the 16 bytes of UUID at AT.
fn with_uuid(mut image: Vec<u8>, at: usize, uuid: &str) -> Vec<u8> {
    image[at..at + 16].copy_from_slice(&unhex(&uuid.replace('-', "")));
    image
}

/// The root's btrfs, with the installer's features (`dump-super`).
fn root_fs(uuid: &str) -> Vec<u8> {
    let image = btrfs::sample::image("root", 0x1 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200);
    let mut image = with_uuid(image, 0x1_0020, uuid);
    // free_space_tree, its valid bit, block_group_tree
    image[0x1_00b4] = 0x1 | 0x2 | 0x8;
    image
}

/// The automatic layout, with the EFI partition mounted for the dump by M1's
/// command; the one on LUKS2, opened as `root`, if ENCRYPTED.
pub(crate) fn rakuos_tree(encrypted: bool) -> Tree {
    let g = guest(encrypted);
    // Its firmware, the file systems' places and what no system differs in.
    let t = kinoite_ostree();
    for d in [
        "/usr/lib/modules",
        "/boot/ostree",
        "/boot/loader.1",
        "/boot/efi/EFI",
        "/sysroot/ostree",
    ] {
        std::fs::remove_dir_all(t.p(d)).unwrap();
    }
    std::fs::remove_file(t.p("/etc/crypttab")).unwrap();

    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "10d3d7d8-b32d-40a5-bdfc-994e8b32e599",
            parts: vec![
                // (0x4: `LegacyBIOSBootable`, the installer's.)
                (ESP, g.parts[0], 2048, 73727, 0x4, "EFI-SYSTEM"),
                (LINUX, g.parts[1], 73728, 106_495, 0, "boot"),
                (LINUX, g.parts[2], 106_496, 196_574, 0, "root"),
            ],
        },
    );
    let serial = u32::from_str_radix(&g.esp.replace('-', ""), 16).unwrap();
    put(
        &mut img,
        2048,
        &fat::sample::fat32(71680, serial, "EFI-SYSTEM"),
    );
    // (No needs_recovery or orphan_present: a mounted file system's state.)
    let boot = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20 | 0x1000,
        0x2 | 0x40 | 0x80 | 0x200 | 0x2000,
        0x1 | 0x2 | 0x8 | 0x20 | 0x40 | 0x400,
        "boot",
    );
    put(&mut img, 73728, &with_uuid(boot, 1024 + 104, g.boot));
    let root = root_fs(g.root);
    let in_vda3 = if encrypted {
        luks::sample::luks2_plain(LUKS, "")
    } else {
        root.clone()
    };
    put(&mut img, 106_496, &in_vda3);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 32768, &img)
        .partition("vda", "vda3", "254:3", 3, 106_496, 90079, &img);
    if encrypted {
        t.file("/sys/block/vda/vda3/holders/dm-0", "")
            .disk("dm-0", "253:0", &root, 512)
            .file("/sys/block/dm-0/dm/name", "root\n")
            .file(
                "/sys/block/dm-0/dm/uuid",
                format!("CRYPT-LUKS2-{}-root\n", LUKS.replace('-', "")),
            )
            .file("/sys/block/dm-0/slaves/vda3", "")
            .symlink("/dev/mapper/root", "../dm-0");
    }

    // What the kernel says of the mounted root.
    let fs = format!("/sys/fs/btrfs/{}", g.root);
    for f in [
        "block_group_tree",
        "compress_zstd",
        "extended_iref",
        "free_space_tree",
        "no_holes",
        "skinny_metadata",
    ] {
        t.file(&format!("{fs}/features/{f}"), "1\n");
    }
    for p in ["data/single", "metadata/dup", "system/dup"] {
        t.dir(&format!("{fs}/allocation/{p}"));
    }
    let on = if encrypted { "dm-0" } else { "vda3" };
    t.file(&format!("{fs}/devices/{on}"), "")
        .file(&format!("{fs}/label"), "root\n");

    let deploy = "/sysroot/ostree/deploy/default/deploy";
    let fstab = format!("UUID={} /boot auto ro 0 0\n", g.boot);
    let boot_uuid = format!("set BOOT_UUID=\"{}\"\n", g.boot);
    entries(&t, &options(g));
    for serial in [0, 1] {
        t.file(&format!("{deploy}/{CSUM}.{serial}/etc/fstab"), &fstab)
            .file(&format!("{deploy}/{CSUM}.{serial}.origin"), "[origin]\ncontainer-image-reference=ostree-unverified-registry:quay.io/rakuos/rakuos-kde:latest\n")
            // The entry's 0 is the deployment .1, made second.
            .symlink(
                &format!("/sysroot/ostree/boot.0.1/default/{BOOTCSUM}/{serial}"),
                &format!("../../../deploy/default/deploy/{CSUM}.{}", 1 - serial),
            );
    }
    // (Each name and what is in it, three of them the 64-bit shim.)
    for (f, what) in [
        ("fedora/grubia32.efi", "grubia32"),
        ("fedora/grubx64.efi", "grubx64"),
        ("fedora/mmia32.efi", "mmia32"),
        ("fedora/mmx64.efi", "mmx64"),
        ("fedora/shim.efi", "shimx64"),
        ("fedora/shimia32.efi", "shimia32"),
        ("fedora/shimx64.efi", "shimx64"),
        ("BOOT/BOOTIA32.EFI", "shimia32"),
        ("BOOT/BOOTX64.EFI", "shimx64"),
        ("BOOT/fbia32.efi", "fbia32"),
        ("BOOT/fbx64.efi", "fbx64"),
    ] {
        t.file(&format!("/boot/efi/EFI/{f}"), what);
    }
    // The composefs `/`, the package layers over /usr and what they are put
    // together from, and directories of the root mounted again.
    let btrfs = format!(
        "btrfs {} rw,discard=async,space_cache=v2,subvolid=256,subvol=/@",
        g.root_on
    );
    let layers = "/sysroot/ostree/deploy/default/var/lib/rakuos/layers";
    let composefs = "ro,lowerdir+=/run/ostree/.private/cfsroot-lower,datadir+=/sysroot/ostree/repo/objects,index=off";
    let gens: String = [(68, 45, "local-rpm"), (69, 49, "user"), (70, 53, "devel"), (71, 57, "drivers")]
        .iter()
        .map(|(id, dev, n)| {
            format!("{id} 66 0:{dev} / /run/rakuos/gens/.{n}.3 ro,relatime shared:{} - overlay composefs:.{n}.3 ro,lowerdir+=/,datadir+=/sysroot{layers}/store,index=off\n", id - 49)
        })
        .collect();
    let boot0001 = format!("/sys/firmware/efi/efivars/Boot0001-{}", crate::efi::GLOBAL);
    t.file(&boot0001, unhex(&format!("07000000 {}", g.boot_entry)))
        .symlink("/boot/loader", "loader.0")
        .symlink("/sysroot/ostree/boot.0", "boot.0.1")
        .file(&format!("/boot/ostree/default-{BOOTCSUM}/vmlinuz-{KERNEL}"), vec![0u8; 19])
        .file(&format!("/boot/ostree/default-{BOOTCSUM}/initramfs-{KERNEL}.img"), vec![0u8; 24])
        .file("/boot/grub2/bootuuid.cfg", &boot_uuid)
        .file("/boot/efi/EFI/fedora/bootuuid.cfg", &boot_uuid)
        .file("/boot/efi/EFI/fedora/grub.cfg", "search --fs-uuid \"${BOOT_UUID}\" --set prefix --no-floppy\n")
        .dir("/sysroot/ostree/deploy/default/var/lib/rakuos/layers/store")
        .dir("/sysroot/ostree/deploy/default/backing")
        .file("/sysroot/ostree/repo/config", "[core]\nrepo_version=1\nmode=bare\n\n[sysroot]\nbootloader=none\nbootprefix=true\nreadonly=true\n")
        .file("/usr/lib/os-release", OS_RELEASE)
        .file("/etc/fstab", &fstab)
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition 3992572 0 100\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd0,gpt2)/boot/ostree/default-{BOOTCSUM}/vmlinuz-{KERNEL} {} bko.rollback=1\n", with_ostree(&options(g), 0)))
        .file("/proc/sys/kernel/osrelease", format!("{KERNEL}\n"))
        .file("/proc/sys/kernel/hostname", format!("{}\n", g.host))
        .dir(&format!("/usr/lib/modules/{KERNEL}/kernel"))
        .dir("/usr/lib/modules/7.3.10-rakuos.ac.1.v2.fc45.x86_64/kernel")
        .file(
            "/proc/self/mountinfo",
            format!(
                "51 1 0:41 / / ro,relatime shared:1 - overlay composefs {composefs}
48 51 0:37 /@/ostree/deploy/default/deploy/{CSUM}.1/etc /etc rw,relatime shared:2 - {btrfs}
52 51 0:37 /@ /sysroot ro,relatime shared:3 - {btrfs}
53 52 0:37 /@/ostree/deploy/default/var /sysroot/ostree/deploy/default/var rw,relatime shared:4 - {btrfs}
91 51 0:60 / /usr ro,relatime shared:5 - overlay overlay ro,lowerdir={layers}/.system.1/usr:{layers}/.local.1/usr:/run/rakuos/gens/.local-rpm.3:{layers}/.override.3/usr:/run/rakuos/gens/.user.3:/run/rakuos/gens/.devel.3:/run/rakuos/gens/.drivers.3:/run/rakuos/base-usr,index=off,xino=off
43 51 0:9 / /dev rw,nosuid shared:6 - devtmpfs devtmpfs rw,size=4096k,mode=755,inode64
66 51 0:27 / /run rw,nosuid,nodev shared:13 - tmpfs tmpfs rw,size=798700k,mode=755,inode64
{gens}72 66 0:41 /usr /run/rakuos/base-usr ro,relatime shared:23 - overlay composefs {composefs}
73 51 0:37 /@/ostree/deploy/default/var /var rw,relatime shared:101 master:4 - {btrfs}
82 51 254:2 / /boot ro,relatime shared:102 - ext4 /dev/vda2 rw
94 51 0:37 /@/ostree/deploy/default/var/lib/nix /nix rw,relatime shared:101 master:4 - {btrfs}
97 73 0:37 /@/ostree/deploy/default/var/lib/rakuos/layers /var/lib/rakuos/layers ro,relatime shared:101 master:4 - {btrfs}
{ESP_MOUNT}"
            ),
        );
    t
}

/// What the tools answer; `btrfs subvolume list` asked at /sysroot, which is
/// `@`, shows each path from the top level.
pub(crate) fn rakuos_runner() -> FakeRunner {
    kinoite_runner()
        .with("btrfs subvolume list -a -p -u -q /sysroot", "ID 256 gen 423 parent 5 top level 5 parent_uuid -                                    uuid 837aaa9d-5c4e-4942-8e4e-fef2b9594b43 path <FS_TREE>/@\nID 257 gen 9 parent 5 top level 5 parent_uuid -                                    uuid d85186df-cc0a-324b-8727-05fde31bb8b1 path <FS_TREE>/@home\nID 258 gen 9 parent 5 top level 5 parent_uuid -                                    uuid d45a178f-8bb2-a94e-9f13-4e8c7a05ff34 path <FS_TREE>/@snapshots\n")
        .with(
            "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
            "dracut\t111-5.fc45\tx86_64\ngrub2-tools\t2.12-84.fc45\tx86_64\ngrub2-efi-x64\t2.12-84.fc45\tx86_64\nostree\t2026.4-100.rakuos.fc45\tx86_64\nshim-x64\t16.1-7\tx86_64\nbootupd\t0.4.1-1.fc45\tx86_64\nefibootmgr\t18-13.fc45\tx86_64\nbtrfs-progs\t7.1-1.fc45\tx86_64\n",
        )
        .with(
            "bootc status --json",
            r#"{"apiVersion": "org.containers.bootc/v1", "kind": "BootcHost", "status": {"staged": null, "booted": {"image": {"image": {"image": "quay.io/rakuos/rakuos-kde:latest", "transport": "registry"}, "version": "latest.20261223", "imageDigest": "sha256:f3ccbbf0b88ae2dfc06b740c22d40042633bcd4f17fa909b85d74efeca134a1d"}, "ostree": {"checksum": "13f1519abab6ee88be329f442d64aeff1b139a0a98c071df6fd2ae1c8138a776", "stateroot": "default", "deploySerial": 1}, "composefs": null}}}"#,
        )
}

/// The dump of `rakuos_tree`.
pub(crate) fn rakuos_dump(encrypted: bool) -> Value {
    run(&rakuos_tree(encrypted), true, rakuos_runner())
}

/// `bko-holt dump` of T, with the refusals that stop it.
fn dumped(t: &Tree) -> Result<Value, String> {
    crate::dump(&Sys::new(t.root(), Box::new(rakuos_runner()), true))
}

/// What `rakuos::refusals` says of V.
fn said(v: &Value) -> Vec<String> {
    let all = crate::rakuos::refusals(v).into_iter();
    all.map(|r| r.text).collect()
}

/// What it says of V with the value at PATH set to X.
fn said_with(v: &Value, path: &[&str], x: impl Into<Value>) -> Vec<String> {
    let mut v = v.clone();
    set_in(&mut v, path, x.into());
    said(&v)
}

fn json(text: &str) -> Value {
    crate::json::parse(text).unwrap()
}

/// V with what TEXT holds added to the list at PATH.
fn with_one_more(v: &Value, path: &[&str], text: &str) -> Value {
    let mut list = arr(v, path).clone();
    list.push(json(text));
    let mut v = v.clone();
    set_in(&mut v, path, list.into());
    v
}

const M3: &str = "RakuOS: only the layout of the installer's automatic partitioning is restored so far (an EFI partition, /boot, and a btrfs root in subvolume @), and here ";
const M4_END: &str = ". The restored system starts from its boot entries, so bko-holt load refuses this layout; correct or remove that entry, then dump and back up again";

/// Both guests, dumped: what `lsblk`, `blkid` and `findmnt` showed there.
#[test]
fn rakuos_installs() {
    for (encrypted, root, root_uuid, boot_uuid, esp) in [
        (
            false,
            "vda3",
            "25cbf270-c31a-4e59-bde5-59e2d997537a",
            "41bca681-580b-488e-97b8-635c8f938818",
            "9A6E-A887",
        ),
        (
            true,
            "dm-0",
            "f7bc8c2a-3658-4223-b63f-48fabe8328d1",
            "7772c3e5-c75b-42aa-a069-291fbbd1b25b",
            "D5BE-5770",
        ),
    ] {
        let t = rakuos_tree(encrypted);
        let v = dumped(&t).unwrap();
        assert_eq!(said(&v), Vec::<String>::new());
        let mut v = run(&t, true, rakuos_runner());
        // None for the package layers' overlays, nor for the directories
        // mounted again (A7).  This one is the sample's, on which what
        // these two hold can't be measured; on the guests it is nothing,
        // and they are said nothing of (A15).
        let warnings = arr(&v, &["warnings"]);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0]
                .as_str()
                .unwrap()
                .contains(": its subvolumes @home, @snapshots were mounted nowhere: ")
        );
        for i in ["1", "2"] {
            set_in(
                &mut v,
                &["storage", "btrfs", "0", "subvolumes", i, "space"],
                json(r#"{"has_files": false}"#),
            );
        }
        assert_eq!(crate::covered::subvolume_warnings(&v), Vec::<String>::new());
        assert_eq!(refusals(&v), []);
        assert_eq!(s(&v, &["os", "id"]), "rakuos");

        let st = v.get("storage").unwrap();
        let fstab: Vec<String> = arr(st, &["fstab"]).iter().map(Value::compact).collect();
        assert_eq!(
            fstab,
            [
                format!(
                    r#"{{"spec":"UUID={boot_uuid}","file":"/boot","type":"auto","options":"ro","freq":0,"passno":0,"resolves_to":"vda2"}}"#
                ),
                format!(
                    r#"{{"spec":"UUID={root_uuid}","file":"/","type":"btrfs","options":"subvol=/@","freq":0,"passno":0,"resolves_to":"{root}","derived":"mounted at /sysroot"}}"#
                ),
                format!(
                    r#"{{"spec":"UUID={esp}","file":"/boot/efi","type":"vfat","options":"umask=0077","freq":0,"passno":0,"resolves_to":"vda1","derived":"mounted at /boot/efi"}}"#
                ),
            ]
        );
        assert_eq!(s(st, &["physical_root"]), "/sysroot");
        let sources: Vec<(&str, &str, &str, Option<&str>)> = arr(st, &["backup_sources"])
            .iter()
            .map(|x| {
                let of = |k: &str| s(x, &[k]);
                (of("path"), of("from"), of("device"), x.get_str("subvol"))
            })
            .collect();
        assert_eq!(
            sources,
            [
                ("/", "/sysroot", root, Some("/@")),
                ("/boot", "/boot", "vda2", None),
                ("/boot/efi", "/boot/efi", "vda1", None)
            ]
        );
        let uuid = |d: &str| {
            s(
                crate::load::layout::device_in(&v, d).unwrap(),
                &["content", "uuid"],
            )
        };
        assert_eq!(
            [uuid("vda1"), uuid("vda2"), uuid(root)],
            [esp, boot_uuid, root_uuid]
        );
        if encrypted {
            assert_eq!(uuid("vda3"), "bbac1853-72ae-4634-bc87-8c8bc6a5b093");
        }
        let features = arr(st, &["btrfs", "0", "features"]);
        for f in ["compress_zstd", "block_group_tree"] {
            assert!(features.contains(&f.into()), "{features:?}");
        }
        assert_eq!(
            v.at(&["boot", "rakuos"]).unwrap().compact(),
            format!(r#"{{"boot_uuid":"{boot_uuid}","fsverity":null}}"#)
        );
        // Redacted for a bug report, it is still one that load restores.
        assert_eq!(said(&crate::redact::redact(&v).0), Vec::<String>::new());
    }
}

/// A dump by a user who isn't root can't read the EFI partition, which M1's
/// command mounts for root alone: that is the reason given, not that it is
/// the wrong one (R4).
#[test]
fn only_root_can_dump() {
    let root = "RakuOS: only root can read the EFI partition and the disks, by which bko-holt tells whether this system can be restored: run bko-holt dump as root";
    let t = rakuos_tree(true);
    std::fs::remove_dir_all(t.p("/boot/efi/EFI")).unwrap();
    let dump = || crate::dump(&Sys::new(t.root(), Box::new(rakuos_runner()), false));
    assert_eq!(dump().unwrap_err(), root);
    // Nor is mounting it, which M1 asks for, enough.
    edit(&t, "/proc/self/mountinfo", |m| m.replace(ESP_MOUNT, ""));
    assert_eq!(dump().unwrap_err(), root);
    // load says so of such a dump too.
    let mut v = rakuos_dump(true);
    set_in(&mut v, &["privileged"], false.into());
    assert_eq!(said(&v), [root]);
}

/// Only this system, running, gets the lines: Fedora with the same files
/// has none, and load refuses that one as before.
#[test]
fn no_line_for_another_system() {
    let t = rakuos_tree(false);
    t.file("/usr/lib/os-release", crate::osrel::tests::KINOITE45);
    let v = run(&t, true, rakuos_runner());
    assert_eq!(arr(&v, &["storage", "fstab"]).len(), 1);
    assert!(v.at(&["boot", "rakuos"]).is_none());
    assert!(v.at(&["storage", "physical_root"]).unwrap().is_null());
    assert!(
        refusals(&v)[0]
            .0
            .starts_with("ostree: /etc/fstab has no `/`")
    );
    assert_eq!(said(&v), Vec::<String>::new());
    // Nor one that `source open` opened, whose /sysroot isn't its root.
    let t = rakuos_tree(false);
    let of = |source: Option<SourceChroot>| {
        let sys = Sys::new(t.root(), Box::new(rakuos_runner()), true).with_source(source);
        let os = crate::osrel::parse(OS_RELEASE);
        let mounts = crate::mounts::parse_mountinfo(&sys.read("/proc/self/mountinfo").unwrap());
        let lines =
            crate::rakuos::derive(&sys, Some(&os), &mounts, &[], &|_| Some("1".to_string()));
        lines.len()
    };
    assert_eq!(of(None), 2);
    assert_eq!(of(Some(SourceChroot::default())), 0);
    // Nor without an fstab that could be read.
    let t = rakuos_tree(false);
    std::fs::remove_file(t.p("/etc/fstab")).unwrap();
    let v = run(&t, true, rakuos_runner());
    assert!(v.at(&["storage", "fstab"]).unwrap().is_null());
    assert_eq!(said(&v), [format!("{M3}fstab couldn't be read")]);
    // And a dump that isn't of a running one is refused.
    assert_eq!(
        said(&json(r#"{"os": {"id": "rakuos"}, "boot": {}}"#)),
        [format!("{M3}the dump isn't of a running ostree system")]
    );
}

/// The system's own line for the EFI partition is used.
#[test]
fn the_users_line_for_the_efi_partition() {
    let t = rakuos_tree(false);
    edit(&t, "/etc/fstab", |f| {
        f + "UUID=9A6E-A887 /boot/efi vfat noauto,umask=0077 0 0\n"
    });
    let v = dumped(&t).unwrap();
    let lines = arr(&v, &["storage", "fstab"]);
    assert_eq!(lines.len(), 3);
    assert!(lines[1].get("derived").is_none());
    assert_eq!(s(&lines[2], &["file"]), "/");
    assert_eq!(s(&lines[2], &["derived"]), "mounted at /sysroot");
    assert_eq!(said(&v), Vec::<String>::new());
}

/// M1 and M2 stop the dump.
#[test]
fn the_efi_partition_must_be_mounted() {
    let t = rakuos_tree(false);
    edit(&t, "/proc/self/mountinfo", |m| m.replace(ESP_MOUNT, ""));
    assert_eq!(
        dumped(&t).unwrap_err(),
        "RakuOS never mounts its EFI partition, which holds the boot loader, so a backup would lack it. Mount it and dump again: mount -o ro,umask=0077 /dev/vda1 /boot/efi. Leave it mounted until the backup is done, then unmount it"
    );
    let wrong = |why: &str| {
        format!(
            "RakuOS: /dev/vda1, mounted at /boot/efi, isn't the EFI partition RakuOS starts from: {why}. Unmount it, mount the right one there, and dump again"
        )
    };
    // A Windows one, say.
    let t = rakuos_tree(false);
    std::fs::rename(t.p("/boot/efi/EFI/fedora"), t.p("/boot/efi/EFI/Microsoft")).unwrap();
    assert_eq!(
        dumped(&t).unwrap_err(),
        wrong("it has no EFI/fedora/shim*.efi")
    );
    // An older install's.
    let t = rakuos_tree(false);
    let old = "aaaa1213-1415-1617-1819-1a1b1c1d1e1f";
    t.file(
        "/boot/efi/EFI/fedora/bootuuid.cfg",
        format!("set BOOT_UUID=\"{old}\"\n"),
    );
    assert_eq!(
        dumped(&t).unwrap_err(),
        wrong(&format!(
            "its EFI/fedora/bootuuid.cfg names the file system {old}, and /boot is {BOOT}"
        ))
    );
    std::fs::remove_file(t.p("/boot/efi/EFI/fedora/bootuuid.cfg")).unwrap();
    assert!(
        dumped(&t)
            .unwrap_err()
            .contains("names the file system (none), and /boot is")
    );

    let v = rakuos_dump(false);
    let mounts = arr(&v, &["storage", "mounts"]);
    let at = mounts
        .iter()
        .position(|m| s(m, &["target"]) == "/boot/efi")
        .unwrap()
        .to_string();
    assert_eq!(
        said_with(&v, &["storage", "mounts", &at, "fstype"], "ext4")[0],
        wrong("it is ext4, not vfat")
    );
    assert_eq!(
        said_with(
            &v,
            &["storage", "disks", "0", "partitions", "0", "type"],
            LINUX
        )[0],
        wrong("its partition isn't of the EFI type")
    );
}

/// A disk of its own, `vdb`, with one partition.
fn second_disk(t: &Tree, ty: &str, image: &[u8]) {
    let mut img = vec![0u8; 40 * MIB];
    let id = "77770000-0000-4000-8000-000000000001";
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "77770000-0000-4000-8000-000000000000",
            parts: vec![(ty, id, 2048, 79871, 0, "")],
        },
    );
    put(&mut img, 2048, image);
    t.disk("vdb", "254:16", &img, 512)
        .partition("vdb", "vdb1", "254:17", 1, 2048, 77824, &img);
}

/// `dump --only-disk vda` of T.
fn only_vda(t: &Tree) -> Value {
    let sys = Sys::new(t.root(), Box::new(rakuos_runner()), true);
    crate::dump_only(&sys, &["vda".to_string()]).unwrap()
}

/// An EFI partition that no backup has would come back empty.
#[test]
fn another_efi_partition() {
    let t = rakuos_tree(false);
    second_disk(&t, ESP, &fat::sample::fat32(77824, 0x7777_0001, ""));
    let v = dumped(&t).unwrap();
    let want = format!(
        "{M3}vdb1 on another disk is an EFI partition too, which no backup has: dump again with --only-disk vda"
    );
    assert_eq!(said(&v), [want.clone()]);
    assert_eq!(refusals(&v).iter().filter(|r| r.0 == want).count(), 1);
    assert_eq!(said(&only_vda(&t)), Vec::<String>::new());
    // load has no such way out.
    let l = Layout::from_json(v.clone()).unwrap();
    let no = l.leave_out_disks(&["vdb".to_string()]).problems;
    assert!(
        no[0].starts_with("--leave-out-disk vdb: only SteamOS's backup"),
        "{no:?}"
    );

    // It, mounted in the other's place.
    edit(&t, "/proc/self/mountinfo", |m| {
        m.replace("254:1 / /boot/efi", "254:17 / /boot/efi")
            .replace("vfat /dev/vda1", "vfat /dev/vdb1")
    });
    assert!(
        dumped(&t)
            .unwrap_err()
            .starts_with("RakuOS: /dev/vdb1, mounted at /boot/efi, isn't the EFI partition RakuOS starts from: it isn't on the disk that holds /boot. ")
    );

    // Two on /boot's disk, one mounted and none; and no EFI partition.
    let v = rakuos_dump(false);
    let parts = ["storage", "disks", "0", "partitions"];
    let two = with_one_more(
        &v,
        &parts,
        &format!(r#"{{"name": "vda4", "type": "{ESP}"}}"#),
    );
    let more = |x: &str| {
        format!("{M3}/boot's disk has more than one EFI partition, and no backup has {x}")
    };
    assert_eq!(said(&two), [more("vda4")]);
    let mut unmounted = two.clone();
    let mut mounts = arr(&v, &["storage", "mounts"]).clone();
    mounts.retain(|m| s(m, &["target"]) != "/boot/efi");
    set_in(&mut unmounted, &["storage", "mounts"], mounts.into());
    assert_eq!(said(&unmounted), [more("vda1 and vda4")]);
    set_in(&mut unmounted, &parts, arr(&v, &parts)[1..].to_vec().into());
    assert_eq!(
        said(&unmounted),
        [format!("{M3}/boot's disk has no EFI partition")]
    );
}

/// Each of M3's other reasons.
#[test]
fn another_layout() {
    let v = rakuos_dump(false);
    let m3 = |why: &str| vec![format!("{M3}{why}")];
    let bios = said_with(&v, &["firmware", "mode"], "bios");
    assert_eq!(bios, m3("it started by BIOS"));
    let line = |k: &'static str, x: &str| said_with(&v, &["storage", "fstab", "1", k], x);
    assert_eq!(line("type", "ext4"), m3("the root is ext4"));
    assert_eq!(line("options", "subvol=@"), Vec::<String>::new());
    assert_eq!(
        line("options", "subvol=/root")[0],
        m3("the root is in subvolume root")[0]
    );
    assert_eq!(
        line("options", "defaults")[0],
        m3("the root is the top level of its btrfs")[0]
    );
    let part = ["storage", "disks", "0", "partitions"];
    let set = |rest: &[&str], x: Value| said_with(&v, &[&part[..], rest].concat(), x);
    assert_eq!(
        set(&["2", "content", "num_devices"], 2u64.into()),
        m3("the root is a btrfs of several devices")
    );
    assert_eq!(
        set(&["1", "content", "type"], "xfs".into()),
        m3("/boot is xfs, not ext4")
    );

    // The lines of fstab and what is mounted.
    let mut no_boot = arr(&v, &["storage", "fstab"]).clone();
    no_boot.remove(0);
    assert_eq!(
        said_with(&v, &["storage", "fstab"], no_boot),
        m3("fstab has no line for /boot")
    );
    let again = arr(&v, &["storage", "fstab"])[0].compact();
    assert_eq!(
        said(&with_one_more(&v, &["storage", "fstab"], &again)),
        m3("fstab has 2 lines for /boot")
    );
    let mut sources = arr(&v, &["storage", "backup_sources"]).clone();
    sources.remove(2);
    assert_eq!(
        said_with(&v, &["storage", "backup_sources"], sources),
        m3("/boot/efi isn't in storage.backup_sources")
    );
    assert_eq!(
        said_with(&v, &["storage", "fstab", "2", "resolves_to"], "vda9"),
        m3("vda1 is mounted at /boot/efi, and fstab's line names vda9")
    );

    // A root on LVM, or on another disk than /boot.
    let mut lvm = with_one_more(
        &v,
        &["storage", "dm_devices"],
        r#"{"name": "dm-1", "slaves": ["vda3"], "dm": {"target": "lvm"}, "content": {"type": "btrfs"}}"#,
    );
    for (list, i) in [("fstab", "1"), ("backup_sources", "0")] {
        let k = if list == "fstab" {
            "resolves_to"
        } else {
            "device"
        };
        set_in(&mut lvm, &["storage", list, i, k], "dm-1".into());
    }
    assert_eq!(said(&lvm), m3("the root is on LVM"));
    let mut far = with_one_more(
        &v,
        &["storage", "disks"],
        r#"{"name": "vdb", "partitions": [{"name": "vdb1", "content": {"type": "btrfs"}}]}"#,
    );
    set_in(
        &mut far,
        &["storage", "fstab", "1", "resolves_to"],
        "vdb1".into(),
    );
    set_in(
        &mut far,
        &["storage", "backup_sources", "0", "device"],
        "vdb1".into(),
    );
    assert_eq!(
        said(&far),
        m3("the root isn't on a partition, encrypted by LUKS or not, of /boot's disk")
    );

    // Several are said at once.
    let mut both = far.clone();
    set_in(&mut both, &["firmware", "mode"], "bios".into());
    assert_eq!(
        said(&both),
        m3(
            "it started by BIOS; the root isn't on a partition, encrypted by LUKS or not, of /boot's disk"
        )
    );
}

/// An older install: Anaconda's fstab, which has its own `/`.
#[test]
fn anacondas_fstab() {
    let t = kinoite_ostree();
    // (Without the label `fedora`, as in `rakuos_tree`.)
    let image = btrfs::sample::image("", 0x1 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200);
    t.file("/dev/vda3", image)
        .file("/usr/lib/os-release", OS_RELEASE);
    let v = run(&t, true, kinoite_runner());
    let lines = arr(&v, &["storage", "fstab"]);
    assert!(lines.len() == 5 && lines.iter().all(|l| l.get("derived").is_none()));
    let want =
        format!("{M3}fstab has a line for / (an older install, made with Anaconda, has one)");
    assert_eq!(said(&v), [want.clone()]);
    assert_eq!(refusals(&v), [(want, None)]);
}

/// Another file system: a /var/home of its own, and a data disk, by hand and
/// in fstab.
#[test]
fn another_file_system() {
    const HOME: &str =
        "126 73 0:37 /@home /var/home rw - btrfs /dev/vda3 rw,subvolid=257,subvol=/@home\n";
    let t = rakuos_tree(false);
    edit(&t, "/proc/self/mountinfo", |m| m + HOME);
    let home = format!("{M3}there is another file system, at /var/home (vda3)");
    assert_eq!(said(&dumped(&t).unwrap()), [home.clone()]);
    edit(&t, "/etc/fstab", |f| {
        format!("{f}UUID={ROOT} /var/home btrfs subvol=@home 0 0\n")
    });
    assert_eq!(said(&dumped(&t).unwrap()), [home]);

    let t = rakuos_tree(false);
    let mut data = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "data");
    data[1024 + 104] = 0xda;
    second_disk(&t, LINUX, &data);
    let on = |at: &str| {
        format!(
            "{M3}there is another file system, at {at} (vdb1): unmount {at} and take its line out of fstab, or leave its disk out with --only-disk"
        )
    };
    let line = "UUID=da111213-1415-1617-1819-1a1b1c1d1e1f /srv/data ext4 noauto 0 0\n";
    edit(&t, "/etc/fstab", |f| f + line);
    assert_eq!(said(&dumped(&t).unwrap()), [on("/srv/data")]);
    edit(&t, "/etc/fstab", |f| f.replace(line, ""));
    edit(&t, "/proc/self/mountinfo", |m| {
        m + "127 73 254:17 / /run/media/me/data rw - ext4 /dev/vdb1 rw\n"
    });
    let v = dumped(&t).unwrap();
    assert_eq!(said(&v), [on("/run/media/me/data")]);
    assert!(refusals(&v).contains(&(on("/run/media/me/data"), None)));
    assert_eq!(said(&only_vda(&t)), Vec::<String>::new());
    // Swap is none, nor is one that isn't on a disk of the dump.
    let v = rakuos_dump(false);
    for ok in [
        r#"{"file": "none", "type": "swap", "options": "defaults", "resolves_to": "vda3"}"#,
        r#"{"file": "/mnt/nas", "type": "nfs", "options": "defaults", "resolves_to": null}"#,
    ] {
        assert_eq!(
            said(&with_one_more(&v, &["storage", "fstab"], ok)),
            Vec::<String>::new()
        );
    }
}

/// What load refuses, dump warns of: LVM and a locked LUKS container on
/// another disk, and lines of crypttab.
#[test]
fn another_disk_and_crypttab() {
    let warned = |t: &Tree, want: &[String]| {
        let v = dumped(t).unwrap();
        assert_eq!(said(&v), want);
        let r = refusals(&v);
        let p = planned(&v, &[]).problems;
        for w in want {
            assert!(r.contains(&(w.clone(), None)), "{w}: {r:?}");
            assert!(p.contains(w), "{w}: {p:?}");
        }
    };
    let way_out = "leave its disk out with --only-disk";
    let t = rakuos_tree(false);
    second_disk(&t, LINUX, &lvm::sample::pv(512, 1 << 20));
    warned(&t, &[format!("{M3}LVM is on vdb1: {way_out}")]);
    assert_eq!(said(&only_vda(&t)), Vec::<String>::new());
    let t = rakuos_tree(false);
    second_disk(&t, LINUX, &luks::sample::luks2_plain(LUKS, ""));
    warned(
        &t,
        &[format!(
            "RakuOS: the encrypted disk /dev/vdb1 isn't the root's, and no other is restored: {way_out}"
        )],
    );
    assert_eq!(said(&only_vda(&t)), Vec::<String>::new());

    let t = rakuos_tree(false);
    let end = "Take its line out of /etc/crypttab, then dump and back up again";
    let key = |name: &str, file: &str| {
        format!(
            "ostree: crypttab's {name} opens with the key file {file:?}; on ostree only a passphrase (key field none) is restored: the boot stage adds no keyslot for a key file, which is in a deployment's etc, not at its path in the restored tree. {end}"
        )
    };
    t.file(
        "/etc/crypttab",
        format!("backup UUID={LUKS} /etc/keys/backup.key noauto\nswap UUID={LUKS} /dev/urandom swap\nlater UUID={LUKS} none tpm2-device=auto\n"),
    );
    warned(
        &t,
        &[
            key("backup", "/etc/keys/backup.key"),
            key("swap", "/dev/urandom"),
            format!(
                "ostree: crypttab's later has tpm2-device=auto; a token's unlocking on ostree is untested. {end}"
            ),
        ],
    );
    // One that a passphrase opens is none, nor a sign of an encrypted root.
    t.file("/etc/crypttab", format!("backup UUID={LUKS} none noauto\n"));
    warned(&t, &[]);
    let b = planned(&dumped(&t).unwrap(), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        !b.notes.iter().any(|n| n.starts_with("RakuOS with LUKS: ")),
        "{:?}",
        b.notes
    );
}

/// M4: each entry must start the root that is mounted.
#[test]
fn boot_entries() {
    let t = rakuos_tree(false);
    let of = |options: &str| {
        entries(&t, options);
        said(&dumped(&t).unwrap())
    };
    let good = format!("root=UUID={ROOT} rootflags=subvol=@ rw {DISCARD}");
    assert_eq!(of(&good), Vec::<String>::new());
    let m4 =
        |why: &str| [1, 2].map(|n| format!("RakuOS: the boot entry ostree-{n}.conf {why}{M4_END}"));
    assert_eq!(of("rootflags=subvol=@ rw"), m4("has no root="));
    assert_eq!(of(&format!("root=UUID={ROOT} rw")), m4("has no rootflags="));
    assert_eq!(
        of(&format!("{good} root=/dev/vda9")),
        m4("has root= 2 times")
    );
    assert_eq!(
        of("root=UUID=0000 rootflags=subvol=@"),
        m4(&format!("has root=UUID=0000, and the root is UUID={ROOT}"))
    );
    assert_eq!(
        of(&format!(
            "root=UUID={ROOT} rootflags=subvol=@old,compress=zstd:1"
        )),
        m4("has rootflags=subvol=@old,compress=zstd:1, and the root is in subvolume @")
    );
    assert_eq!(
        of(&format!("root=UUID={ROOT} rootflags=compress=zstd:1")),
        m4("has rootflags=compress=zstd:1, and the root is in subvolume @")
    );
    // One without ostree= is no deployment's.
    entries(&t, &good);
    t.file(
        "/boot/loader.0/entries/rescue.conf",
        "title Rescue\noptions root=/dev/vda9\n",
    );
    assert_eq!(said(&dumped(&t).unwrap()), Vec::<String>::new());
    // One that can't be read (a directory in its place) might not.
    t.dir("/boot/loader.0/entries/ostree-0.conf");
    assert_eq!(
        said(&dumped(&t).unwrap()),
        [format!(
            "RakuOS: the boot entry ostree-0.conf couldn't be read{M4_END}"
        )]
    );
    std::fs::remove_dir(t.p("/boot/loader.0/entries/ostree-0.conf")).unwrap();
    // The running deployment has one.
    let none = "RakuOS: no boot entry in /boot/loader/entries starts the deployment that is running. The restored system starts from its boot entries, so bko-holt load refuses this layout; correct them, then dump and back up again";
    std::fs::remove_file(t.p("/boot/loader.0/entries/ostree-2.conf")).unwrap();
    assert_eq!(said(&dumped(&t).unwrap()), [none]);
    std::fs::remove_dir_all(t.p("/boot/loader.0")).unwrap();
    let v = dumped(&t).unwrap();
    assert_eq!(said(&v), [none]);
    assert!(refusals(&v).contains(&(none.to_string(), None)));
}

/// M5: what opens the container.
#[test]
fn encrypted_by_more_than_a_passphrase() {
    let v = rakuos_dump(true);
    let m5 = |why: &str| {
        format!(
            "RakuOS: the encrypted disk /dev/vda3 {why}. Only a LUKS2 disk opened by a passphrase alone is restored"
        )
    };
    let content = ["storage", "disks", "0", "partitions", "2", "content"];
    let with = |k: &str, x: Value| said_with(&v, &[&content[..], &[k]].concat(), x);
    let tpm = r#"{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}"#;
    let todo = ". Check that a passphrase opens it (cryptsetup open --test-passphrase --disable-external-tokens /dev/vda3), remove the TPM's key (systemd-cryptenroll --wipe-slot=tpm2 /dev/vda3), then dump and back up again";
    let by_tpm = m5("has a key in the computer's TPM (systemd-tpm2)") + todo;
    assert_eq!(with("tokens", json(&format!("[{tpm}]"))), [by_tpm.clone()]);
    assert_eq!(
        with("tokens", json(&format!("[{tpm}, {tpm}]"))),
        [by_tpm.clone()]
    );
    assert_eq!(
        with("tokens", json(r#"[{"id": "0", "type": "systemd-fido2"}]"#)),
        [m5("has a token (systemd-fido2)")]
    );
    assert_eq!(with("version", "1".into()), [m5("isn't LUKS2")]);
    let unread = m5("has a header that couldn't be read whole, so what opens it isn't known");
    assert_eq!(with("json_error", "bad at 3".into()), [unread.clone()]);
    assert_eq!(with("tokens", Value::Null), [unread]);
    assert_eq!(
        with(
            "key_files",
            json(r#"[{"key_file": "/etc/key", "slot": 1}]"#)
        ),
        [m5("is opened by the key file /etc/key too")]
    );
    let second = with_one_more(
        &v,
        &["storage", "disks"],
        r#"{"name": "vdb", "path": "/dev/vdb", "content": {"type": "crypto_LUKS", "version": "2", "tokens": []}}"#,
    );
    let not_the_roots = "isn't the root's, and no other is restored";
    assert_eq!(
        said(&second),
        [format!(
            "RakuOS: the encrypted disk /dev/vdb {not_the_roots}: leave its disk out with --only-disk"
        )]
    );
    // No way out for one on the root's disk.
    let beside = with_one_more(
        &v,
        &["storage", "disks", "0", "partitions"],
        r#"{"name": "vda4", "path": "/dev/vda4", "content": {"type": "crypto_LUKS", "version": "2", "tokens": []}}"#,
    );
    assert_eq!(
        said(&beside),
        [format!(
            "RakuOS: the encrypted disk /dev/vda4 {not_the_roots}"
        )]
    );

    // From a real header with a TPM's token, by dump.
    let t = rakuos_tree(true);
    t.file("/dev/vda3", luks::sample::luks2(LUKS, ""));
    let v = dumped(&t).unwrap();
    assert_eq!(said(&v), [by_tpm.clone()]);
    assert!(refusals(&v).contains(&(by_tpm, None)));
}

/// M6, and an encrypted root that an entry doesn't open (M4).
#[test]
fn luks_words() {
    let t = rakuos_tree(true);
    let root = format!("root=UUID={} rootflags=subvol=/@ rw", ENCRYPTED.root);
    let of = |t: &Tree, words: &str| {
        entries(t, &format!("{root} {words}"));
        said(&dumped(t).unwrap())
    };
    let m6 = |w: &str| {
        [1, 2].map(|n| {
            format!("RakuOS: the boot entry ostree-{n}.conf has {w}, which isn't restored: only a passphrase is")
        })
    };
    assert_eq!(
        of(&t, &format!("rd.luks.name={LUKS}=root")),
        Vec::<String>::new()
    );
    let missing =
        format!("has no rd.luks.name={LUKS}=root, which opens the encrypted disk{M4_END}");
    assert_eq!(
        of(&t, DISCARD),
        [1, 2].map(|n| format!("RakuOS: the boot entry ostree-{n}.conf {missing}"))
    );
    for bad in [
        format!("rd.luks.options={LUKS}=discard,tpm2-device=auto"),
        "rd.luks.options=tpm2-device=auto".into(),
        format!("rd.luks.key={LUKS}=/key"),
        format!("rd.luks.uuid={LUKS}"),
        format!("rd.luks.name={LUKS}=other"),
        "rd.luks.name=0000=root".into(),
        format!("luks.name={LUKS}=root"),
        "rd.luks.crypttab=no".into(),
    ] {
        assert_eq!(of(&t, &format!("{LUKS_WORDS}{DISCARD} {bad}")), m6(&bad));
    }
    // Not encrypted, only the word that every install has.
    let t = rakuos_tree(false);
    let root = format!("root=UUID={ROOT} rootflags=subvol=/@ rw");
    let of = |t: &Tree, words: &str| {
        entries(t, &format!("{root} {words}"));
        said(&dumped(t).unwrap())
    };
    assert_eq!(of(&t, DISCARD), Vec::<String>::new());
    let name = format!("rd.luks.name={LUKS}=root");
    assert_eq!(of(&t, &name), m6(&name));
}

/// M7: each setting that asks for fs-verity.
#[test]
fn fsverity() {
    let t = rakuos_tree(false);
    let config = std::fs::read_to_string(t.p("/sysroot/ostree/repo/config")).unwrap();
    let m7 = |file: &str, word: &str| {
        vec![format!(
            "RakuOS: {file} asks for fs-verity ({word}), which a backup doesn't keep, so the restored system wouldn't start"
        )]
    };
    let repo = "/sysroot/ostree/repo/config";
    for (set, word) in [
        ("[ex-integrity]\nfsverity=no\n", None),
        ("[ex-integrity]\nfsverity=maybe\n", None),
        (
            "[ex-integrity]\nfsverity=yes\n",
            Some("[ex-integrity] fsverity=yes"),
        ),
        (
            "[ex-integrity]\nfsverity=true\n",
            Some("[ex-integrity] fsverity=true"),
        ),
        (
            "[ex-fsverity]\nrequired=true\n",
            Some("[ex-fsverity] required=true"),
        ),
    ] {
        t.file(repo, format!("{config}\n{set}"));
        let want = word.map_or_else(Vec::new, |w| m7(repo, w));
        assert_eq!(said(&dumped(&t).unwrap()), want, "{set}");
    }
    t.file(repo, config);
    for x in ["verity", "signed"] {
        t.file(
            "/etc/ostree/prepare-root.conf",
            format!("[composefs]\nenabled = {x}\n"),
        );
        let v = dumped(&t).unwrap();
        let want = m7(
            "/etc/ostree/prepare-root.conf",
            &format!("[composefs] enabled={x}"),
        );
        assert_eq!(said(&v), want);
        assert!(refusals(&v).contains(&(want[0].clone(), None)));
        // The same on an entry's command line, which wins over the file.
        std::fs::remove_file(t.p("/etc/ostree/prepare-root.conf")).unwrap();
        let root = format!("root=UUID={ROOT} rootflags=subvol=/@ rw {DISCARD}");
        let word = format!("ostree.prepare-root.composefs={x}");
        entries(&t, &format!("{root} {word}"));
        let want = [1, 2].map(|n| m7(&format!("ostree-{n}.conf"), &word));
        assert_eq!(said(&dumped(&t).unwrap()), want.concat());
        entries(&t, &format!("{root} ostree.prepare-root.composefs=0"));
        assert_eq!(said(&dumped(&t).unwrap()), Vec::<String>::new());
    }
    // One that couldn't be read (a directory in its place), or isn't there.
    let unread = |file: &str| {
        format!(
            "RakuOS: {file} couldn't be read, so whether it asks for fs-verity, which a backup doesn't keep, isn't known: if it does, the restored system wouldn't start"
        )
    };
    let prepare = "/etc/ostree/prepare-root.conf";
    t.dir(prepare);
    std::fs::remove_file(t.p(repo)).unwrap();
    assert_eq!(said(&dumped(&t).unwrap()), [unread(prepare), unread(repo)]);
    t.dir(repo);
    assert_eq!(said(&dumped(&t).unwrap()), [unread(prepare), unread(repo)]);
}

/// The row: 45 of every edition; not 44, nor by its likeness to Fedora.
#[test]
fn supported_release() {
    use crate::osrel::{SUPPORTED, check_supported, parse};
    assert!(
        SUPPORTED
            .iter()
            .any(|r| (r.0, r.1, r.2) == ("rakuos", "45", "RakuOS 45"))
    );
    let ok = |t: &str| check_supported(Some(&parse(t))).is_ok();
    assert!(ok(OS_RELEASE));
    assert!(ok(
        &OS_RELEASE.replace("VARIANT_ID=kde", "VARIANT_ID=niri-staging")
    ));
    for v in ["44", "46"] {
        assert!(!ok(
            &OS_RELEASE.replace("VERSION_ID=45", &format!("VERSION_ID={v}"))
        ));
    }
}

/// load's plan of V, `rakuos_dump`'s, onto a blank vdb.
fn planned(v: &Value, args: &[&str]) -> Built {
    let map = Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Mapping::default()
    };
    let l = Layout::from_json(v.clone()).unwrap();
    commands::build(&l, &opts(args), &map)
}

fn opts(args: &[&str]) -> Options {
    let a: Vec<String> = ["l.json"]
        .iter()
        .chain(args)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        panic!("{args:?}")
    };
    o
}

/// The installer's layout, planned: the root and the EFI partition mounted
/// by dump's lines, nothing regenerated, and the notes.
#[test]
fn plans() {
    for encrypted in [false, true] {
        let g = guest(encrypted);
        let mut v = rakuos_dump(encrypted);
        let b = planned(&v, &["--repo", "/r"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let made = plan_text_of(b.stage(Stage::Partition));
        for (n, part, name) in [
            (1, 0, "EFI-SYSTEM\", attrs=\"LegacyBIOSBootable"),
            (2, 1, "boot"),
            (3, 2, "root"),
        ] {
            let uuid = g.parts[part].to_uppercase();
            let line = made
                .lines()
                .find(|l| l.starts_with(&format!("/dev/vdb{n} : ")));
            let line = line.unwrap_or_default();
            assert!(
                line.ends_with(&format!("uuid={uuid}, name=\"{name}\"")),
                "{made}"
            );
        }
        let made = plan_text_of(b.stage(Stage::Format));
        for want in [
            format!(" -i {} -n EFI-SYSTEM ", g.esp.replace('-', "")),
            format!(" -U {} -L boot ", g.boot),
            format!(" -U {} -L root ", g.root),
            ",block-group-tree ".into(),
            "/@\nbtrfs subvolume create ".into(),
            "/@home\n".into(),
            "/@snapshots\n".into(),
        ] {
            assert!(made.contains(&want), "{want}: {made}");
        }
        let root = if encrypted {
            "/dev/mapper/root"
        } else {
            "/dev/vdb3"
        };
        let m = plan_text_of(b.stage(Stage::Mount));
        for want in [
            // (The superblock says zstd, and dump's line doesn't.)
            format!("mount -t btrfs -o subvol=/@,compress-force=zstd {root} /mnt/bko-target\n"),
            "mount -t auto -o defaults /dev/vdb2 /mnt/bko-target/boot\n".into(),
            " /dev/vdb1 /mnt/bko-target/boot/efi\n".into(),
        ] {
            assert!(m.contains(&want), "{want}: {m}");
        }
        let boot = plan_text_of(b.stage(Stage::Boot));
        assert!(
            boot.contains("d=/boot/efi/EFI/fedora; dev=/dev/vdb1\n"),
            "{boot}"
        );
        assert!(
            boot.contains(" --part 1 --label RakuOS --loader '\\EFI\\fedora\\shimx64.efi'"),
            "{boot}"
        );
        for no in ["chroot ", "dracut", "grub2-install", "luksAddKey"] {
            let runs = |l: &str| !l.starts_with('#') && l.contains(no);
            assert!(!boot.lines().any(runs), "{no}: {boot}");
        }
        let luks = |b: &Built| b.notes.iter().any(|n| n.starts_with("RakuOS with LUKS: "));
        assert_eq!(luks(&b), encrypted, "{:?}", b.notes);
        if encrypted {
            let made = plan_text_of(b.stage(Stage::Assemble));
            assert!(
                made.contains("cryptsetup luksFormat ") && made.contains(&format!("--uuid={LUKS}")),
                "{made}"
            );
            let asks: Vec<_> = b.keys.iter().map(|k| (&*k.names[0], k.unlock)).collect();
            assert_eq!(asks, [("root", "passphrase")]);
        }
        // The key that the firmware must have, where the source used it.
        for on in [false, true] {
            set_in(&mut v, &["firmware", "secure_boot"], on.into());
            let note = "RakuOS: on another computer with Secure Boot on, RakuOS's key must be enrolled again before it starts";
            assert_eq!(planned(&v, &[]).notes.iter().any(|n| n == note), on);
        }
    }
    // The user's own line for the EFI partition, `noauto`, is mounted too.
    let t = rakuos_tree(false);
    edit(&t, "/etc/fstab", |f| {
        f + "UUID=9A6E-A887 /boot/efi vfat noauto,umask=0077 0 0\n"
    });
    let b = planned(&dumped(&t).unwrap(), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = plan_text_of(b.stage(Stage::Mount));
    assert!(m.contains(" /dev/vdb1 /mnt/bko-target/boot/efi\n"), "{m}");
}

/// load refuses what dump warned of, in the same words, and what crypttab
/// asks for beside it.
#[test]
fn load_refuses() {
    let v = rakuos_dump(true);
    let refused = |v: &Value| {
        let p = planned(v, &[]).problems;
        let said = said(v);
        assert!(
            !said.is_empty() && said.iter().all(|x| p.contains(x)),
            "{said:?}: {p:?}"
        );
        p
    };
    let with = |path: &[&str], x: Value| {
        let mut v = v.clone();
        set_in(&mut v, path, x);
        v
    };
    let content = ["storage", "disks", "0", "partitions", "2", "content"];
    refused(&with(&["firmware", "mode"], "bios".into()));
    refused(&with(
        &["storage", "fstab", "1", "options"],
        "subvol=/root".into(),
    ));
    refused(&with(
        &["boot", "ostree", "entries"],
        Value::Arr(Vec::new()),
    ));
    refused(&with(&["boot", "rakuos", "fsverity"], "yes".into()));
    refused(&with(&[&content[..], &["version"]].concat(), "1".into()));
    let tpm = json(r#"[{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}]"#);
    let p = refused(&with(&[&content[..], &["tokens"]].concat(), tpm));
    assert_eq!(p.len(), 1, "{p:?}");
    // One whose EFI partition wasn't mounted (dump makes none), and one that
    // isn't of a running ostree system.
    refused(&with(&["boot", "rakuos", "boot_uuid"], Value::Null));
    refused(&with(&["boot", "ostree"], Value::Null));
    // --accept-luks-defaults is no answer to a header that wasn't read.
    let unread = with(&[&content[..], &["json_error"]].concat(), "bad at 3".into());
    let p = planned(&unread, &["--accept-luks-defaults", "vda3"]).problems;
    assert!(said(&unread).iter().all(|x| p.contains(x)), "{p:?}");

    let line = |k: &str, o: &str| {
        let e = format!(
            r#"[{{"name": "root", "device": "UUID={LUKS}", "key_file": "{k}", "options": ["{o}"]}}]"#
        );
        planned(&with(&["storage", "crypttab"], json(&e)), &[]).problems
    };
    assert_eq!(line("none", "luks"), Vec::<String>::new());
    assert!(
        line("/etc/key", "luks")
            .iter()
            .any(|p| p.starts_with("ostree: crypttab's root opens with the key file \"/etc/key\""))
    );
    assert!(
        line("none", "tpm2-device=auto")
            .iter()
            .any(|p| p.starts_with("ostree: crypttab's root has tpm2-device=auto"))
    );

    // Fedora's with LUKS stays refused.
    let p = planned(&with(&["os", "id"], "fedora".into()), &[]).problems;
    assert!(
        p.iter().any(|p| p
            .starts_with("ostree with LUKS isn't restored unless the system is openKylin, ")
            && p.contains(", or RakuOS, whose passphrase installs are restored: ")),
        "{p:?}"
    );
}

/// What load says of the boot loader in the backup (`rawlist::check_shim`),
/// problems and notes, the same when asked twice.
fn looked(v: &Value, args: &[&str], r: impl Runner + 'static) -> (Vec<String>, Vec<String>) {
    let o = opts(args);
    let l = Layout::from_json(v.clone()).unwrap();
    let t = Tree::new("scn-rakuos-shim");
    let sys = Sys::new(t.root(), Box::new(r), true);
    let cell = rawlist::Listed::new();
    let cell = rawlist::may_list(&o).then_some(&cell);
    let look = || {
        let (mut p, mut n) = (Vec::new(), Notes::new());
        let exe = Some("/usr/bin/bko");
        rawlist::check_shim(&sys, &l, &o, exe, cell, &mut p, &mut n);
        let text = |x: &Problem| x.text.clone();
        (
            p.iter().map(text).collect::<Vec<_>>(),
            n.iter().map(|x| x.text.clone()).collect::<Vec<_>>(),
        )
    };
    let first = look();
    assert_eq!(look(), first);
    first
}

/// Before anything is written, the backup must have the shim: listed by
/// rustic and by restic, with it and without.
#[test]
fn the_backup_has_the_boot_loader() {
    const REPO: [&str; 4] = ["--repo", "/r", "--password-file", "/pw"];
    let v = rakuos_dump(false);
    let none = (Vec::new(), Vec::new());
    let lost = |snap: &str| {
        (
            vec![format!(
                "RakuOS: snapshot {snap} has no boot loader (/boot/efi/EFI/fedora/shim*.efi), so the restored system wouldn't start: the EFI partition wasn't mounted at /boot/efi while the backup was made. Choose another snapshot, or mount it, then dump and back up again. If the source is gone, its files can still be restored: run load without --repo and with --through mount, restore the snapshot into /mnt/bko-target by hand, copy the EFI directory from another backup of this system to /mnt/bko-target/boot/efi, then run load with --only boot"
            )],
            Vec::new(),
        )
    };

    let rustic = |snap: &str| {
        format!(
            "/usr/bin/bko -P {} --repository /r --password-file /pw --no-progress ls --json --long --recursive {snap}:/boot/efi/EFI/fedora",
            crate::load::archprofile::path()
        )
    };
    let node = |p: &str, ty: &str| format!(r#"{{"path": "{p}", "type": "{ty}", "size": 9}}"#);
    let grub = node("grubx64.efi", "file");
    let with = |cmd: &str, out: &str| FakeRunner::default().with(cmd, out);
    let good = format!("[{grub},\n{}]\n", node("shimx64.efi", "file"));
    let r = with(&rustic("latest"), &good);
    let calls = r.calls.clone();
    assert_eq!(looked(&v, &REPO, r), none);
    assert_eq!(*calls.borrow(), [rustic("latest")], "listed once");
    for bad in [
        "[]".to_string(),
        format!("[{grub}]"),
        format!("[{}]", node("shimx64.efi", "dir")),
        format!("[{}]", node("old/shimx64.efi", "file")),
    ] {
        assert_eq!(
            looked(&v, &REPO, with(&rustic("latest"), &bad)),
            lost("latest")
        );
    }
    let mut sub = REPO.to_vec();
    sub.extend(["--snapshot", "1a2b"]);
    assert_eq!(looked(&v, &sub, with(&rustic("1a2b"), &good)), none);

    let mut a = REPO.to_vec();
    a.extend(["--archiver", "restic-bko"]);
    let cmd = "/usr/bin/bko --repo /r --password-file /pw ls --json --recursive latest /boot/efi/EFI/fedora";
    let head = "{\"id\":\"1a\",\"struct_type\":\"snapshot\"}\n";
    let file =
        |f: &str| head.to_string() + &node(&format!("/boot/efi/EFI/fedora/{f}"), "file") + "\n";
    assert_eq!(looked(&v, &a, with(cmd, &file("shimx64.efi"))), none);
    assert_eq!(
        looked(&v, &a, with(cmd, &file("grubx64.efi"))),
        lost("latest")
    );
    assert_eq!(looked(&v, &a, with(cmd, head)), lost("latest"));

    // rustic says so where there is no such directory; any other failure is
    // one to look.
    struct Fails(&'static str);
    impl Runner for Fails {
        fn run(&self, _: &str, _: &[&str]) -> Option<String> {
            None
        }
        fn run_archiver(
            &self,
            p: &str,
            _: &[&str],
            _: &[(String, String)],
            _: bool,
        ) -> Result<String, String> {
            Err(format!("{p} exited 1: {}", self.0))
        }
    }
    assert_eq!(
        looked(&v, &REPO, Fails("Node `EFI` not found in tree.")),
        lost("latest")
    );
    let (p, n) = looked(&v, &REPO, Fails("No suitable id found for `latest`."));
    assert_eq!(
        (p, n),
        (
            vec!["RakuOS: its boot loader couldn't be looked for in the backup: listing /boot/efi/EFI/fedora of snapshot latest failed (/usr/bin/bko exited 1: No suitable id found for `latest`.); without it the restored system wouldn't start, with the disks already erased".to_string()],
            Vec::new()
        )
    );
}

/// Where the archiver can't be asked, a note says so; not in a stage after
/// the restore, nor on another system.
#[test]
fn the_boot_loader_not_looked_for() {
    let v = rakuos_dump(false);
    let at = |v: &Value, args: &[&str]| {
        let r = FakeRunner::default();
        let calls = r.calls.clone();
        let (p, n) = looked(v, args, r);
        assert!(p.is_empty() && calls.borrow().is_empty(), "{args:?}: {p:?}");
        n
    };
    let note = |why: &str| {
        [format!(
            "RakuOS: its boot loader (/boot/efi/EFI/fedora/shim*.efi) wasn't looked for in the backup, as {why}; a backup made while the EFI partition wasn't mounted lacks it, and the restored system wouldn't start"
        )]
    };
    assert_eq!(at(&v, &[]), note("there is no --repo"));
    assert_eq!(
        at(&v, &["--repo", "/r"]),
        note("the archiver would ask for the password (give --password-file)")
    );
    assert_eq!(
        at(
            &v,
            &["--repo", "/r", "--json", "--through", "boot", "--commit"]
        ),
        note("--json lists it only with --password-file")
    );
    // (json_run has the password out of the address by then.)
    assert_eq!(
        at(
            &v,
            &[
                "--repo",
                "rest:https://u:REDACTED@host/",
                "--json",
                "--password-file",
                "/pw"
            ]
        ),
        note("the repository's address here has REDACTED for its password")
    );
    assert!(at(&v, &["--only", "boot"]).is_empty());
    // It is among the plan's checks.
    let t = Tree::new("scn-rakuos-check");
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let l = Layout::from_json(v.clone()).unwrap();
    let p = crate::load::plan::check(&l, &opts(&[]), &sys);
    let want = &note("there is no --repo")[0];
    assert!(p.notes.iter().any(|n| n.text == *want), "{:?}", p.notes);
    let kinoite = run(&kinoite_ostree(), true, kinoite_runner());
    assert!(at(&kinoite, &[]).is_empty());
}
