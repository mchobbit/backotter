// ---- openKylin 3.0 SP1 (docs/design/openkylin.md, "bko-holt support") ----

use super::{MIB, arr, efi_load_option, plan_text, put, run, s};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat, luks, lvm, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// The commit's checksum (the deployments' names) and the bootcsum
/// (/boot/ostree/openkylin-BOOTCSUM), rehearsal twelve's.
pub(super) const CSUM: &str = "ad3fdfa781884d9f210df086aec21e8e16ce20f0b719307d07f2745b536ea85b";
pub(super) const BOOTCSUM: &str = "0c11417ffd99ab6cbd263d86ab2c007aeb34a1c48aeaf853463bb3c62f6453ee";
pub(super) const KV: &str = "7.0.0-4-generic";
/// The PARTUUIDs, the LUKS2 UUID, the file systems' UUIDs (`ext::sample`'s
/// with the first byte changed), the ESP's volume ID.
const ESP_PART: &str = "0c0c0c0c-28fe-4272-915d-af240c250001";
const BOOT_PART: &str = "0c0c0c0c-28fe-4272-915d-af240c250002";
const P3_PART: &str = "0c0c0c0c-28fe-4272-915d-af240c250003";
const LUKS_UUID: &str = "1c1c1c1c-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
const ROOT: &str = "5b111213-1415-1617-1819-1a1b1c1d1e1f";
pub(super) const BOOT: &str = "78111213-1415-1617-1819-1a1b1c1d1e1f";
const DATA: &str = "0b111213-1415-1617-1819-1a1b1c1d1e1f";
pub(super) const BACKUP: &str = "f9111213-1415-1617-1819-1a1b1c1d1e1f";
/// `misc::sample::swap`'s UUID.
pub(super) const SWAP: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
pub(super) const ESP_ID: u32 = 0xc5cd_29d5;
/// kylin-vg's UUID, as device-mapper writes it.
const VG: &str = "KyLnVG0000111122223333444455555a";
/// The crypttab bs1-adopt leaves (family D), and the installer's.
const CRYPTTAB_D: &str = "nvme0n1p3_crypt\tPARTUUID=0c0c0c0c-28fe-4272-915d-af240c250003\tnone\tluks,keyscript=/usr/local/lib/backshot1/unlock-key\n";

/// A LUKS2 header as 10partition-efi's luksFormat makes it on openKylin
/// (`-c sm4-xts-plain64 -h sha256 -s 256`, cryptsetup 2.8's argon2id): one
/// keyslot, no token, no persistent flag, 512-byte sectors.
fn luks2_sm4(uuid: &str) -> Vec<u8> {
    let mut img = luks::sample::luks2(uuid, "");
    let json = r#"{"keyslots":{"0":{"type":"luks2","key_size":32,"af":{"type":"luks1","stripes":4000,"hash":"sha256"},"area":{"type":"raw","offset":"32768","size":"258048","encryption":"sm4-xts-plain64","key_size":32},"kdf":{"type":"argon2id","time":4,"memory":1048576,"cpus":4,"salt":"c2FsdA=="}}},"tokens":{},"segments":{"0":{"type":"crypt","offset":"16777216","size":"dynamic","iv_tweak":"0","encryption":"sm4-xts-plain64","sector_size":512}},"digests":{"0":{"type":"pbkdf2","keyslots":["0"],"segments":["0"],"hash":"sha256","iterations":129774,"salt":"eA==","digest":"eA=="}},"config":{"json_size":"12288","keyslots_size":"16744448"}}"#;
    for off in [0usize, 16384] {
        let area = &mut img[off + 4096..off + 16384];
        area.fill(0);
        area[..json.len()].copy_from_slice(json.as_bytes());
    }
    luks::sample::seal(&mut img);
    img
}

/// `ext::sample`'s ext4 with LABEL and UUID's first byte FIRST.
pub(super) fn ext4(label: &str, first: u8) -> Vec<u8> {
    let mut i = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, label);
    i[1024 + 104] = first;
    i
}

/// kylin-vg's metadata: one PV (the LUKS mapping), LVs root, data, backup
/// and swap, in that order (10partition-efi's lvcreates).
fn vg_text() -> String {
    let lv = |name: &str, id: &str, start: u32, count: u32| {
        format!(
            "\n{name} {{\nid = \"{id}\"\nstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\nflags = []\ncreation_time = 1797079570\ncreation_host = \"openkylin\"\nsegment_count = 1\n\nsegment1 {{\nstart_extent = 0\nextent_count = {count}\n\ntype = \"striped\"\nstripe_count = 1\n\nstripes = [\n\"pv0\", {start}\n]\n}}\n}}\n"
        )
    };
    format!(
        "kylin-vg {{\nid = \"KyLnVG-0000-1111-2222-3333-4444-55555a\"\nseqno = 5\nformat = \"lvm2\"\nstatus = [\"RESIZEABLE\", \"READ\", \"WRITE\"]\nflags = []\nextent_size = 8192\nmax_lv = 0\nmax_pv = 0\nmetadata_copies = 0\n\nphysical_volumes {{\n\npv0 {{\nid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\ndevice = \"/dev/mapper/nvme0n1p3_crypt\"\n\nstatus = [\"ALLOCATABLE\"]\nflags = []\ndev_size = 200000\npe_start = 2048\npe_count = 24\n}}\n}}\n\nlogical_volumes {{\n{}{}{}{}}}\n}}\n",
        lv("root", "r00t00-aaaa-bbbb-cccc-dddd-eeee-ffffff", 0, 10),
        lv("data", "d4t400-aaaa-bbbb-cccc-dddd-eeee-ffffff", 10, 6),
        lv("backup", "b4ckup-aaaa-bbbb-cccc-dddd-eeee-ffffff", 16, 4),
        lv("swap", "sw4p00-aaaa-bbbb-cccc-dddd-eeee-ffffff", 20, 4),
    )
}

/// openKylin 3.0 SP1 as the bootstrap installs it on the A100 and
/// rehearsal twelve booted it (docs/design/openkylin.md, "The installed
/// system", "The layout on the A100", "The fstab a live session writes"),
/// in small, after bs1-adopt (family D): GPT with the ESP (vfat `ESP`), an
/// ext4 /boot (`SYSBOOT`) and LUKS2 sm4-xts-plain64 opened as
/// `nvme0n1p3_crypt`, the PV of kylin-vg (root, data, backup, swap).  The
/// root LV is ostree's physical root at /sysroot: two deployments of one
/// commit under ostree/deploy/openkylin (.1 booted, the default), kylin's
/// overlays in ostree/pkgs, /var the LV's top-level var; `/` the booted
/// deployment, /etc, /usr and /var/lib kylin's overlays; /data the data LV
/// with /home and /root bound from it; /backup noauto.  GRUB (no shim) in
/// EFI/openkylin, /boot/loader -> loader.0 with ostree-1.conf and
/// ostree-2.conf, kylin's ostree-aware update-initramfs, dpkg's database.
pub(super) fn openkylin_tree() -> Tree {
    use crate::efi::GLOBAL;
    let (c, b, k) = (CSUM, BOOTCSUM, KV);
    let t = Tree::new("scn-openkylin3");
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "0c0c0c0c-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 2048, 34815, 0, "EFI"),
                (LINUX, BOOT_PART, 34816, 67583, 0, "boot"),
                (LINUX, P3_PART, 67584, 204_766, 0, "SYSROOT"),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, ESP_ID, "ESP"));
    put(&mut img, 34816, &ext4("SYSBOOT", 0x78));
    put(&mut img, 67584, &luks2_sm4(LUKS_UUID));
    let pv = lvm::sample::pv_with(512, 1 << 20, &vg_text());
    let hex = LUKS_UUID.replace('-', "");
    t.file("/etc/os-release", crate::osrel::tests::OPENKYLIN3)
        .file("/usr/lib/os-release", crate::osrel::tests::OPENKYLIN3)
        .disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 34816, 32768, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 67584, 137_183, &img)
        .file("/sys/block/nvme0n1/device/model", "QEMU NVMe Ctrl\n")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .symlink(
            &format!("/dev/disk/by-partuuid/{ESP_PART}"),
            "../../nvme0n1p1",
        )
        .symlink(
            &format!("/dev/disk/by-partuuid/{BOOT_PART}"),
            "../../nvme0n1p2",
        )
        .symlink(
            &format!("/dev/disk/by-partuuid/{P3_PART}"),
            "../../nvme0n1p3",
        )
        .disk("dm-0", "253:0", &pv, 512)
        .file("/sys/block/dm-0/dm/name", "nvme0n1p3_crypt\n")
        .file(
            "/sys/block/dm-0/dm/uuid",
            format!("CRYPT-LUKS2-{hex}-nvme0n1p3_crypt\n"),
        )
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .symlink("/dev/mapper/nvme0n1p3_crypt", "../dm-0");
    for (i, (lv, id, image)) in [
        ("root", "r00t00", ext4("SYSROOT", 0x5b)),
        ("data", "d4t400", ext4("DATA", 0x0b)),
        ("backup", "b4ckup", ext4("KYLIN-BACKUP", 0xf9)),
        ("swap", "sw4p00", misc::sample::swap(16, "SWAP")),
    ]
    .into_iter()
    .enumerate()
    {
        let dm = format!("dm-{}", i + 1);
        t.disk(&dm, &format!("253:{}", i + 1), &image, 512)
            .file(
                &format!("/sys/block/{dm}/dm/name"),
                format!("kylin--vg-{lv}\n"),
            )
            .file(
                &format!("/sys/block/{dm}/dm/uuid"),
                format!("LVM-{VG}{id}aaaabbbbccccddddeeeeffffff\n"),
            )
            .file(&format!("/sys/block/{dm}/slaves/dm-0"), "")
            .file(&format!("/sys/block/dm-0/holders/{dm}"), "")
            .symlink(&format!("/dev/mapper/kylin--vg-{lv}"), &format!("../{dm}"));
    }
    let dep = |n: u32| format!("/ostree/deploy/openkylin/deploy/{c}.{n}");
    let ovl = format!("/root/sysroot/ostree/pkgs/ovl-{c}.1");
    let overlay = |what: &str, sub: &str| {
        format!(
            "lowerdir={ovl}/{what}-ovl/{what}-upper{sub}:{ovl}/{what}-ovl/{what}-lower{sub}:/root/{what}{sub},upperdir={ovl}/{what}-ovl/{what}-tmpupper{sub},workdir={ovl}/{what}-ovl/{what}-work{sub},uuid=on"
        )
    };
    let mountinfo = format!(
        "24 1 253:1 {d1} / rw,relatime shared:1 - ext4 /dev/mapper/kylin--vg-root rw
25 24 253:1 {d1}/usr /usr ro,relatime shared:2 - ext4 /dev/mapper/kylin--vg-root rw
26 25 0:30 / /usr rw,relatime shared:3 - overlay overlay rw,{usr}
27 24 253:1 / /sysroot rw,relatime shared:4 - ext4 /dev/mapper/kylin--vg-root rw
28 24 253:1 /var /var rw,relatime shared:5 - ext4 /dev/mapper/kylin--vg-root rw
29 28 0:31 / /var/lib rw,relatime shared:6 - overlay overlay rw,{varlib}
30 24 0:32 / /etc rw,relatime shared:7 - overlay overlay rw,{etc}
31 24 0:5 / /dev rw,nosuid,relatime shared:8 - devtmpfs udev rw
32 24 253:2 / /data rw,relatime shared:9 - ext4 /dev/mapper/kylin--vg-data rw
33 24 253:2 /home /home rw,relatime shared:10 - ext4 /dev/mapper/kylin--vg-data rw
34 24 253:2 /root /root rw,relatime shared:11 - ext4 /dev/mapper/kylin--vg-data rw
35 24 259:2 / /boot rw,relatime shared:12 - ext4 /dev/nvme0n1p2 rw
36 35 259:1 / /boot/efi rw,relatime shared:13 - vfat /dev/nvme0n1p1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro
",
        d1 = dep(1),
        usr = overlay("usr", ""),
        varlib = overlay("var", "/lib"),
        etc = overlay("etc", ""),
    );
    let fstab = format!(
        "# /etc/fstab: static file system information.\n#\n# /dev/mapper/kylin--vg-root LABEL=SYSROOT\nUUID={ROOT}\t/         \text4      \trw,relatime\t0 1\n\n# /dev/nvme0n1p2 LABEL=SYSBOOT\nUUID={BOOT}\t/boot     \text4      \trw,relatime\t0 0\n\n# /dev/nvme0n1p1 LABEL=ESP\nUUID=C5CD-29D5      \t/boot/efi \tvfat      \trw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro\t0 0\n\n# /dev/mapper/kylin--vg-backup LABEL=KYLIN-BACKUP\nUUID={BACKUP}\t/backup     \text4     \tnoauto     \t0 0\n\n# /dev/mapper/kylin--vg-swap LABEL=SWAP\nUUID={SWAP}\tnone      \tswap      \tdefaults  \t0 0\n\nUUID={DATA}     \t/data     \tnone     \trw,relatime     \t0 0\n/data/home     \t/home     \tnone     \tdefaults,bind     \t0 0\n/data/root     \t/root     \tnone     \tdefaults,bind     \t0 0\n"
    );
    let bls = |n: u32, ser: u32, other: u32| {
        format!(
            "title openkylin v3.0sp1 community amd64\nversion {n}\noptions root=UUID={ROOT} rw ostree=/ostree/boot.0/openkylin/{b}/{ser}\nlinux /ostree/openkylin-{b}/vmlinuz-{k}\ninitrd /ostree/openkylin-{b}/initramfs-{k}.img\naboot {}/usr/lib/ostree-boot/aboot.img\nabootcfg {}/usr/lib/ostree-boot/aboot.cfg\n",
            dep(other),
            dep(other)
        )
    };
    let dpkg: String = [
        ("grub-efi-amd64", "2.12-ok5.12"),
        ("grub-efi-amd64-bin", "2.12-ok5.12"),
        ("grub-common", "2.12-ok5.12"),
        ("efibootmgr", "18-ok2"),
        ("initramfs-tools", "0.150ok3.10"),
        ("cryptsetup", "2:2.8.4-1ok10"),
        ("cryptsetup-bin", "2:2.8.4-1ok10"),
        ("cryptsetup-initramfs", "2:2.8.4-1ok10"),
        ("lvm2", "2.03.31-ok1"),
        ("e2fsprogs", "1.47.2-ok3"),
        ("dosfstools", "4.2-ok1"),
        ("ostree", "2024.5-1ok22update6"),
        ("linux-image-7.0.0-4-generic", "7.0.0-4.4"),
    ]
    .iter()
    .map(|(p, v)| {
        format!("Package: {p}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n")
    })
    .collect();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let sysroot = |p: &str| format!("/sysroot{p}");
    t.file("/proc/self/mountinfo", mountinfo)
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/dm-4 partition 9617404 0 -2\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/ostree/openkylin-{b}/vmlinuz-{k} root=UUID={ROOT} rw ostree=/ostree/boot.0/openkylin/{b}/0 quiet splash loglevel=0 systemd.unified_cgroup_hierarchy=1 psi=1\n"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "okytest\n")
        .file("/run/ostree-booted", "")
        .file("/etc/fstab", &fstab)
        .file("/etc/crypttab", CRYPTTAB_D)
        .file("/etc/ostree-release", "version=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR=`( . /etc/os-release; echo ${NAME:-openKylin} ) 2>/dev/null || echo openKylin`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash loglevel=0  systemd.unified_cgroup_hierarchy=1 psi=1\"\nGRUB_DISABLE_OS_PROBER=false\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=dep\nCOMPRESS=zstd\n")
        .file("/usr/sbin/update-initramfs", "#!/bin/sh\nif [ -e /etc/ostree-release ] && [ -d /boot/ostree ]; then\n\tBOOTDIR=\"/boot/ostree/${osname}-${bootcsum}\"\nfi\n")
        .file("/var/lib/dpkg/status", dpkg)
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/usr/local/lib/backshot1/unlock-key", "#!/bin/sh\n")
        // The physical root: the repository, both deployments with their
        // etc, kylin's overlay layers (the installer's crypttab in
        // etc-lower, bs1-adopt's in etc-tmpupper), the top-level var.
        .file(&sysroot("/ostree/repo/config"), "[core]\nrepo_version=1\nmode=bare\n")
        .file(&sysroot("/ostree/repo/objects/03/ce65e1429cd57bf8e169ef1eb52ede93040a1cc054cf160b1d1f8dafb5b3a2.file"), "x")
        .file(&sysroot(&format!("{}/etc/fstab", dep(0))), "")
        .file(&sysroot(&format!("{}/etc/fstab", dep(1))), "")
        .file(&sysroot(&format!("{}/usr/etc/default/grub", dep(1))), "")
        .file(&sysroot(&format!("{}.origin", dep(0))), "[origin]\nrefspec=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n")
        .file(&sysroot(&format!("{}.origin", dep(1))), "[origin]\nrefspec=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n")
        .file(&sysroot(&format!("/ostree/pkgs/ovl-{c}.1/etc-ovl/etc-lower/crypttab")), "nvme0n1p3_crypt PARTUUID=0c0c0c0c-28fe-4272-915d-af240c250003 none luks\n")
        .file(&sysroot(&format!("/ostree/pkgs/ovl-{c}.1/etc-ovl/etc-tmpupper/crypttab")), CRYPTTAB_D)
        .dir(&sysroot(&format!("/ostree/pkgs/ovl-{c}.0/etc-ovl/etc-lower")))
        .dir(&sysroot("/ostree/deploy/openkylin/var"))
        .dir(&sysroot("/var/log"))
        .dir(&sysroot("/var/lib"))
        // /backup's mount point, which 16copy-basic-filesystem makes in
        // the physical root too (`mkdir $new_root/sysroot/backup`); /data's
        // it makes in the deployment only.
        .dir(&sysroot("/backup"))
        .dir(&sysroot("/boot"))
        .symlink(&sysroot("/ostree/boot.0"), "boot.0.1")
        .symlink(&sysroot(&format!("/ostree/boot.0.1/openkylin/{b}/0")), &format!("../../../deploy/openkylin/deploy/{c}.1"))
        .symlink(&sysroot(&format!("/ostree/boot.0.1/openkylin/{b}/1")), &format!("../../../deploy/openkylin/deploy/{c}.0"))
        // /boot and the ESP.
        .symlink("/boot/boot", ".")
        .symlink("/boot/loader", "loader.0")
        .file("/boot/loader.0/entries/ostree-1.conf", bls(1, 1, 0))
        .file("/boot/loader.0/entries/ostree-2.conf", bls(2, 0, 1))
        .file("/boot/loader.0/grub.cfg", "insmod blscfg\nblscfg\n")
        .symlink("/boot/grub/grub.cfg", "../loader/grub.cfg")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(&format!("/boot/ostree/openkylin-{b}/vmlinuz-{k}"), vec![b'k'; 19])
        .file(&format!("/boot/ostree/openkylin-{b}/initramfs-{k}.img"), vec![b'i'; 24])
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/initrd.img-{k}"), vec![b'j'; 23])
        .file("/boot/efi/EFI/openkylin/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![2u8; 400])
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0002"),
            efi_load_option(
                "openkylin",
                1,
                2048,
                32768,
                ESP_PART,
                "\\EFI\\openkylin\\grubx64.efi",
            ),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    t
}

/// The dump of `openkylin_tree`.
pub(crate) fn openkylin_dump() -> Value {
    run(&openkylin_tree(), true, FakeRunner::default())
}

/// load's plan of V onto nvme1n1, an `NVMe` disk as the source's (the `A100`'s
/// restore is NVMe to NVMe).
fn openkylin_plan(v: &Value, extra: &[&str]) -> Built {
    openkylin_plan_to(v, extra, "nvme1n1", Some("nvme"))
}

/// load's plan of V onto TGT, whose transport is TRANSPORT (None: not told).
pub(super) fn openkylin_plan_to(v: &Value, extra: &[&str], tgt: &str, transport: Option<&str>) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), tgt.into())],
            transports: transport
                .map(|x| (tgt.to_string(), x.to_string()))
                .into_iter()
                .collect(),
            ..Mapping::default()
        },
    )
}

/// V with the value at PATH (object keys, array indexes) set to X, a key
/// that isn't there added.
pub(super) fn with_at(v: &Value, path: &[&str], x: Value) -> Value {
    let mut v = v.clone();
    let (last, parent) = path.split_last().unwrap();
    let mut cur = &mut v;
    for k in parent {
        cur = match cur {
            Value::Obj(kv) => &mut kv.iter_mut().find(|(n, _)| n == k).unwrap().1,
            Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
            _ => panic!("{k}"),
        };
    }
    match cur {
        Value::Obj(kv) => match kv.iter_mut().find(|(n, _)| n == last) {
            Some(e) => e.1 = x,
            None => kv.push(((*last).to_string(), x)),
        },
        Value::Arr(a) => a[last.parse::<usize>().unwrap()] = x,
        _ => panic!("{last}"),
    }
    v
}

/// The index (as a path word) of the entry of V's array at PATH whose KEY
/// is WANT.
fn index_of(v: &Value, path: &[&str], key: &str, want: &str) -> String {
    arr(v, path)
        .iter()
        .position(|e| e.get(key).and_then(Value::as_str) == Some(want))
        .unwrap_or_else(|| panic!("no {key} {want} in {path:?}"))
        .to_string()
}

pub(super) fn stage(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

/// The partition stage's cipher probe script (its `sh -c` text): the first
/// step that makes `cipher-probe.img`.
fn probe_script(b: &Built) -> String {
    b.stage(Stage::Partition)
        .iter()
        .filter_map(|c| c.argv.get(2))
        .find(|a| a.contains("cipher-probe.img"))
        .cloned()
        .unwrap_or_default()
}

/// The dump: supported by its ID; kylin's ostree told by /run/ostree-booted,
/// its physical root the root LV at /sysroot; the backup tree is fstab's
/// (/, /boot, /boot/efi, /data), `/`, /usr, /var and the binds of /data
/// aliases; the SM4 LUKS2 container and kylin-vg; crypttab (bs1-adopt's,
/// read through kylin's /etc overlay) resolved to p3; boot.ostree with
/// stateroot openkylin, .1 booted, loader.0, and the ostree-aware
/// update-initramfs.
#[test]
fn openkylin_dump_reads_kylins_ostree() {
    let v = openkylin_dump();
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("openkylin", "3.0")
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let st = v.get("storage").unwrap();
    assert_eq!(s(st, &["physical_root"]), "/sysroot");
    let src: Vec<(&str, Option<&str>)> = arr(st, &["backup_sources"])
        .iter()
        .map(|x| {
            (
                x.get("path").and_then(Value::as_str).unwrap(),
                x.get("from").and_then(Value::as_str),
            )
        })
        .collect();
    assert_eq!(
        src,
        vec![
            ("/", Some("/sysroot")),
            ("/backup", None),
            ("/boot", Some("/boot")),
            ("/boot/efi", Some("/boot/efi")),
            ("/data", Some("/data"))
        ]
    );
    // /backup, fstab's noauto backup LV, with the read-only mount a backup
    // makes there (the user's decision, 2026-12-13).
    let kb = st.at(&["backup_sources", "1"]).unwrap();
    assert_eq!(s(kb, &["device"]), "dm-3");
    assert_eq!(s(kb, &["fstype"]), "ext4");
    assert_eq!(s(kb, &["source"]), "/dev/mapper/kylin--vg-backup");
    assert_eq!(s(kb, &["mount", "device"]), "/dev/mapper/kylin--vg-backup");
    assert_eq!(s(kb, &["mount", "fstype"]), "ext4");
    let cmd: Vec<&str> = arr(kb, &["mount", "command"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        cmd,
        [
            "bko-holt",
            "ro-mount",
            "/dev/mapper/kylin--vg-backup",
            "/backup"
        ]
    );
    assert!(s(kb, &["note"]).starts_with("openKylin's /backup"));
    let alias = |t: &str| {
        arr(st, &["mounts"])
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some(t))
            .and_then(|m| m.get("alias_of"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    for t in ["/", "/var"] {
        assert_eq!(alias(t).as_deref(), Some("/sysroot"), "{t}");
    }
    for t in ["/home", "/root"] {
        assert_eq!(alias(t).as_deref(), Some("/data"), "{t}");
    }
    let p3 = st.at(&["disks", "0", "partitions", "2"]).unwrap();
    assert_eq!(s(p3, &["content", "type"]), "crypto_LUKS");
    assert_eq!(s(p3, &["content", "uuid"]), LUKS_UUID);
    assert_eq!(
        s(p3, &["content", "segments", "0", "encryption"]),
        "sm4-xts-plain64"
    );
    assert!(arr(p3, &["content", "tokens"]).is_empty());
    assert_eq!(s(st, &["crypttab", "0", "name"]), "nvme0n1p3_crypt");
    assert_eq!(s(st, &["crypttab", "0", "resolves_to"]), "nvme0n1p3");
    // The key field `none`: no key file.
    assert!(st.at(&["crypttab", "0", "key_file"]).unwrap().is_null());
    let vg = st.at(&["lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "kylin-vg");
    let lvs: Vec<&str> = arr(vg, &["logical_volumes"])
        .iter()
        .map(|l| l.get("name").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(lvs, ["root", "data", "backup", "swap"]);
    let o = v.at(&["boot", "ostree"]).unwrap();
    assert_eq!(o.get("booted"), Some(&Value::Bool(true)));
    assert_eq!(s(o, &["stateroot"]), "openkylin");
    assert_eq!(
        s(o, &["booted_deployment"]),
        format!("/ostree/deploy/openkylin/deploy/{CSUM}.1")
    );
    assert_eq!(s(o, &["boot_loader"]), "loader.0");
    assert_eq!(arr(o, &["entries"]).len(), 2);
    assert_eq!(o.get("bootupd_state"), Some(&Value::Bool(false)));
    assert_eq!(o.get("update_initramfs_ostree"), Some(&Value::Bool(true)));
    // The physical root has /backup's mount point and not /data's.
    assert_eq!(
        arr(o, &["mount_points_absent"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>(),
        ["/data"]
    );
    let bo = v.get("boot").unwrap();
    assert_eq!(s(bo, &["initramfs", "generator"]), "prebuilt");
    assert_eq!(s(bo, &["initramfs", "modules"]), "dep");
    assert_eq!(s(&v, &["storage", "disks", "0", "transport"]), "nvme");
    assert_eq!(
        s(bo, &["packages", "cryptsetup-initramfs"]),
        "2:2.8.4-1ok10"
    );
    let kern = arr(bo, &["kernels", "installed"]);
    assert!(
        kern.iter().any(|x| x.get("dir").and_then(Value::as_str)
            == Some(format!("/boot/ostree/openkylin-{BOOTCSUM}").as_str())),
        "{kern:?}"
    );
}

/// load's plan onto an `NVMe` disk: no problem; SM4 tried on the rescue
/// before anything is written; the SM4 container made again by luksFormat
/// with the source's cipher, key size, sector size, keyslot cost and UUID
/// (no AES anywhere, no header copy: none was kept), kylin-vg with its
/// UUIDs, each file system with its label and UUID; fstab's tree mounted,
/// /backup too; a boot stage that remakes nothing (no chroot, no update-initramfs, no
/// grub-install), checks the loader entries, makes the openkylin NVRAM
/// entry and writes its log into the root LV's top-level /var, which the
/// running system's /var is.
#[test]
fn openkylin_plan_restores_ostree_on_luks_and_lvm() {
    let v = openkylin_dump();
    let b = openkylin_plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    for n in [
        "ostree with LUKS: the container is made again",
        "ostree with LVM: the volume groups are made again",
    ] {
        assert!(
            b.notes.iter().any(|x| x.starts_with(n)),
            "{n}: {:?}",
            b.notes
        );
    }
    let asm = stage(&b, Stage::Assemble);
    let fmt = asm
        .lines()
        .find(|l| l.starts_with("cryptsetup luksFormat "))
        .unwrap_or_else(|| panic!("{asm}"));
    for w in [
        "--type=luks2",
        "--cipher=sm4-xts-plain64",
        "--key-size=256",
        "--sector-size=512",
        "--pbkdf=argon2id",
        "--pbkdf-memory=1048576",
        "--pbkdf-parallel=4",
        "--pbkdf-force-iterations=4",
        "--hash=sha256",
        &format!("--uuid={LUKS_UUID}"),
    ] {
        assert!(fmt.split(' ').any(|x| x == w), "{w}: {fmt}");
    }
    assert!(fmt.ends_with(" /dev/nvme1n1p3"), "{fmt}");
    // The rescue's SM4 before the first wipefs: a throwaway container of
    // that cipher and key size, made, opened and closed.
    let part = stage(&b, Stage::Partition);
    let probe = part
        .find("--type=luks2 --cipher=sm4-xts-plain64 --key-size=256 --sector-size=512 --pbkdf=pbkdf2")
        .unwrap_or_else(|| panic!("{part}"));
    // A close that fails says so, apart from the cipher's message.
    let script = probe_script(&b);
    assert!(
        script.contains(" $f $n || { echo 'the rescue can'\\''t use the LUKS cipher sm4-xts-plain64 (256-bit key)")
            && script.contains("; cryptsetup close $n || { echo 'the cipher probe'\\''s mapping bko-holt-cipher-probe"),
        "{script}"
    );
    // The mount points the physical root lacks: /data made by the mount
    // stage (the root's times kept), neither made nor mounted once the boot
    // stage has run; unmounted and removed by the boot stage's last steps,
    // after its atimes are put back (the root's times kept); mounted for
    // certain before the restore.
    let ms = b.stage(Stage::Mount);
    let argv2 = |c: &Cmd| c.argv.get(2).cloned().unwrap_or_default();
    let pass = "[ ! -e /run/bko-holt/boot.done ] || [ ! -e /mnt/bko-target/ostree/repo/config ] || exit 0";
    let i = ms
        .iter()
        .position(|c| argv2(c).contains("mkdir /mnt/bko-target/data"))
        .unwrap_or_else(|| panic!("{ms:?}"));
    assert_eq!(
        argv2(&ms[i]),
        format!("{pass}; [ ! -d /mnt/bko-target/data ] || exit 0; [ -d /mnt/bko-target ] || {{ echo '/mnt/bko-target/data: its parent isn'\\''t there to make it in' >&2; exit 1; }}; r=$(mktemp) || exit 1; touch -r /mnt/bko-target \"$r\" || {{ rm -f \"$r\"; exit 1; }}; mkdir /mnt/bko-target/data; s=$?; touch -c -r \"$r\" /mnt/bko-target || s=1; rm -f \"$r\"; exit $s")
    );
    assert_eq!(&ms[i + 1].argv[..4], ["sh", "-c", &format!("{pass}; exec \"$@\""), "sh"]);
    assert_eq!(
        ms[i + 1].mount_argv().map(|a| a.join(" ")),
        Some("mount -t ext4 -o rw,relatime /dev/mapper/kylin--vg-data /mnt/bko-target/data".into())
    );
    // No plain mkdir -p of it, and every other mount point as before.
    assert!(!ms.iter().any(|c| c.argv == ["mkdir", "-p", "/mnt/bko-target/data"]), "{ms:?}");
    assert!(ms.iter().any(|c| c.argv == ["mkdir", "-p", "/mnt/bko-target/backup"]), "{ms:?}");
    assert_eq!(ms.iter().filter(|c| c.argv[0] == "sh").count(), 2, "{ms:?}");
    assert!(
        b.notes.iter().any(|n| n.starts_with("openKylin: the source's physical root has no /data (fstab mounts it on the deployment's root)")),
        "{:?}",
        b.notes
    );
    let boot = b.stage(Stage::Boot);
    let um = boot
        .iter()
        .position(|c| argv2(c) == "! mountpoint -q /mnt/bko-target/data || umount /mnt/bko-target/data")
        .unwrap_or_else(|| panic!("{boot:?}"));
    assert_eq!(
        argv2(&boot[um + 1]),
        "[ -d /mnt/bko-target/data ] && [ ! -L /mnt/bko-target/data ] || exit 0; r=$(mktemp) || exit 1; touch -r /mnt/bko-target \"$r\" || { rm -f \"$r\"; exit 1; }; rmdir /mnt/bko-target/data; s=$?; touch -c -r \"$r\" /mnt/bko-target || s=1; rm -f \"$r\"; exit $s"
    );
    // After everything that reads the tree, the atimes' put-back included
    // (its listing has /data's files: their atimes go back too); the
    // stage's last steps.
    let back = boot
        .iter()
        .position(|c| c.why.as_deref() == Some("the atimes this stage's reads changed, put back"))
        .unwrap_or_else(|| panic!("{boot:?}"));
    // The put-back lists the tree as it is then (find over the target,
    // /data's mount included) against the listing from before.
    assert!(
        boot[back].argv.iter().any(|a| a.contains("atimes-back")
            && a.contains("find /mnt/bko-target \\( -path /mnt/bko-target/dev")),
        "{:?}",
        boot[back]
    );
    assert_eq!(um, back + 1, "{boot:?}");
    assert_eq!(boot.len(), um + 2, "{boot:?}");
    assert!(
        boot.iter().take(um).any(|c| c.argv.iter().any(|a| a.contains("log-copy")))
            && boot.iter().take(um).any(|c| c.argv.iter().any(|a| a.contains("efibootmgr"))),
        "{boot:?}"
    );
    assert!(!boot.iter().any(|c| argv2(c).contains("/mnt/bko-target/backup")), "{boot:?}");
    let b = openkylin_plan(&v, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    let rs = b.stage(Stage::Restore);
    assert!(rs.iter().any(|c| c.archiver), "{rs:?}");
    assert_eq!(
        argv2(&rs[0]),
        "mountpoint -q /mnt/bko-target/data || { echo '/mnt/bko-target/data isn'\\''t mounted: the boot stage has taken it away (the source'\\''s physical root has no /data); run the mount stage again before the restore' >&2; exit 1; }"
    );
    assert!(part.find("wipefs ").is_some_and(|w| probe < w), "{part}");
    assert_eq!(part.matches("cryptsetup luksFormat").count(), 1, "{part}");
    let all = plan_text(&b);
    assert!(!all.contains("aes"), "{all}");
    assert!(!all.contains("luksHeaderRestore"), "{all}");
    assert!(all.contains("nvme0n1p3_crypt"), "{all}");
    assert!(all.contains("kylin-vg"), "{all}");
    for (label, uuid) in [
        ("SYSROOT", ROOT),
        ("DATA", DATA),
        ("KYLIN-BACKUP", BACKUP),
        ("SYSBOOT", BOOT),
    ] {
        let l = all
            .lines()
            .find(|l| l.starts_with("mke2fs ") && l.contains(&format!(" -U {uuid} ")))
            .unwrap_or_else(|| panic!("{label}: {all}"));
        assert!(
            l.contains(&format!(" -L {} ", shell_quote(label))) && l.contains(" -t ext4 "),
            "{label}: {l}"
        );
    }
    assert!(all.contains(&format!("mkswap -U {SWAP} ")), "{all}");
    // fstab's tree: the root LV at the target, /boot, the ESP, and /data,
    // whose fstab type `none` is no file system: mounted as the ext4 it is.
    // /home and /root are binds of /data's directories, not mounted.
    let m = stage(&b, Stage::Mount);
    for l in [
        "mount -t ext4 -o rw,relatime /dev/mapper/kylin--vg-root /mnt/bko-target\n",
        "mount -t ext4 -o rw,relatime /dev/nvme1n1p2 /mnt/bko-target/boot\n",
        "/dev/nvme1n1p1 /mnt/bko-target/boot/efi\n",
        "mount -t ext4 -o rw,relatime /dev/mapper/kylin--vg-data /mnt/bko-target/data\n",
        // fstab's noauto /backup: mounted for the restore, so its files
        // (backed up by the dump's mount hint) go back on the backup LV.
        "mount -t ext4 -o defaults /dev/mapper/kylin--vg-backup /mnt/bko-target/backup\n",
    ] {
        assert!(m.contains(l), "{l}: {m}");
    }
    assert!(
        !m.contains("-t none")
            && !m.contains("/mnt/bko-target/home")
            && !m.contains("/mnt/bko-target/root\n"),
        "{m}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with("fstab's /data has type none on dm-2, which isn't a bind: mounted for the restore as ext4")),
        "{:?}",
        b.notes
    );
    // Boot: nothing remade, nothing run in the restored system.
    let bt = stage(&b, Stage::Boot);
    let run: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in [
        "chroot",
        "update-initramfs",
        "mkinitramfs",
        "dracut",
        "grub-install",
        "update-grub",
        "grub-mkconfig",
        "luksAddKey",
        "luksRemoveKey",
        "lvm-devices",
    ] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    assert!(
        bt.contains("t=$(readlink -f /mnt/bko-target) || exit 1; want=loader.0;"),
        "{bt}"
    );
    assert!(
        bt.contains("--label openkylin --loader '\\EFI\\openkylin\\grubx64.efi'\n"),
        "{bt}"
    );
    assert!(
        bt.contains(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n"),
        "{bt}"
    );
}

/// What stays refused on openKylin's ostree: a crypttab key file, a
/// token's unlocking, an image without cryptroot; and LUKS or LVM on an
/// ostree system whose initramfs comes with the image.
#[test]
fn openkylin_refusals() {
    let v = openkylin_dump();
    let has = |v: &Value, want: &str| {
        let p = openkylin_plan(v, &[]).problems;
        assert!(p.iter().any(|x| x.contains(want)), "{want}: {p:?}");
    };
    let with = |path: &[&str], x: Value| with_at(&v, path, x);
    has(
        &with(
            &["storage", "crypttab", "0", "key_file"],
            Value::Str("/etc/keys/root.key".into()),
        ),
        "opens with the key file \"/etc/keys/root.key\"",
    );
    // With no key of it back, no count of the lost keyslots either.
    let keyed = with(&["storage", "crypttab", "0", "key_file"], Value::from("/etc/keys/root.key"));
    let notes = openkylin_plan(&keyed, &[]).notes;
    assert!(!notes.iter().any(|n| n.contains("keyslots a passphrase")), "{notes:?}");
    has(
        &with(
            &["storage", "crypttab", "0", "options"],
            crate::json::parse(r#"["luks", "tpm2-device=auto"]"#).unwrap(),
        ),
        "has tpm2-device=auto",
    );
    has(
        &with(
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "content",
                "tokens",
            ],
            crate::json::parse(r#"[{"type": "systemd-tpm2", "keyslots": ["0"]}]"#).unwrap(),
        ),
        "has tokens (systemd-tpm2)",
    );
    has(
        &with(&["boot", "packages", "cryptsetup-initramfs"], Value::Null),
        "no cryptsetup-initramfs",
    );
    // The image's own initramfs (Fedora's atomic desktops), or a dump from
    // before the field: LUKS and LVM refused as before.
    for x in [Value::Bool(false), Value::Null] {
        let w = with(&["boot", "ostree", "update_initramfs_ostree"], x);
        has(&w, "ostree with LUKS isn't restored unless");
        has(&w, "ostree with LVM isn't restored unless");
    }
    // An update-initramfs like kylin's on another ostree system: untested,
    // so refused as before.
    let w = with(&["os", "id"], Value::Str("fedora".into()));
    let w = with_at(&w, &["os", "version_id"], Value::Str("44".into()));
    has(
        &w,
        "ostree with LUKS isn't restored unless the system is openKylin",
    );
    has(
        &w,
        "ostree with LVM isn't restored unless the system is openKylin",
    );
    // crypttab's device by a name the restore doesn't keep: the kernel's,
    // or a link that names the hardware.
    // A device-mapper or VG path that isn't one of the layout's LVs
    // either.
    for d in [
        "/dev/nvme0n1p3",
        "/dev/disk/by-id/nvme-QEMU_NVMe_Ctrl_BKOOKYTEST-part3",
        "/dev/disk/by-path/pci-0000:00:04.0-nvme-1-part3",
        "/dev/mapper/other--vg-data",
        "/dev/kylin-vg/nothing",
        "/dev/mapper/kylin-vg-data",
    ] {
        has(
            &with(
                &["storage", "crypttab", "0", "device"],
                Value::Str(d.into()),
            ),
            &format!("crypttab's nvme0n1p3_crypt names its device as {d:?}"),
        );
    }
    // Kept: by UUID, by the partition's UUID or name (sfdisk keeps both),
    // or by a logical volume's path (vgcfgrestore keeps the names).
    for d in [
        format!("UUID={LUKS_UUID}"),
        format!("/dev/disk/by-uuid/{LUKS_UUID}"),
        format!("/dev/disk/by-partuuid/{P3_PART}"),
        "PARTLABEL=SYSROOT".to_string(),
        "/dev/disk/by-partlabel/SYSROOT".to_string(),
        "/dev/mapper/kylin--vg-data".to_string(),
        "/dev/kylin-vg/data".to_string(),
    ] {
        let p = openkylin_plan(
            &with(
                &["storage", "crypttab", "0", "device"],
                Value::Str(d.clone()),
            ),
            &[],
        )
        .problems;
        assert!(p.is_empty(), "{d}: {p:?}");
    }
    // mkinitcpio's encrypt hook with a key file of its own (FILES=): its
    // keyslot would be the temporary key's, which nothing replaces.
    let w = with(
        &["boot", "initramfs", "generator"],
        Value::Str("mkinitcpio".into()),
    );
    let w = with_at(
        &w,
        &["boot", "initramfs", "encrypt_key"],
        crate::json::parse(&format!(
            r#"{{"file": "/crypto_keyfile.bin", "present": true, "cryptdevice": ["UUID={LUKS_UUID}:nvme0n1p3_crypt"]}}"#
        ))
        .unwrap(),
    );
    has(
        &w,
        "mkinitcpio's encrypt hook opens the root container with /crypto_keyfile.bin",
    );
}

/// initramfs.conf's MODULES=dep: the restored image has the drivers of the
/// source's disk only, and nothing remakes it on ostree.  A target of the
/// source's transport passes (`NVMe` to `NVMe`, as on the `A100`; virtio-blk to
/// virtio-blk, as `HoltTest1`'s guest); another, or one whose transport
/// can't be told on either side, is refused; SATA to SATA passes with a
/// note (the controller's driver isn't in the dump).  MODULES=most is
/// never refused.
#[test]
fn openkylin_modules_dep_and_the_target_transport() {
    let v = openkylin_dump();
    let problems =
        |v: &Value, tgt: &str, tr: Option<&str>| openkylin_plan_to(v, &[], tgt, tr).problems;
    assert!(problems(&v, "nvme1n1", Some("nvme")).is_empty());
    let virtio = with_at(
        &v,
        &["storage", "disks", "0", "transport"],
        Value::Str("virtio".into()),
    );
    assert!(
        problems(&virtio, "vdb", Some("virtio")).is_empty(),
        "{:?}",
        problems(&virtio, "vdb", Some("virtio"))
    );
    for (tgt, tr, want) in [
        (
            "vdb",
            Some("virtio"),
            "(nvme0n1: nvme), and /dev/vdb is virtio",
        ),
        ("sdq", Some("sata"), "(nvme0n1: nvme), and /dev/sdq is sata"),
        (
            "sdq",
            None,
            "the transport (driver) of /dev/sdq can't be told here",
        ),
    ] {
        let p = problems(&v, tgt, tr);
        assert!(
            p.iter()
                .any(|x| x.contains("initramfs.conf has MODULES=dep") && x.contains(want)),
            "{tgt}: {p:?}"
        );
    }
    let none = with_at(&v, &["storage", "disks", "0", "transport"], Value::Null);
    let p = problems(&none, "nvme1n1", Some("nvme"));
    assert!(
        p.iter()
            .any(|x| x.contains("the dump doesn't say which transport nvme0n1 hangs off")),
        "{p:?}"
    );
    let sata = with_at(
        &v,
        &["storage", "disks", "0", "transport"],
        Value::Str("sata".into()),
    );
    let b = openkylin_plan_to(&sata, &[], "sdq", Some("sata"));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n.contains(
            "nvme0n1 and /dev/sdq are both sata, but the host controller's driver isn't in the dump"
        )),
        "{:?}",
        b.notes
    );
    let most = with_at(
        &v,
        &["boot", "initramfs", "modules"],
        Value::Str("most".into()),
    );
    assert!(problems(&most, "vdb", Some("virtio")).is_empty());
}

/// The boot stage's ostree check on openKylin's restored /boot, run: the
/// loader.0 entries (ostree-1.conf and ostree-2.conf, with kylin's aboot
/// lines) lead through boot.0 to both deployments, and their kernel and
/// initramfs are in the bootcsum directory.
#[cfg(target_os = "linux")]
#[test]
fn openkylin_restored_boot_checks() {
    let t = crate::testutil::TempDir::new("openkylin-check");
    let root = t.path().to_str().unwrap().to_string();
    let (c, b, k) = (CSUM, BOOTCSUM, KV);
    let mk = |p: &str| std::fs::create_dir_all(format!("{root}/{p}")).unwrap();
    let file = |p: &str, x: &str| {
        let p = format!("{root}/{p}");
        std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap()).unwrap();
        std::fs::write(p, x).unwrap();
    };
    let link = |p: &str, to: &str| {
        let p = format!("{root}/{p}");
        std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(to, p).unwrap();
    };
    for n in [0, 1] {
        mk(&format!("ostree/deploy/openkylin/deploy/{c}.{n}/etc"));
    }
    link("ostree/boot.0", "boot.0.1");
    link(
        &format!("ostree/boot.0.1/openkylin/{b}/0"),
        &format!("../../../deploy/openkylin/deploy/{c}.1"),
    );
    link(
        &format!("ostree/boot.0.1/openkylin/{b}/1"),
        &format!("../../../deploy/openkylin/deploy/{c}.0"),
    );
    link("boot/loader", "loader.0");
    for (n, ser) in [(1, 1), (2, 0)] {
        file(
            &format!("boot/loader.0/entries/ostree-{n}.conf"),
            &format!(
                "title openkylin\nversion {n}\noptions root=UUID={ROOT} rw ostree=/ostree/boot.0/openkylin/{b}/{ser}\nlinux /ostree/openkylin-{b}/vmlinuz-{k}\ninitrd /ostree/openkylin-{b}/initramfs-{k}.img\naboot /ostree/deploy/openkylin/deploy/{c}.0/usr/lib/ostree-boot/aboot.img\n"
            ),
        );
    }
    file(&format!("boot/ostree/openkylin-{b}/vmlinuz-{k}"), "k");
    file(&format!("boot/ostree/openkylin-{b}/initramfs-{k}.img"), "i");
    let out = std::process::Command::new("sh")
        .args([
            "-c",
            &crate::load::ostree::check_script(&root, Some("loader.0")),
        ])
        .output()
        .unwrap();
    let (o, e) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(out.status.success(), "{o}{e}");
    assert_eq!(
        o, "ostree: 2 loader entries, each with its kernel, initramfs and deployment\n",
        "{e}"
    );
    assert!(e.is_empty(), "{e}");
}

/// fstab's `none` on /data stays the mount's type with `rbind` or `move`,
/// and where the dump found no file system to mount on its device (swap,
/// a LUKS header, nothing): no note, no `-t ext4`.
#[test]
fn openkylin_fstab_none_left_alone() {
    let v = openkylin_dump();
    let data = index_of(&v, &["storage", "fstab"], "file", "/data");
    let dm2 = index_of(&v, &["storage", "dm_devices"], "name", "dm-2");
    let mut cases: Vec<(String, Value)> = ["rw,rbind", "move"]
        .iter()
        .map(|o| {
            (
                (*o).to_string(),
                with_at(
                    &v,
                    &["storage", "fstab", &data, "options"],
                    Value::Str((*o).into()),
                ),
            )
        })
        .collect();
    for (what, c) in [
        (
            "swap",
            r#"{"type": "swap", "usage": "other", "uuid": "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf"}"#,
        ),
        (
            "LUKS",
            r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "2c2c2c2c-6b0a-4d6c-9a2e-8f7e1d2c3b4a"}"#,
        ),
        ("null", "null"),
    ] {
        cases.push((
            what.to_string(),
            with_at(
                &v,
                &["storage", "dm_devices", &dm2, "content"],
                crate::json::parse(c).unwrap(),
            ),
        ));
    }
    for (what, w) in cases {
        let b = openkylin_plan(&w, &[]);
        let m = stage(&b, Stage::Mount);
        assert!(
            !m.contains("-t ext4 -o rw,relatime /dev/mapper/kylin--vg-data"),
            "{what}: {m}"
        );
        assert!(
            !b.notes.iter().any(|n| n.contains("has type none")),
            "{what}: {:?}",
            b.notes
        );
    }
}

/// fstab's `none` stays the mount's type on a bind line: only a device
/// line that isn't one is mounted as the file system the dump found.
#[test]
fn openkylin_fstab_none_bind_left_alone() {
    let mut v = openkylin_dump();
    let Some(Value::Arr(fstab)) = v.at(&["storage", "fstab"]).cloned() else {
        panic!("no fstab")
    };
    let fstab: Vec<Value> = fstab
        .into_iter()
        .map(|mut e| {
            if e.get("file").and_then(Value::as_str) == Some("/data") {
                if let Value::Obj(kv) = &mut e {
                    for (k, x) in kv.iter_mut() {
                        if k == "options" {
                            *x = Value::Str("rw,bind".into());
                        }
                    }
                }
            }
            e
        })
        .collect();
    if let Value::Obj(kv) = &mut v {
        for (k, st) in kv.iter_mut() {
            if k == "storage" {
                if let Value::Obj(skv) = st {
                    for (sk, x) in skv.iter_mut() {
                        if sk == "fstab" {
                            *x = Value::Arr(fstab.clone());
                        }
                    }
                }
            }
        }
    }
    let b = openkylin_plan(&v, &[]);
    let m = stage(&b, Stage::Mount);
    assert!(
        !m.contains("-t ext4 -o rw,bind /dev/mapper/kylin--vg-data"),
        "{m}"
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("has type none")),
        "{:?}",
        b.notes
    );
}

/// The dump of TREE, with --only-disk ONLY (empty: none).
fn openkylin_dump_of(t: &Tree, only: &[&str]) -> Value {
    let sys = crate::sys::Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let os = crate::osrel::read(&sys);
    let only: Vec<String> = only.iter().map(ToString::to_string).collect();
    crate::report::build_only(&sys, os.as_ref(), "2026-11-04T00:00:00Z", &only)
}

fn absent(v: &Value) -> Vec<String> {
    arr(v, &["boot", "ostree", "mount_points_absent"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// boot.ostree.mount_points_absent: the physical root's missing mount
/// points of the backup sources right on it, by what /sysroot has (/data
/// alone as the installer leaves it; none once /data is there; /backup too
/// when its directory is gone; never /boot/efi, which /boot holds).  load
/// acts on it on openKylin only: another ostree system's dump with the
/// field (made up) gets no unmount, rmdir or guard.
#[test]
fn openkylin_mount_points_absent() {
    let t = openkylin_tree();
    assert_eq!(absent(&openkylin_dump_of(&t, &[])), ["/data"]);
    t.dir("/sysroot/data");
    assert!(absent(&openkylin_dump_of(&t, &[])).is_empty());
    std::fs::remove_dir(t.p("/sysroot/data")).unwrap();
    std::fs::remove_dir(t.p("/sysroot/backup")).unwrap();
    let v = openkylin_dump_of(&t, &[]);
    assert_eq!(absent(&v), ["/backup", "/data"]);
    let l = crate::load::layout::Layout::from_json(v.clone()).unwrap();
    assert_eq!(
        crate::load::ostree::absent_mount_points(&l),
        ["/backup", "/data"]
    );
    // Deepest first, unsafe paths dropped, the field read on openKylin only.
    let w = with_at(
        &v,
        &["boot", "ostree", "mount_points_absent"],
        crate::json::parse(r#"["/data", "/a/b", "/", "/x/../y", "rel"]"#).unwrap(),
    );
    let l = crate::load::layout::Layout::from_json(w.clone()).unwrap();
    assert_eq!(crate::load::ostree::absent_mount_points(&l), ["/a/b", "/data"]);
    let f = with_at(&w, &["os", "id"], Value::Str("fedora".into()));
    let f = with_at(&f, &["os", "version_id"], Value::Str("44".into()));
    let l = crate::load::layout::Layout::from_json(f.clone()).unwrap();
    assert!(crate::load::ostree::absent_mount_points(&l).is_empty());
    let b = openkylin_plan(&f, &["--repo", "/srv/repo"]);
    for st in [Stage::Boot, Stage::Restore] {
        let x = stage(&b, st);
        assert!(!x.contains("umount /mnt/bko-target/data") && !x.contains("mountpoint -q /mnt/bko-target/data"), "{x}");
    }
    // None absent: nothing added.
    let n = with_at(&v, &["boot", "ostree", "mount_points_absent"], Value::Arr(vec![]));
    let b = openkylin_plan(&n, &["--repo", "/srv/repo"]);
    assert!(!stage(&b, Stage::Boot).contains("rmdir"), "{}", stage(&b, Stage::Boot));
    assert!(!b.notes.iter().any(|x| x.starts_with("openKylin: the source's physical root has no")));
}

/// The mount stage's steps for /data, run by sh with a directory standing
/// for the target and a file for `status::boot_marker`, `echo` for mount:
/// the directory made with the root's times kept (a mount stage run again
/// after a boot stage that failed past its rmdir, with no restore after
/// it, leaves the boot stage the restored times to save), and mounted;
/// once the boot stage has run on the restored tree, neither made nor
/// mounted (Go on's open, mount, close would leave it in the restored
/// physical root); a boot.done left from an earlier load, on a target
/// with no restored tree, made and mounted all the same.
#[test]
fn openkylin_absent_mount_point_steps_run() {
    use std::process::Command;
    let b = openkylin_plan(&openkylin_dump(), &[]);
    let ms = b.stage(Stage::Mount);
    let i = ms
        .iter()
        .position(|c| c.argv.get(2).is_some_and(|a| a.contains("mkdir /mnt/bko-target/data")))
        .unwrap_or_else(|| panic!("{ms:?}"));
    let t = Tree::new("okl-absent-run");
    t.dir("/tgt");
    let tgt = t.p("/tgt").to_string_lossy().into_owned();
    let marker = t.p("/boot.done").to_string_lossy().into_owned();
    let run = |c: &Cmd| {
        let mut a: Vec<String> = c
            .argv
            .iter()
            .map(|x| {
                x.replace("/run/bko-holt/boot.done", &marker)
                    .replace("/mnt/bko-target", &tgt)
            })
            .collect();
        if a.get(4).is_some_and(|x| x == "mount") {
            a[4] = "echo".into();
        }
        let o = Command::new(&a[0]).args(&a[1..]).output().unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    let times = || {
        let o = Command::new("stat").args(["-c", "%X %Y", tgt.as_str()]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let set = Command::new("sh")
        .args(["-c", "touch -a -d @1000000000 \"$1\" && touch -m -d @1100000000 \"$1\"", "sh", tgt.as_str()])
        .status()
        .unwrap();
    assert!(set.success());
    assert_eq!(times(), "1000000000 1100000000");
    let data = t.p("/tgt/data");
    // No boot stage yet: made, the root's times kept, then mounted.
    assert_eq!(run(&ms[i]).0, Some(0));
    assert!(data.is_dir());
    assert_eq!(times(), "1000000000 1100000000");
    let (code, out, _) = run(&ms[i + 1]);
    assert_eq!(code, Some(0));
    assert_eq!(out, format!("-t ext4 -o rw,relatime /dev/mapper/kylin--vg-data {tgt}/data\n"));
    // Run again with it there: nothing to do.
    assert_eq!(run(&ms[i]).0, Some(0));
    assert_eq!(times(), "1000000000 1100000000");
    // A boot.done left from an earlier load in the same rescue session
    // (only the restore stage removes it), on a target with no restored
    // tree yet: made and mounted all the same.
    std::fs::remove_dir(&data).unwrap();
    t.file("/boot.done", "");
    assert_eq!(run(&ms[i]).0, Some(0));
    assert!(data.is_dir());
    let (code, out, _) = run(&ms[i + 1]);
    assert_eq!(code, Some(0));
    assert_eq!(out, format!("-t ext4 -o rw,relatime /dev/mapper/kylin--vg-data {tgt}/data\n"));
    // The boot stage has run on the restored tree, and took it away:
    // neither made nor mounted.
    std::fs::remove_dir(&data).unwrap();
    t.file("/tgt/ostree/repo/config", "[core]\n");
    assert_eq!(run(&ms[i]), (Some(0), String::new(), String::new()));
    assert!(!data.exists());
    assert_eq!(run(&ms[i + 1]), (Some(0), String::new(), String::new()));
    // No parent to make it in: says so.
    std::fs::remove_file(t.p("/boot.done")).unwrap();
    std::fs::remove_dir_all(t.p("/tgt")).unwrap();
    let (code, _, err) = run(&ms[i]);
    assert_eq!(code, Some(1));
    assert!(err.contains("/tgt/data: its parent isn't there to make it in"), "{err}");
}

/// status's mount row on openKylin: /data, a mount point the physical root
/// lacks, not mounted is the tree not up until the boot stage has run on
/// the restored tree (`status::boot_marker`, and ostree's MARKER there),
/// and done after it, which took /data away; a
/// mount point the boot stage leaves (/backup) counts either way.
#[test]
fn openkylin_status_absent_mount_point_done_after_boot() {
    use crate::load::layout::Layout;
    use crate::load::status::{self, State, boot_marker};
    use crate::load::{Parsed, parse_args};
    let v = openkylin_dump();
    let points = openkylin_plan(&v, &[]).mount_points;
    assert!(points.iter().any(|p| p == "/mnt/bko-target/data"), "{points:?}");
    assert!(points.iter().any(|p| p == "/mnt/bko-target/backup"), "{points:?}");
    let t = Tree::new("okl-status");
    t.disk("nvme1n1", "259:0", &[], 512)
        .file("/sys/block/nvme1n1/size", "33554432\n");
    t.file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let mounted = |but: &[&str]| {
        let mi: String = points
            .iter()
            .filter(|p| !but.iter().any(|b| p.ends_with(b)))
            .enumerate()
            .map(|(i, p)| format!("{} 1 253:{i} / {p} rw - ext4 /dev/dm-{i} rw\n", 40 + i))
            .collect();
        t.file("/proc/self/mountinfo", mi);
    };
    let sys = crate::sys::Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let l = Layout::from_json(v).unwrap();
    let a: Vec<String> = ["l.json", "--map", "nvme0n1=nvme1n1"].map(String::from).to_vec();
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        unreachable!()
    };
    let row = || {
        let r = status::rows(&l, &o, &sys)
            .0
            .into_iter()
            .find(|r| r.0 == Stage::Mount)
            .unwrap();
        (r.1, r.2)
    };
    mounted(&[]);
    assert_eq!(row(), (State::Done, String::new()));
    mounted(&["/data"]);
    let (st, why) = row();
    assert_eq!(st, State::Partly);
    assert_eq!(why, "not mounted: /mnt/bko-target/data");
    // A boot.done left from an earlier load, with no restored tree on
    // the target: /data not mounted is still the tree not up.
    t.file(&boot_marker(), "");
    assert_eq!(row(), (State::Partly, "not mounted: /mnt/bko-target/data".to_string()));
    t.file("/mnt/bko-target/ostree/repo/config", "[core]\n");
    assert_eq!(row(), (State::Done, String::new()));
    mounted(&["/data", "/backup"]);
    assert_eq!(row().1, "not mounted: /mnt/bko-target/backup");
}

/// openKylin's noauto /backup source with --only-disk: kept when the
/// backup LV's disk is named, not when another disk is (its PV's
/// partition is then not in the dump).
#[test]
fn openkylin_backup_source_and_only_disk() {
    let t = openkylin_tree();
    let has = |v: &Value| {
        arr(v, &["storage", "backup_sources"])
            .iter()
            .any(|x| x.get("path").and_then(Value::as_str) == Some("/backup"))
    };
    assert!(has(&openkylin_dump_of(&t, &[])));
    assert!(has(&openkylin_dump_of(&t, &["nvme0n1"])));
    t.disk("sda", "8:0", &vec![0u8; 4 * MIB], 512);
    assert!(!has(&openkylin_dump_of(&t, &["sda"])));
}

/// The cipher probe: only for containers on disks being restored; the
/// LUKS2 sector size passed as luksFormat's; LUKS2 with integrity, or a
/// LUKS version that isn't 1 or 2, gets a note and no probe.
#[test]
fn openkylin_cipher_probe_cases() {
    use crate::load::commands::{cipher_probes, non_aes_ciphers};
    let v = openkylin_dump();
    let seg = ["storage", "disks", "0", "partitions", "2", "content", "segments", "0"];
    let at = |k: &'static str| {
        let mut p = seg.to_vec();
        p.push(k);
        p
    };
    let l = |v: &Value| crate::load::layout::Layout::from_json(v.clone()).unwrap();
    let (p, notes) = non_aes_ciphers(&l(&v), &|_| true);
    assert_eq!(
        (p.len(), p[0].version, p[0].cipher.as_str(), p[0].bits, p[0].sector),
        (1, 2, "sm4-xts-plain64", Some(256), Some(512))
    );
    assert!(notes.is_empty(), "{notes:?}");
    let (p, _) = non_aes_ciphers(&l(&v), &|n| n != "nvme0n1p3");
    assert!(p.is_empty());
    let w = with_at(&v, &at("sector_size"), Value::from(4096u64));
    let (p, _) = non_aes_ciphers(&l(&w), &|_| true);
    let c = cipher_probes(&p);
    assert!(
        c[0].argv[2].contains("--type=luks2 --cipher=sm4-xts-plain64 --key-size=256 --sector-size=4096 --pbkdf=pbkdf2"),
        "{:?}",
        c[0].argv
    );
    let w = with_at(&v, &at("integrity"), Value::Str("hmac(sha256)".into()));
    let (p, notes) = non_aes_ciphers(&l(&w), &|_| true);
    assert!(p.is_empty());
    assert!(notes[0].starts_with("LUKS2 on nvme0n1p3: sm4-xts-plain64 with integrity hmac(sha256): no cipher probe"), "{notes:?}");
    let w = with_at(
        &v,
        &["storage", "disks", "0", "partitions", "2", "content", "version"],
        Value::Str("2; reboot".into()),
    );
    let (p, notes) = non_aes_ciphers(&l(&w), &|_| true);
    assert!(p.is_empty());
    assert!(notes[0].contains("version \"2; reboot\", neither 1 nor 2"), "{notes:?}");
    // In the plan: the note, and no probe.
    let b = openkylin_plan(&w, &[]);
    assert!(b.notes.iter().any(|n| n.contains("neither 1 nor 2")), "{:?}", b.notes);
    assert!(probe_script(&b).is_empty());
}
