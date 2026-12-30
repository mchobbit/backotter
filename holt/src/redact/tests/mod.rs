use super::*;
use crate::json::parse;

use super::spans::{
    link_serials, load_option_macs, lvm_spans, mac_spans, md_spans, user_like, uuid_spans,
};
use super::tables::{generic_qube, is_mbr_partuuid, release_label};

mod address;
mod binary;
mod collect;
mod edges;
mod forms;
mod inverse;
mod kept;
mod learned;
mod scrub;
mod shapes;

fn dump() -> Value {
    parse(
        r#"{
  "format": "bko-holt", "schema": 1,
  "host": {"hostname": "alice-laptop", "machine_id": "0427e0213c4d4e42a9c7f7cd7d18d98e"},
  "os": {"id": "debian", "version_id": "13", "name": "Debian GNU/Linux"},
  "storage": {
    "disks": [{"name": "sda", "size_bytes": 512110190592, "model": "Samsung SSD 870 EVO 500GB", "serial": "S62ANJ0R123456X",
      "wwid": "naa.5002538e40a1b2c3",
      "links": ["/dev/disk/by-id/ata-Samsung_SSD_870_EVO_500GB_S62ANJ0R123456X", "/dev/disk/by-id/wwn-0x5002538e40a1b2c3", "/dev/diskid/DISK-S62ANJ0R123456Xp1"],
      "partition_table": {"type": "gpt", "disk_guid": "DAAF2A80-57D1-4C56-92D5-90B0634A0471"},
      "partitions": [
        {"name": "sda1", "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": "56ae978f-0d70-49eb-9dd1-19b174f48d8b", "partlabel": "EFI System Partition",
         "content": {"type": "vfat", "uuid": "3051-B739", "label": "EFI"},
         "links": ["/dev/disk/by-uuid/3051-B739", "/dev/disk/by-partuuid/56ae978f-0d70-49eb-9dd1-19b174f48d8b"]},
        {"name": "sda2", "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "uuid": "aaaaaaaa-0000-0000-0000-000000000002", "partlabel": "photos",
         "content": {"type": "crypto_LUKS", "uuid": "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "label": "Photos"}}
      ]}],
    "dm_devices": [{"name": "dm-0", "dm_name": "luks-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "dm_uuid": "CRYPT-LUKS2-6c3e5f0e6b0a4d6c9a2e8f7e1d2c3b4a-luks-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a"},
                   {"name": "dm-1", "dm_name": "alice--laptop--vg-root", "dm_uuid": "LVM-Abc123DEFg4h5IJ6kl7MN8op9QR0st1uVw2XYz3abC4dE5fG6hI7jK8lM9nO0pQ1r"}],
    "lvm": {"volume_groups": [{"name": "alice-laptop-vg", "uuid": "Abc123-DEFg-4h5I-J6kl-7MN8-op9Q-R0st1u", "creation_host": "alice-laptop"}]},
    "md_arrays": [{"name": "md0", "uuid": "75f651e9:d640a5a9:c9fdc179:785e99b1", "label": "alice-laptop:0"}],
    "zfs": {"pools": [{"name": "tank", "pool_guid": 15105800815207446011, "hostid": 545037285, "hostname": "alice-laptop",
                       "datasets": [{"name": "tank/USERDATA/alice_k3j4l2", "mountpoint": "/home/alice"}]}]},
    "fstab": [{"spec": "UUID=3051-B739", "file": "/boot/efi"}, {"spec": "LABEL=Photos", "file": "/home/alice/Photos"},
              {"spec": "/dev/mapper/alice--laptop--vg-root", "file": "/"}],
    "crypttab": [{"name": "luks-6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "device": "UUID=6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "key_file": "/etc/keys/alice.key:LABEL=KEYS"}]
  },
  "boot": {"grub": {"search_uuids": ["d1a2b3c4d5e6f708"]},
           "efi": {"entries": [{"description": "UEFI PXEv4 (MAC:525400123456)", "load_option_hex": "01000000aabb8f97ae56700deb499dd119b174f48d8b5254001234560000"}]},
           "cmdline": "BOOT_IMAGE=/vmlinuz root=/dev/mapper/alice--laptop--vg-root ro quiet"}
}"#,
    )
    .unwrap()
}

fn text(v: &Value) -> String {
    v.pretty()
}

fn keys(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    fn go(v: &Value, p: &str, out: &mut Vec<String>) {
        match v {
            Value::Obj(kv) => kv.iter().for_each(|(k, x)| {
                let q = format!("{p}/{k}");
                out.push(q.clone());
                go(x, &q, out);
            }),
            Value::Arr(a) => a
                .iter()
                .enumerate()
                .for_each(|(i, x)| go(x, &format!("{p}/{i}"), out)),
            _ => {}
        }
    }
    go(v, "", &mut out);
    out
}
