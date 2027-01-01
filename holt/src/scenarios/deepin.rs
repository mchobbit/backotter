// ---- deepin 25 (docs/design/deepin.md, "The plan: full support") ----------

use super::{MIB, arr, efi_load_option, plan_text, put, run, s};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Stage, deepin as load_deepin};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat, luks, lvm, misc};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const KV: &str = "6.18.56-amd64-desktop-rolling";
/// Run 6's deployments, its base and the layer its first boot's merge made.
const ID0: &str = "09d731ac2630ab9a03bc35dc245413e639c5b4db38e75457255ed8e732e5f53d.0";
const ID1: &str = "9f257cf21f77f976d69c8cc45ff9a292868410c8ee2556e16f0806ec682551f0.0";
const BASE: &str = "8ce136004ec55186c3da1bf2122cbdc81e97b91a28f663656604a59565338bcb";
const LAYER: &str = "a769c2cac15c142a";
/// The rollback deployment's own layer, which nothing has made: only its
/// first boot does (x13).
const UNMADE: &str = "a543ae5b00112233";
/// The PARTUUIDs, the LUKS2 UUID, the file systems' UUIDs (`ext::sample`'s
/// with the first byte changed), the ESP's volume ID.
const ESP_PART: &str = "ccc6aca3-a49f-4897-b9e5-6dac116a46a5";
const LUKS_UUID: &str = "1926f05f-34ad-427b-b78e-fbd1734eb93c";
const ROOTA: &str = "db111213-1415-1617-1819-1a1b1c1d1e1f";
const DATA: &str = "23111213-1415-1617-1819-1a1b1c1d1e1f";
const BOOT: &str = "b3111213-1415-1617-1819-1a1b1c1d1e1f";
/// `misc::sample::swap`'s UUID.
const SWAP: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
const ESP_ID: u32 = 0x89cf_0f4a;
const VGID: &str = "DePiN00000111122223333444455555a";
const CONFIG: &str = "/persistent/ostree/data";
const OVERLAY: &str = "/persistent/overlay/data";
const PARENT: &str = "checkout/usr/share/deepin-immutable-ctl/state/ostree-parent";

const WRITABLE: &str = "/etc/deepin-immutable-ctl/writable.json";

/// deepin-immutable-writable's file as run 7 had it (state-later.log), no
/// newline at its end, with the switches as given.
fn writable_json(enable: bool, booted: bool) -> String {
    format!(
        r#"{{
    "version": 5,
    "conf": {{
        "enable": {enable},
        "booted": {booted},
        "whitelist": [],
        "overlayDirs": [],
        "overlayAllDirs": true,
        "clearAfterReboot": true,
        "cleanData": false
    }}
}}"#
    )
}

/// A deployment's `config` with run 7's lines: SETS (the layers), then what
/// every one has.
fn config(sets: &str) -> String {
    format!(
        "{sets}replace=\ntime=1797229820\nsystem_version=deepin-V25-25.3.0-100.100\nopt_shared_across_deploys=true\nsupport_redirect_dir=true\n"
    )
}

/// `ext::sample`'s ext4 with LABEL and UUID's first byte FIRST.
fn ext4(label: &str, first: u8) -> Vec<u8> {
    let mut i = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, label);
    i[1024 + 104] = first;
    i
}

/// The LUKS2 header deepin's installer makes (run 6's luksDump): pbkdf2
/// under aes-xts-plain64, label `System`, its own token type.
fn luks2_deepin() -> Vec<u8> {
    let mut img = luks::sample::luks2(LUKS_UUID, "System");
    let json = r#"{"keyslots":{"0":{"type":"luks2","key_size":32,"af":{"type":"luks1","stripes":4000,"hash":"sha256"},"area":{"type":"raw","offset":"32768","size":"131072","encryption":"aes-xts-plain64","key_size":32},"kdf":{"type":"pbkdf2","hash":"sha256","iterations":5882614,"salt":"c2FsdA=="}}},"tokens":{"0":{"type":"usec-full-crypt","keyslots":["0"]}},"segments":{"0":{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0","encryption":"aes-xts-plain64","sector_size":512}},"digests":{"0":{"type":"pbkdf2","keyslots":["0"],"segments":["0"],"hash":"sha256","iterations":1000,"salt":"eA==","digest":"eA=="}},"config":{"json_size":"12288","keyslots_size":"16744448"}}"#;
    for off in [0usize, 16384] {
        let area = &mut img[off + 4096..off + 16384];
        area.fill(0);
        area[..json.len()].copy_from_slice(json.as_bytes());
    }
    luks::sample::seal(&mut img);
    img
}

/// The installer's VG: one PV (the LUKS mapping), LVs SWAP, Roota and
/// `_dde_data`.
fn vg_text() -> String {
    let lv = |name: &str, id: &str, start: u32, count: u32| {
        format!(
            "\n{name} {{\nid = \"{id}\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\ncreation_time = 1797195891\ncreation_host = \"deepin\"\nsegment_count = 1\n\nsegment1 {{\nstart_extent = 0\nextent_count = {count}\n\ntype = \"striped\"\nstripe_count = 1\n\nstripes = [\n\"pv0\", {start}\n]\n}}\n}}\n"
        )
    };
    format!(
        "vg1797195891 {{\nid = \"DePiN0-0000-1111-2222-3333-4444-55555a\"\nseqno = 4\nformat = \"lvm2\"\nstatus = [\"RESIZEABLE\", \"READ\", \"WRITE\"]\nflags = []\nextent_size = 8192\nmax_lv = 0\nmax_pv = 0\nmetadata_copies = 0\n\nphysical_volumes {{\n\npv0 {{\nid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\ndevice = \"/dev/mapper/luks_crypt0\"\n\nstatus = [\"ALLOCATABLE\"]\nflags = []\ndev_size = 200000\npe_start = 2048\npe_count = 24\n}}\n}}\n\nlogical_volumes {{\n{}{}{}}}\n}}\n",
        lv("SWAP", "sw4p00-aaaa-bbbb-cccc-dddd-eeee-ffffff", 0, 4),
        lv("Roota", "r00t4a-aaaa-bbbb-cccc-dddd-eeee-ffffff", 4, 8),
        lv(
            "_dde_data",
            "d4t400-aaaa-bbbb-cccc-dddd-eeee-ffffff",
            12,
            12
        ),
    )
}

/// grub.cfg as deepin-immutable-ctl writes it: the default entry, the
/// rollback one, and both again in a submenu.
fn grub_cfg() -> String {
    let entry = |title: &str, dir: &str| {
        format!(
            "menuentry '{title}' --class gnu-linux --class gnu --class os  {{\n\tsearch --no-floppy --fs-uuid --set=root {BOOT}\n\tlinux {dir}/vmlinuz-{KV} root=UUID={ROOTA} ostree=auto video=efifb:nobgrt splash quiet loglevel=0 locales=en_US.UTF-8 DEEPIN_GFXMODE=$DEEPIN_GFXMODE efi-pstore.pstore_disable=N luks.crypttab=n\n\tinitrd {dir}/initrd.img-{KV}\n}}\n"
        )
    };
    let back = format!("/boot/immutable/{ID1}");
    format!(
        "set timeout=2\n{}{}submenu 'Advanced options for Deepin 25 Community' {{\n{}{}}}\nmenuentry 'System Setup' $menuentry_id_option 'uefi-firmware' {{\n\tfwsetup\n}}\n",
        entry("Deepin 25 Community", "/boot"),
        entry(
            "Rollback to Deepin 25 Community (2026/12/13 22:14:40)",
            &back
        ),
        entry(&format!("Deepin 25 Community, with Linux {KV}"), "/boot"),
        entry(
            &format!("Rollback to Deepin 25 Community, with Linux {KV} (2026/12/13 22:14:40)"),
            &back,
        ),
    )
}

/// The four filesystems' files that the boot needs, as the backup has them
/// and a restore puts them under T: raw Roota with its bases and its own
/// fstab, `/persistent`'s deployments and layers, `/boot` and the ESP.
fn on_disk(t: &Tree) {
    t.file("/etc/fstab", fstab())
        .file(&format!("{CONFIG}/status.list"), format!("{ID0}\n{ID1}\n"))
        .file(
            &format!("{CONFIG}/{ID0}/config"),
            config(&format!("upper={LAYER}\nlower=default\n")),
        )
        .file(
            &format!("{CONFIG}/{ID1}/config"),
            config(&format!(
                "upper={UNMADE}\nlower=default\nopt_upper={LAYER}\nopt_lower=default:{ID0}\n"
            )),
        )
        .symlink("/boot/boot", ".")
        .file("/boot/grub/grub.cfg", grub_cfg())
        .file("/boot/grub/grubenv", "# GRUB Environment Block\n")
        .file("/boot/efi/EFI/deepin/shimx64.efi", vec![1u8; 400])
        .file("/boot/efi/EFI/deepin/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/boot/bootx64.efi", vec![1u8; 400])
        .file("/boot/immutable/lock", "");
    for (i, id) in [ID0, ID1].iter().enumerate() {
        let n = i + 1;
        t.file(&format!("{CONFIG}/{id}/{PARENT}"), format!("{BASE}.{n}\n"));
        for d in crate::deepin::OVERLAID {
            t.dir(&format!("{CONFIG}/{id}/checkout/{d}"))
                .dir(&format!("{}/{BASE}.{n}/{d}", crate::deepin::BASES));
        }
    }
    for d in crate::deepin::OVERLAID {
        t.dir(&format!("{OVERLAY}/{ID0}/{d}-upper"))
            .dir(&format!("{OVERLAY}/{ID0}/{d}-work"))
            .dir(&format!("{OVERLAY}/layer-{LAYER}/{d}"));
    }
    // All a rollback deployment has of its own until its first boot.
    t.dir(&format!("{OVERLAY}/{ID1}/var-upper"));
    // Each deployment's copy; the default one's entry boots /boot's own.
    for dir in [
        "/boot".to_string(),
        format!("/boot/immutable/{ID0}"),
        format!("/boot/immutable/{ID1}"),
    ] {
        t.file(&format!("{dir}/vmlinuz-{KV}"), vec![b'k'; 19])
            .file(&format!("{dir}/initrd.img-{KV}"), vec![b'i'; 24]);
    }
}

fn fstab() -> String {
    format!(
        "# /etc/fstab: static file system information.\n#\n# <file system> <mount point>   <type>  <options>       <dump>  <pass>\n# /dev/mapper/vg1797195891-Roota LABEL=Roota\nUUID={ROOTA}\t/         \text4      \trw,relatime,x-systemd.device-timeout=0\t0 1\n\n# /dev/mapper/vg1797195891-_dde_data LABEL=_dde_data\nUUID={DATA}\t/persistent\text4      \trw,relatime,x-systemd.device-timeout=0\t0 2\n\n# /dev/nvme0n1p2 LABEL=Boot\nUUID={BOOT}\t/boot     \text4      \trw,relatime\t0 2\n\n# /dev/nvme0n1p1 LABEL=EFI\nUUID=89CF-0F4A      \t/boot/efi \tvfat      \trw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro,noauto,x-systemd.automount\t0 2\n\nUUID={SWAP}\tnone      \tswap      \tdefaults,pri=-2,x-systemd.device-timeout=0\t0 0\n\n/persistent/home /home none defaults,bind 0 0\n/persistent/root /root none defaults,bind 0 0\n"
    )
}

/// deepin 25 as QEMU run 6 booted it (facts-settled.log, 2026-12-13), in
/// small: the ESP, `/boot`, and either LUKS2 with the VG in it (ENC) or the
/// swap, Roota and `_dde_data` on partitions of their own; `/` Roota,
/// `/persistent` `_dde_data`, its overlays at `/usr`, `/etc` and `/opt`, the
/// binds of both, `/run/ostree-booted` and `ostree=auto`.
pub(super) fn deepin_tree(enc: bool) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-deepin25");
    let mut img = vec![0u8; 100 * MIB];
    let g = |n: u32| format!("0d0d0d0d-28fe-4272-915d-af240c25000{n}");
    let guids: Vec<String> = (0..6).map(g).collect();
    let mut parts = vec![
        (ESP, ESP_PART, 2048, 34815, 0, "primary"),
        (LINUX, guids[2].as_str(), 34816, 67583, 0, "primary"),
    ];
    if enc {
        parts.push((LINUX, guids[3].as_str(), 67584, 204_766, 0, "primary"));
    } else {
        parts.push((LINUX, guids[3].as_str(), 67584, 83967, 0, "primary"));
        parts.push((LINUX, guids[4].as_str(), 83968, 133_119, 0, "primary"));
        parts.push((LINUX, guids[5].as_str(), 133_120, 204_766, 0, "primary"));
    }
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "0d0d0d0d-0000-4000-8000-00000000d15c",
            parts,
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, ESP_ID, "EFI"));
    put(&mut img, 34816, &ext4("Boot", 0xb3));
    if enc {
        put(&mut img, 67584, &luks2_deepin());
    } else {
        put(&mut img, 67584, &misc::sample::swap(16, "SWAP"));
        put(&mut img, 83968, &ext4("Roota", 0xdb));
        put(&mut img, 133_120, &ext4("_dde_data", 0x23));
    }
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 34816, 32768, &img);
    let (root, data);
    if enc {
        let pv = lvm::sample::pv_with(512, 1 << 20, &vg_text());
        let hex = LUKS_UUID.replace('-', "");
        t.partition("nvme0n1", "nvme0n1p3", "259:3", 3, 67584, 137_183, &img)
            .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
            .disk("dm-0", "254:0", &pv, 512)
            .file("/sys/block/dm-0/size", "200000\n")
            .file("/sys/block/dm-0/dm/name", "luks_crypt0\n")
            .file(
                "/sys/block/dm-0/dm/uuid",
                format!("CRYPT-LUKS2-{hex}-luks_crypt0\n"),
            )
            .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
            .symlink("/dev/mapper/luks_crypt0", "../dm-0")
            .file("/etc/crypttab", format!("# <target name>\t<source device>\t\t<key file>\t<options>\nluks_crypt0 UUID={LUKS_UUID}  none luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass\n"));
        for (i, (lv, id, image)) in [
            ("SWAP", "sw4p00", misc::sample::swap(16, "SWAP")),
            ("Roota", "r00t4a", ext4("Roota", 0xdb)),
            ("_dde_data", "d4t400", ext4("_dde_data", 0x23)),
        ]
        .into_iter()
        .enumerate()
        {
            let dm = format!("dm-{}", i + 1);
            t.disk(&dm, &format!("254:{}", i + 1), &image, 512)
                .file(
                    &format!("/sys/block/{dm}/dm/name"),
                    format!("vg1797195891-{lv}\n"),
                )
                .file(
                    &format!("/sys/block/{dm}/dm/uuid"),
                    format!("LVM-{VGID}{id}aaaabbbbccccddddeeeeffffff\n"),
                )
                .file(&format!("/sys/block/{dm}/slaves/dm-0"), "")
                .file(&format!("/sys/block/dm-0/holders/{dm}"), "")
                .symlink(
                    &format!("/dev/mapper/vg1797195891-{lv}"),
                    &format!("../{dm}"),
                );
        }
        root = ("254:2", "/dev/mapper/vg1797195891-Roota");
        data = ("254:3", "/dev/mapper/vg1797195891-_dde_data");
    } else {
        t.partition("nvme0n1", "nvme0n1p3", "259:3", 3, 67584, 16384, &img)
            .partition("nvme0n1", "nvme0n1p4", "259:4", 4, 83968, 49152, &img)
            .partition("nvme0n1", "nvme0n1p5", "259:5", 5, 133_120, 71647, &img);
        root = ("259:4", "/dev/nvme0n1p4");
        data = ("259:5", "/dev/nvme0n1p5");
    }
    let overlay = |d: &str| {
        format!(
            "lowerdir=/root{OVERLAY}/{ID0}/{d}-upper:/root{CONFIG}/{ID0}/checkout/{d}:/root/ostree/deploy/deepin/deploy/{BASE}.1/{d},upperdir=/root{OVERLAY}/layer-{LAYER}/{d},workdir=/root{OVERLAY}/{ID0}/{d}-work,redirect_dir=on,uuid=on"
        )
    };
    let mountinfo = format!(
        "24 1 {r} / / rw,relatime shared:1 - ext4 {rs} rw
25 24 {d} / /persistent rw,relatime shared:2 - ext4 {ds} rw
26 25 {d} /ostree /persistent/ostree ro,relatime shared:3 - ext4 {ds} rw
27 24 0:30 / /usr ro,relatime shared:4 - overlay usr-overlay rw,{usr}
28 27 {d} /var/usrlocal /usr/local rw,relatime shared:5 - ext4 {ds} rw
29 24 0:31 / /opt rw,relatime shared:6 - overlay opt-overlay rw,{opt}
30 24 0:32 / /etc rw,relatime shared:7 - overlay etc-overlay rw,{etc}
31 24 {r} /sysroot /sysroot rw,relatime shared:8 - ext4 {rs} rw
32 31 {r} /ostree /sysroot/ostree ro,relatime shared:9 - ext4 {rs} rw
33 24 {r} /ostree /ostree ro,relatime shared:10 - ext4 {rs} rw
34 24 {d} /var /var rw,relatime shared:11 - ext4 {ds} rw
35 24 {d} /home /home rw,relatime shared:12 - ext4 {ds} rw
36 24 {d} /root /root rw,relatime shared:13 - ext4 {ds} rw
37 24 0:5 / /dev rw,nosuid,relatime shared:14 - devtmpfs udev rw
38 24 259:2 / /boot rw,relatime shared:15 - ext4 /dev/nvme0n1p2 rw
39 38 0:40 / /boot/efi rw,relatime shared:16 - autofs systemd-1 rw,fd=47,pgrp=1,timeout=0,minproto=5,maxproto=5,direct
40 39 259:1 / /boot/efi rw,relatime shared:17 - vfat /dev/nvme0n1p1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,utf8,errors=remount-ro
",
        r = root.0,
        rs = root.1,
        d = data.0,
        ds = data.1,
        usr = overlay("usr"),
        opt = overlay("opt"),
        etc = overlay("etc"),
    );
    on_disk(&t);
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.file("/etc/os-release", crate::osrel::tests::DEEPIN)
        .file("/proc/self/mountinfo", mountinfo)
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{KV} root=UUID={ROOTA} ostree=auto video=efifb:nobgrt splash quiet loglevel=0 locales=en_US.UTF-8 luks.crypttab=n\n"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "deepin-pc\n")
        .file("/run/ostree-booted", "")
        .file("/ostree/repo/config", "[core]\nrepo_version=1\nmode=bare\n")
        .file(crate::deepin::PERSISTENT_CONF, format!("PERSISTENT=UUID={DATA}\n"))
        .file("/run/deepin-immutable-booted-status.list", format!("{ID0}\n{ID1}\n"))
        .file(WRITABLE, writable_json(false, false))
        .file("/usr/sbin/update-initramfs", "#!/bin/sh\n")
        .file("/usr/sbin/update-grub", "#!/bin/sh\n")
        .file("/usr/lib/dpkg/var/status", "Package: grub-efi-amd64\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-1deepin\n\nPackage: initramfs-tools\nStatus: install ok installed\nArchitecture: all\nVersion: 0.142\n\n")
        .symlink("/var/lib/dpkg", "../../usr/lib/dpkg/var")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0002"),
            efi_load_option("deepin", 1, 2048, 32768, ESP_PART, "\\EFI\\deepin\\shimx64.efi"),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    t
}

/// The dump of `deepin_tree(true)`.
pub(super) fn deepin_dump() -> Value {
    run(&deepin_tree(true), true, FakeRunner::default())
}

/// The dump of `deepin_tree(false)`.
pub(super) fn deepin_plain_dump() -> Value {
    run(&deepin_tree(false), true, FakeRunner::default())
}

fn opts(extra: &[&str]) -> crate::load::Options {
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    match crate::load::parse_args(&a) {
        Ok(crate::load::Parsed::Run(o)) => o,
        _ => unreachable!(),
    }
}

/// load's plan of V onto nvme1n1.
fn plan(v: &Value, extra: &[&str]) -> Built {
    use crate::load::{commands, layout::Layout, target::Mapping};
    commands::build(
        &Layout::from_json(v.clone()).unwrap(),
        &opts(extra),
        &Mapping {
            pairs: vec![("nvme0n1".into(), "nvme1n1".into())],
            ..Mapping::default()
        },
    )
}

/// V with X at PATH (object keys only).
fn with(v: &Value, path: &[&str], x: Value) -> Value {
    let mut v = v.clone();
    super::set_at(&mut v, path, x);
    v
}

fn without_deepin(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(Value::Obj(kv)) = v.get_mut("boot") {
        kv.retain(|(k, _)| k != "deepin");
    }
    v
}

fn stage(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

/// The boot stage's commands, its notes left out.
fn commands(b: &Built) -> String {
    stage(b, Stage::Boot)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Without its layers (`crate::source::view`) it has no os-release, and is
/// refused.
#[cfg(target_os = "linux")]
#[test]
fn deepin_without_its_layers_is_refused() {
    let t = Tree::new("scn-deepin25-bare");
    on_disk(&t);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let e = crate::dump_with(&sys, &crate::DiskChoice::default(), &Default::default());
    assert!(e.unwrap_err().starts_with("no /etc/os-release"));
}

/// The dump: never taken for Fedora's ostree, whatever `/run/ostree-booted`
/// and `ostree=auto` say; the four filesystems alone in the backup's tree,
/// `/` with a note; the deployments with their bases and layers; the LUKS2
/// header's note.
#[test]
fn deepin_dump_reads_its_deployments() {
    for enc in [true, false] {
        let v = if enc {
            deepin_dump()
        } else {
            deepin_plain_dump()
        };
        assert_eq!(crate::deepin::refusal(&v), None);
        assert!(v.at(&["boot", "ostree"]).is_none_or(Value::is_null));
        assert!(
            v.at(&["storage", "physical_root"]).unwrap().is_null()
                || s(&v, &["storage", "physical_root"]) == "/"
        );
        let src: Vec<(&str, &str)> = arr(&v, &["storage", "backup_sources"])
            .iter()
            .map(|b| (s(b, &["path"]), s(b, &["device"])))
            .collect();
        let want = if enc {
            ("dm-2", "dm-3")
        } else {
            ("nvme0n1p4", "nvme0n1p5")
        };
        assert_eq!(
            src,
            [
                ("/", want.0),
                ("/boot", "nvme0n1p2"),
                ("/boot/efi", "nvme0n1p1"),
                ("/persistent", want.1),
            ]
        );
        assert!(s(&v, &["storage", "backup_sources", "0", "note"]).contains("as it is on disk"));
        let d = v.at(&["boot", "deepin"]).unwrap();
        assert_eq!(d.get("immutable"), Some(&Value::Bool(true)));
        assert_eq!(s(d, &["root_uuid"]), ROOTA);
        assert_eq!(s(d, &["data_uuid"]), DATA);
        assert_eq!(s(d, &["persistent_uuid"]), DATA);
        assert_eq!(arr(d, &["status_list"]).len(), 2);
        let dep = arr(d, &["deployments"]);
        assert_eq!(s(&dep[0], &["id"]), ID0);
        assert_eq!(s(&dep[0], &["base"]), format!("{BASE}.1"));
        assert_eq!(dep[0].get("booted"), Some(&Value::Bool(true)));
        assert_eq!(arr(&dep[0], &["layers"]).len(), 6);
        assert_eq!(s(&dep[1], &["base"]), format!("{BASE}.2"));
        assert_eq!(dep[1].get("booted"), Some(&Value::Bool(false)));
        // Its own layer and uppers aren't made yet; /opt's are the other's.
        assert_eq!(s(&dep[1], &["upper"]), UNMADE);
        assert_eq!(s(&dep[1], &["lower"]), "default");
        assert_eq!(
            arr(&dep[1], &["layers"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            [
                format!("{OVERLAY}/layer-{LAYER}/opt"),
                format!("{OVERLAY}/{ID0}/opt-upper"),
            ]
        );
        let w: Vec<&str> = arr(&v, &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if enc {
            assert_eq!(w.len(), 1, "{w:?}");
            assert!(
                w[0].contains("bko-holt dump --keep-luks-header nvme0n1p3"),
                "{w:?}"
            );
        } else {
            assert!(w.is_empty(), "{w:?}");
        }
    }
}

/// What dump refuses, each said; none of them a system at rest.
#[test]
fn deepin_dump_refuses_unfinished_changes() {
    type Change = fn(&Tree);
    let cases: &[(&str, &str, Change)] = &[
        (
            "not the immutable one",
            "isn't the immutable one (/persistent/ostree/data/status.list can't be read)",
            |t| {
                std::fs::remove_file(t.p("/persistent/ostree/data/status.list")).unwrap();
            },
        ),
        (
            "no persistent_uuid.conf",
            "persistent_uuid.conf can't be read",
            |t| {
                std::fs::remove_file(t.p(crate::deepin::PERSISTENT_CONF)).unwrap();
            },
        ),
        ("its UUID another's", "not /persistent's UUID", |t| {
            t.file(
                crate::deepin::PERSISTENT_CONF,
                format!("PERSISTENT=UUID={BOOT}\n"),
            );
        }),
        ("writable at the next boot", "has \"enable\": true", |t| {
            t.file(WRITABLE, writable_json(true, false));
        }),
        ("writable now", "has \"booted\": true", |t| {
            t.file(WRITABLE, writable_json(false, true));
        }),
        (
            "writable, the switches at the top level",
            "has \"enable\": true",
            |t| {
                t.file(WRITABLE, "{\"enable\":true,\"booted\":false}");
            },
        ),
        ("writable.json cut short", "writable.json isn't JSON", |t| {
            t.file(WRITABLE, &writable_json(false, false)[..60]);
        }),
        (
            "writable.json of another shape",
            "writable.json has no \"enable\" that is true or false",
            |t| {
                t.file(WRITABLE, "{\"version\":6,\"conf\":{}}");
            },
        ),
        (
            "writable.json unreadable",
            "writable.json can't be read",
            |t| {
                std::fs::remove_file(t.p(WRITABLE)).unwrap();
                t.dir(WRITABLE);
            },
        ),
        (
            "writable, by its marker",
            "deepin-immutable-writable/booted is there",
            |t| {
                t.file("/run/deepin-immutable-writable/booted", "");
            },
        ),
        (
            "a deploy",
            "deepin-immutable-ctl is running (pid 4242)",
            |t| {
                t.file(
                    "/proc/4242/cmdline",
                    "/usr/sbin/deepin-immutable-ctl\0admin\0deploy\0clean\0",
                );
            },
        ),
        ("a merge", "a merge of its modifications is pending", |t| {
            t.file(&format!("{CONFIG}/{ID0}/merge_modification_flag"), "");
        }),
        ("a cleanup", "its cleanup is pending", |t| {
            t.file(&format!("{CONFIG}/{ID1}/pending_clean_flag"), "");
        }),
        ("a rollback", "a confirmed rollback's /var", |t| {
            t.file(
                &format!("{OVERLAY}/{ID1}/var_upper_confirm_rollback_flag"),
                "",
            );
        }),
        (
            "the running one's layer gone",
            "layer-a769c2cac15c142a isn't there",
            |t| {
                std::fs::remove_dir_all(t.p(&format!("{OVERLAY}/layer-{LAYER}"))).unwrap();
            },
        ),
        ("a base gone", "its base deployment", |t| {
            std::fs::remove_dir_all(t.p(&format!("{}/{BASE}.2", crate::deepin::BASES))).unwrap();
        }),
    ];
    let t = deepin_tree(false);
    // A shell with the program's name among its words is no deploy.
    t.file(
        "/proc/4241/cmdline",
        "bash\0-c\0deepin-immutable-ctl admin status\0",
    );
    let dump = |t: &Tree| {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let os = crate::osrel::read(&sys);
        crate::report::build(&sys, os.as_ref(), "2026-12-14T00:00:00Z")
    };
    assert_eq!(crate::deepin::refusal(&dump(&t)), None);
    // No writable.json: none was ever set.
    std::fs::remove_file(t.p(WRITABLE)).unwrap();
    assert_eq!(crate::deepin::refusal(&dump(&t)), None);
    drop(t);
    for (what, want, change) in cases {
        let t = deepin_tree(false);
        change(&t);
        let v = dump(&t);
        let e = crate::deepin::refusal(&v).unwrap_or_else(|| panic!("{what}: not refused"));
        assert!(e.contains(want), "{what}: {e}");
        // Never Fedora's ostree, and a plan of it erases nothing either.
        assert!(
            v.at(&["boot", "ostree"]).is_none_or(Value::is_null),
            "{what}"
        );
        assert!(
            plan(&v, &[])
                .problems
                .iter()
                .any(|p| p.contains("the dump refused this system")),
            "{what}"
        );
    }
}

/// A dump of the rollback entry's boot says so.
#[test]
fn deepin_rollback_boot_is_said() {
    let t = deepin_tree(false);
    // Its boot has made its layer and uppers, with no opt: /opt's are the
    // default deployment's (run 7's state-rollback.log).
    for d in ["usr", "etc"] {
        t.dir(&format!("{OVERLAY}/layer-{UNMADE}/{d}"))
            .dir(&format!("{OVERLAY}/{ID1}/{d}-upper"));
    }
    t.file(
        "/proc/cmdline",
        format!("BOOT_IMAGE=/boot/immutable/{ID1}/vmlinuz-{KV} root=UUID={ROOTA} ostree=auto\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(crate::deepin::refusal(&v), None);
    let w = arr(&v, &["warnings"]);
    assert!(
        w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("runs the rollback deployment")),
        "{w:?}"
    );
    assert_eq!(
        v.at(&["boot", "deepin", "deployments", "1", "booted"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        arr(&v, &["boot", "deepin", "deployments", "1", "layers"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>(),
        [
            format!("{OVERLAY}/layer-{UNMADE}/usr"),
            format!("{OVERLAY}/{ID1}/usr-upper"),
            format!("{OVERLAY}/layer-{UNMADE}/etc"),
            format!("{OVERLAY}/{ID1}/etc-upper"),
            format!("{OVERLAY}/layer-{LAYER}/opt"),
            format!("{OVERLAY}/{ID0}/opt-upper"),
        ]
    );
}

/// A deploy since the last start: the list has a new first deployment, and
/// the one that runs is the start's, told apart from a rollback's boot.  The
/// new one's layer is still unmade, which is no refusal.
#[test]
fn deepin_deploy_since_the_start_is_said() {
    let t = deepin_tree(false);
    t.file(&format!("{CONFIG}/status.list"), format!("{ID1}\n{ID0}\n"))
        .file(
            "/run/deepin-immutable-booted-status.list",
            format!("{ID0}\n{ID1}\n"),
        );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(crate::deepin::refusal(&v), None);
    let w = arr(&v, &["warnings"]);
    assert!(
        w.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains(&format!(
                "GRUB's default ({ID1}), and this system still runs {ID0}"
            ))),
        "{w:?}"
    );
    let dep = arr(&v, &["boot", "deepin", "deployments"]);
    for (i, id, runs) in [(0, ID1, false), (1, ID0, true)] {
        assert_eq!(s(&dep[i], &["id"]), id);
        assert_eq!(dep[i].get("booted"), Some(&Value::Bool(runs)), "{id}");
    }
}

/// The header note with two containers: an option for each device, as
/// dump's arguments take them; and what load needs for those kept.
#[test]
fn deepin_header_note() {
    let t = Tree::new("deepin-note");
    let say = |kept: &[&str]| {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let own = |l: &[&str]| l.iter().map(ToString::to_string).collect::<Vec<_>>();
        crate::deepin::header_note(&sys, &own(&["nvme0n1p3", "sda1"]), &own(kept));
        sys.warnings()
    };
    let w = say(&[]);
    assert!(
        w.len() == 1
            && w[0].contains(
                "`bko-holt dump --keep-luks-header nvme0n1p3 --keep-luks-header sda1` keeps"
            )
            && w[0].contains("with a new volume key, a passphrase given then and no token")
            && !w[0].contains("derivation"),
        "{w:?}"
    );
    let w = say(&["nvme0n1p3", "sda1"]);
    assert!(
        w.len() == 1
            && w[0].contains("--key-file nvme0n1p3=FILE and --key-file sda1=FILE")
            && w[0].contains("load doesn't ask"),
        "{w:?}"
    );
}

/// A LUKS volume crypttab opens with a key file: the boot stage makes no
/// keyslot of it, so the temporary key must never be the new container's
/// only one.  A kept header has the keyslot already.
#[test]
fn deepin_key_file_volume() {
    let v = deepin_dump();
    let mut tab = arr(&v, &["storage", "crypttab"]).to_vec();
    super::set_at(
        &mut tab[0],
        &["key_file"],
        Value::from("/etc/keys/data.key"),
    );
    let v = with(&v, &["storage", "crypttab"], Value::Arr(tab));
    let b = plan(&v, &[]);
    let p: Vec<&String> = b
        .problems
        .iter()
        .filter(|p| p.contains("/etc/keys/data.key"))
        .collect();
    assert!(
        p.len() == 1
            && p[0].contains("give --key-file luks_crypt0=FILE")
            && p[0].contains("--keep-luks-header nvme0n1p3"),
        "{:?}",
        b.problems
    );
    let b = plan(&v, &["--key-file", "luks_crypt0=/run/key"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        !stage(&b, Stage::Assemble).contains("/dev/urandom"),
        "a temporary key"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("cryptsetup luksAddKey DEVICE /etc/keys/data.key")),
        "{:?}",
        b.notes
    );
    // Kept: nothing of it said, whatever else the plan finds.
    let kept = crate::json::Obj::new().set("device", "nvme0n1p3").build();
    let k = with(&v, &["storage", "luks_headers"], Value::Arr(vec![kept]));
    let b = plan(&k, &["--key-file", "luks_crypt0=/run/key"]);
    assert!(
        !b.problems
            .iter()
            .chain(&b.notes)
            .any(|p| p.contains("/etc/keys/data.key")),
        "{:?} {:?}",
        b.problems,
        b.notes
    );
    // The installer's own crypttab (key field `none`) has none of this.
    assert!(
        plan(&deepin_dump(), &[])
            .problems
            .iter()
            .all(|p| !p.contains("key file"))
    );
}

/// The plan: the four filesystems mounted by fstab, the binds only said;
/// the boot stage checks, makes shim's entry and writes the log, and runs
/// none of deepin's tools.
#[test]
fn deepin_plan() {
    for v in [deepin_dump(), deepin_plain_dump()] {
        assert_eq!(crate::other::restored_marker(&v), load_deepin::MARKER);
        let b = plan(
            &v,
            &["--repo", "/srv/repo", "--key-file", "luks_crypt0=/run/key"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let m = stage(&b, Stage::Mount);
        for p in [
            "/mnt/bko-target/persistent\n",
            "/mnt/bko-target/boot\n",
            "/mnt/bko-target/boot/efi\n",
        ] {
            assert!(m.contains(p), "{p}: {m}");
        }
        assert!(!m.contains("/mnt/bko-target/home\n"), "{m}");
        let cmds = commands(&b);
        for no in [
            "chroot",
            "update-initramfs",
            "grub-install",
            "update-grub",
            "grub-mkconfig",
            "--rbind",
        ] {
            assert!(!cmds.contains(no), "{no}: {cmds}");
        }
        assert!(cmds.contains("\\EFI\\deepin\\shimx64.efi"), "{cmds}");
        assert!(
            cmds.contains(
                "log-copy /mnt/bko-target/persistent /mnt/bko-target/persistent/var/log/bko-holt"
            ),
            "{cmds}"
        );
        assert!(
            b.notes.iter().any(|n| n.contains("restored verbatim")),
            "{:?}",
            b.notes
        );
        // No ESP entry asked for: none made.
        assert!(!stage(&plan(&v, &["--no-nvram"]), Stage::Boot).contains("efibootmgr --create"));
        assert!(!plan_text(&b).contains("ostree admin"));
    }
}

/// What a plan refuses before anything is erased: a dump without
/// `boot.deepin` (the raw etc/fstab must never start the generic stage),
/// UUIDs that don't agree, a deployment without its base, BIOS, --new-uuids
/// and --reformat.
#[test]
fn deepin_plan_refusals() {
    let v = deepin_plain_dump();
    let said = |v: &Value, extra: &[&str], want: &str| {
        let b = plan(v, extra);
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
        assert!(!commands(&b).contains("update-initramfs"), "{want}");
    };
    let old = without_deepin(&v);
    said(&old, &[], "the dump has nothing of its deployments");
    assert_eq!(crate::other::restored_marker(&old), load_deepin::MARKER);
    let d = |k: &str, x: Value| with(&v, &["boot", "deepin", k], x);
    said(&d("root_uuid", Value::from(BOOT)), &[], "as the UUID of /,");
    said(
        &d("data_uuid", Value::from(BOOT)),
        &[],
        "as the UUID of /persistent,",
    );
    said(
        &d("persistent_uuid", Value::Null),
        &[],
        "looks for /persistent by the UUID (none)",
    );
    said(
        &d("status_list", Value::Arr(vec![])),
        &[],
        "names no deployment",
    );
    said(
        &d("deployments", Value::Arr(vec![])),
        &[],
        "no base deployment for",
    );
    said(&v, &["--new-uuids"], "deepin with --new-uuids");
    let bios = with(
        &with(&v, &["firmware", "mode"], Value::from("bios")),
        &["boot", "loader", "firmware"],
        Value::from("bios"),
    );
    said(&bios, &[], "deepin with BIOS boot");
    let r = crate::load::reformat::work_out(&v, &[("/".to_string(), "xfs".to_string())]);
    assert!(
        r.problems
            .iter()
            .any(|p| p.text.contains("--reformat isn't built for deepin")),
        "{:?}",
        r.problems
    );
}

/// A kept header: restored byte for byte and opened with deepin's own
/// passphrase; without a key file the message says what that is.
#[test]
fn deepin_kept_header() {
    let v = deepin_dump();
    let dir = Tree::new("deepin-hdr");
    let file = crate::luksheader::file_name(Some(LUKS_UUID), "nvme0n1p3");
    let mut img = luks2_deepin();
    img.resize(16 * MIB, 0);
    dir.file(&format!("/{file}"), &img);
    let kept = crate::json::Obj::new()
        .set("device", "nvme0n1p3")
        .set("luks_uuid", LUKS_UUID)
        .set("label", "System")
        .set("file", file.as_str())
        .set("written_to", "/run/bko-holt/luks-headers/x.img")
        .set("bytes", img.len() as u64)
        .set(
            "sha256",
            crate::bytes::sha256_file(&dir.p(&format!("/{file}"))).unwrap(),
        )
        .build();
    let v = with(&v, &["storage", "luks_headers"], Value::Arr(vec![kept]));
    // (The sample's opened container has no bytes to find the PV's label in.)
    let crypt = arr(&v, &["storage", "dm_devices"])
        .iter()
        .find(|d| d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt"))
        .map(|d| s(d, &["name"]).to_string())
        .unwrap();
    let pv = [
        "storage",
        "lvm",
        "volume_groups",
        "0",
        "physical_volumes",
        "0",
        "device",
    ];
    assert!(v.at(&pv[..6]).is_some());
    let at_idx = |v: &Value, path: &[&str], x: Value| {
        let mut v = v.clone();
        *v.at_mut(path).unwrap() = x;
        v
    };
    let v = at_idx(&v, &pv, Value::from(crypt.as_str()));
    let hdir = dir.root().to_string_lossy().into_owned();
    let b = plan(
        &v,
        &["--luks-header-dir", &hdir, "--key-file", "System=/run/key"],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = stage(&b, Stage::Assemble);
    assert!(
        asm.contains("cryptsetup luksHeaderRestore --batch-mode /dev/nvme1n1p3"),
        "{asm}"
    );
    assert!(
        asm.contains("cryptsetup open --key-file=/run/key /dev/nvme1n1p3 luks_crypt0"),
        "{asm}"
    );
    // The source's volume key would bring the old contents back from the
    // ciphertext still on its disk (c2: pvcreate's "without -ff"), so the
    // container's ends and its LVs' are zeroed on the raw partition before
    // the header is there, and nothing between that and the first open.
    let cmds = b.stage(Stage::Assemble);
    let at = |w: &str| {
        cmds.iter()
            .position(|c| c.argv.join(" ").contains(w))
            .unwrap_or_else(|| panic!("no {w}: {asm}"))
    };
    let (wipefs, header) = (at("wipefs --all /dev/nvme1n1p3"), at("luksHeaderRestore"));
    assert_eq!(at("cryptsetup open"), header + 1);
    assert!(header < at("pvcreate") && at("pvcreate") < at("vgcfgrestore"));
    let zeros: Vec<String> = cmds[wipefs + 1..header]
        .iter()
        .map(|c| c.argv.join(" "))
        .collect();
    assert!(
        zeros[0].starts_with("sh -c d=/dev/nvme1n1p3; o=32768; n=$(blockdev --getsz"),
        "{zeros:?}"
    );
    // SWAP (extents 0 to 3), Roota (4 to 11), _dde_data (12 to 23) of 4 MiB
    // after the segment's 16 MiB and the PV's 1 MiB.  (The sample's
    // partition is smaller than its group says: what isn't in it is left
    // out.)
    let dd = |seek: u64, count: u64| {
        format!("dd if=/dev/zero of=/dev/nvme1n1p3 bs=1048576 seek={seek} count={count} conv=fsync")
    };
    assert_eq!(
        zeros[1..],
        [dd(17, 8), dd(32, 1), dd(33, 8), dd(64, 1)],
        "{asm}"
    );
    for c in &cmds[wipefs..header] {
        let w = c.argv.join(" ");
        assert!(
            w.contains("/dev/nvme1n1p3") && !w.contains("/dev/mapper"),
            "{w}"
        );
    }
    // Only there: not in open, nor where the container is made anew.
    for st in [
        Stage::Partition,
        Stage::Open,
        Stage::Format,
        Stage::Mount,
        Stage::Close,
    ] {
        let t = stage(&b, st);
        assert!(
            !t.contains("/dev/nvme1n1p3; o=") && !t.contains("wipefs --all /dev/nvme1n1p3"),
            "{t}"
        );
    }
    let anew = plan(&deepin_dump(), &["--key-file", "luks_crypt0=/run/key"]);
    assert!(!stage(&anew, Stage::Assemble).contains("/dev/zero"));
    assert!(
        !asm.lines()
            .any(|l| !l.starts_with('#') && l.contains("luksFormat")),
        "{asm}"
    );
    let b = plan(&v, &["--luks-header-dir", &hdir]);
    assert!(
        b.problems.iter().any(|p| p.contains(
            "give --key-file System=FILE (deepin: the disk passphrase it asks for at its start"
        )),
        "{:?}",
        b.problems
    );
    assert!(
        !b.problems.iter().any(|p| p.contains("Ubuntu Core")),
        "{:?}",
        b.problems
    );
    // What can't be cleared, or made again, is refused before the erase.
    let seg = |k: &str, x: Value| {
        at_idx(
            &v,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "content",
                "segments",
                "0",
                k,
            ],
            x,
        )
    };
    for (k, x, want) in [
        (
            "offset",
            Value::Null,
            "where its kept LUKS2 header's data segment starts",
        ),
        (
            "integrity",
            Value::from("hmac(sha256)"),
            "dm-integrity under the data segment",
        ),
    ] {
        let b = plan(
            &seg(k, x),
            &["--luks-header-dir", &hdir, "--key-file", "System=/run/key"],
        );
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
        assert!(!stage(&b, Stage::Assemble).contains("/dev/zero"), "{want}");
    }
}

/// Runs the boot stage's check on T, with D: its exit status and stderr.
fn check(t: &Tree, d: &Value) -> (bool, String) {
    let script = load_deepin::check_script(&t.root().to_string_lossy(), d);
    let o = std::process::Command::new("sh")
        .args(["-c", &script])
        .output()
        .unwrap();
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// The boot stage's check on a restored tree: whole, then with each thing
/// the boot needs missing; a later deploy's list and a pending change are
/// warnings.
#[test]
fn deepin_check_script() {
    let v = deepin_plain_dump();
    let d = v.at(&["boot", "deepin"]).unwrap();
    let restored = || {
        let t = Tree::new("deepin-restored");
        on_disk(&t);
        t
    };
    let t = restored();
    assert_eq!(check(&t, d), (true, String::new()));
    // Another system's entry (os-prober's) isn't deepin's to check.
    t.file(
        "/boot/grub/grub.cfg",
        format!("{}menuentry 'Debian' {{\n\tlinux /boot/vmlinuz-6.12 root=UUID=0000 ro quiet\n\tinitrd /boot/initrd.img-6.12\n}}\n", grub_cfg()),
    );
    assert_eq!(check(&t, d), (true, String::new()));
    let rm = |t: &Tree, p: &str| {
        let p = t.p(p);
        if std::fs::symlink_metadata(&p).unwrap().is_dir() {
            std::fs::remove_dir_all(p).unwrap();
        } else {
            std::fs::remove_file(p).unwrap();
        }
    };
    for (gone, want) in [
        ("/boot/boot".to_string(), "/boot/boot isn't the link"),
        (
            format!("/boot/vmlinuz-{KV}"),
            "grub.cfg: linux /boot/vmlinuz-",
        ),
        (
            format!("/boot/immutable/{ID1}/initrd.img-{KV}"),
            "grub.cfg: initrd /boot/immutable/",
        ),
        ("/boot/grub/grub.cfg".to_string(), "grub.cfg isn't there"),
        (format!("{CONFIG}/{ID1}/config"), "its config isn't there"),
        (
            format!("{CONFIG}/{ID0}/{PARENT}"),
            "names no base deployment",
        ),
        (
            format!("{}/{BASE}.2", crate::deepin::BASES),
            "isn't on the restored /",
        ),
        (
            format!("{OVERLAY}/layer-{LAYER}/etc"),
            "its layer /persistent/overlay/data/layer-",
        ),
    ] {
        let t = restored();
        rm(&t, &gone);
        let (ok, e) = check(&t, d);
        assert!(!ok && e.contains(want), "{gone}: {e}");
        assert!(e.trim_end().ends_with("aren't in the restored tree"), "{e}");
    }
    // Roota's UUID isn't the one grub.cfg boots.
    let (ok, e) = check(&restored(), &with(d, &["root_uuid"], Value::from(BOOT)));
    assert!(
        !ok && e.contains("no entry that starts the default deployment"),
        "{e}"
    );
    // Warnings only.
    let t = restored();
    t.file(&format!("{CONFIG}/{ID0}/merge_modification_flag"), "");
    let (ok, e) = check(&t, d);
    assert!(ok && e.contains("warning: /persistent/ostree/data/"), "{e}");
    let t = restored();
    t.file(
        &format!("{CONFIG}/status.list"),
        format!("{ID1}\nexpired:{ID0}\n"),
    );
    let (ok, e) = check(&t, d);
    assert!(ok && e.contains("warning: status.list names"), "{e}");
}

/// A container made anew keeps the source's key derivation (the user's
/// decision, 2026-12-14): deepin's token marks its typed passphrase's slot,
/// where every other token's slot holds a machine's key, whose cost a
/// passphrase never gets.
#[test]
fn deepin_new_container_kdf() {
    use crate::load::commands::luks_passphrase_keyslot;
    let v = deepin_dump();
    let format = |v: &Value| {
        let b = plan(v, &["--key-file", "luks_crypt0=/run/key"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let l: Vec<String> = stage(&b, Stage::Assemble)
            .lines()
            .filter(|l| l.contains("luksFormat"))
            .map(str::to_string)
            .collect();
        assert_eq!(l.len(), 1, "{l:?}");
        let said = b.notes.iter().any(|n| n.contains("every keyslot"));
        (l[0].clone(), said)
    };
    let source = format!(
        "cryptsetup luksFormat --batch-mode --type=luks2 --cipher=aes-xts-plain64 --key-size=256 --sector-size=512 --offset=32768 --pbkdf=pbkdf2 --pbkdf-force-iterations=5882614 --hash=sha256 --luks2-metadata-size=16384 --luks2-keyslots-size=16744448 --label=System --uuid={LUKS_UUID} --key-file=/run/key /dev/nvme1n1p3"
    );
    assert_eq!(format(&v), (source.clone(), false));

    // The container's content with KEYSLOTS (id, iterations) and TOKENS
    // (type, the slots it names).
    let part = ["storage", "disks", "0", "partitions", "2", "content"];
    let content = |keyslots: &[(&str, u64)], tokens: &[(&str, &[&str])]| {
        let mut c = v.at(&part).cloned().unwrap();
        let one = c.at(&["keyslots", "0"]).cloned().unwrap();
        c.put(
            "keyslots",
            Value::Arr(
                keyslots
                    .iter()
                    .map(|(id, n)| {
                        let mut k = one.clone();
                        k.put("id", *id);
                        k.put("kdf_iterations", *n);
                        k
                    })
                    .collect(),
            ),
        );
        c.put(
            "tokens",
            Value::Arr(
                tokens
                    .iter()
                    .map(|(ty, ks)| {
                        crate::json::Obj::new()
                            .set("type", *ty)
                            .set(
                                "keyslots",
                                Value::Arr(ks.iter().map(|k| Value::from(*k)).collect()),
                            )
                            .build()
                    })
                    .collect(),
            ),
        );
        c
    };
    let t = crate::deepin::TOKEN;
    let slot = |c: &Value| {
        luks_passphrase_keyslot(c)
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let two = [("0", 1000), ("1", 5_882_614)];
    let three = [("0", 1000), ("1", 1000), ("2", 1000)];
    for (want, keyslots, tokens) in [
        // A TPM's slot beside deepin's: never its cost, whichever is first.
        (
            Some("1"),
            &two[..],
            &[("systemd-tpm2", &["0"][..]), (t, &["1"])][..],
        ),
        // A slot deepin's owner added (a key file's, say, at 1000
        // iterations) never goes before the typed passphrase's.
        (Some("0"), &two, &[(t, &["0"])]),
        (Some("1"), &two, &[(t, &["1"])]),
        // With deepin's slot another token's too, or two of deepin's, the
        // slot no token names; so without deepin's token, as ever.
        (Some("1"), &two, &[(t, &["0"]), ("systemd-tpm2", &["0"])]),
        (Some("2"), &three, &[(t, &["0", "1"])]),
        (Some("1"), &two, &[("systemd-tpm2", &["0"])]),
        (Some("0"), &two, &[]),
        // The same slot in another token too, before or after deepin's.
        (None, &two[..1], &[(t, &["0"]), ("systemd-tpm2", &["0"])]),
        (None, &two[..1], &[("clevis", &["0"]), (t, &["0"])]),
        // Two of deepin's: which one was typed isn't known.
        (None, &two, &[(t, &["0", "1"])]),
        (None, &two, &[(t, &["0"]), (t, &["1"])]),
        // Nobody else's token, nor one like it.
        (None, &two[..1], &[("systemd-recovery", &["0"])]),
        (None, &two[..1], &[("systemd-fido2", &["0"])]),
        (None, &two[..1], &[("usec-full-crypt2", &["0"])]),
        (None, &[], &[]),
    ] {
        let c = content(keyslots, tokens);
        assert_eq!(slot(&c).as_deref(), want, "{keyslots:?} {tokens:?}");
    }
    // The plan of a deepin with a key file's cheap slot added, before or
    // after the typed passphrase's: the source's own cost all the same.
    for (keyslots, typed) in [
        ([("0", 5_882_614), ("1", 1000)], "0"),
        ([("0", 1000), ("1", 5_882_614)], "1"),
    ] {
        let mut added = v.clone();
        *added.at_mut(&part).unwrap() = content(&keyslots, &[(t, &[typed])]);
        assert_eq!(format(&added), (source.clone(), false));
    }
    // Without one, cryptsetup's own, and the plan says so.
    let mut bound = v.clone();
    *bound.at_mut(&part).unwrap() = content(&two[..1], &[(t, &["0"]), ("systemd-tpm2", &["0"])]);
    let (l, said) = format(&bound);
    assert!(said && !l.contains("--pbkdf"), "{l}");
}

/// `load status` goes by status.list on `/persistent`: the raw `/` has the
/// etc/fstab of a restored tree, and no os-release.
#[test]
fn deepin_load_status() {
    let v = deepin_plain_dump();
    assert_eq!(
        crate::other::restored_marker(&v),
        "persistent/ostree/data/status.list"
    );
    // The generic one for everything else.
    assert_eq!(crate::other::restored_marker(&deepin_free()), "etc/fstab");
}

/// A dump of another system, for the tests that nothing else changed.
fn deepin_free() -> Value {
    super::dump("luks_lvm")
}
