//! `text`: one target over holt's parsers of command output and config
//! files, the first byte picking the parser (`ARMS`, `% ARMS.len()`), the
//! rest its text.  The private ones (`pub(crate)`: blockdev, boot and its
//! packages, slackware, abroot, ostree, transactional, sysupdate, steamos,
//! store, qubes, zfs_be, zfsbootmenu, arch, keyboard, tz, boot::ugrd,
//! stick's settings, ovlorigin's pairs) come through
//! the overlay; without it their arms run nothing.  Oracle: no panic, no
//! hang, no allocation past libFuzzer's limit.

use crate::finding::Verdict;
use crate::util::text as lossy;
use std::hint::black_box;

/// An arm: its name, and the parser over the text (invalid UTF-8
/// replaced) and the raw bytes (for the binary readers among them).
type Arm = (&'static str, fn(&str, &[u8]));

fn d<T: std::fmt::Debug>(t: T) {
    black_box(format!("{t:?}"));
}

/// Each line on its own, for the parsers that read one line.
fn lines(t: &str, f: impl Fn(&str)) {
    for l in t.lines() {
        f(l);
    }
}

/// The parsers, by arm.  Append only: an arm's number is in the seeds and
/// in the regression fixtures.
pub const ARMS: &[Arm] = &[
    ("mounts::parse_mountinfo", |t, _b| d(bko_holt::mounts::parse_mountinfo(t))),
    ("mounts::parse_fstab", |t, _b| d(bko_holt::mounts::parse_fstab(t))),
    ("mounts::parse_crypttab", |t, _b| d(bko_holt::mounts::parse_crypttab(t))),
    ("mounts::parse_swaps", |t, _b| d(bko_holt::mounts::parse_swaps(t))),
    ("mounts::parse_mdadm_conf", |t, _b| d(bko_holt::mounts::parse_mdadm_conf(t).compact())),
    ("osrel::parse", |t, _b| d(bko_holt::osrel::parse(t))),
    ("other::bsdlabel", |t, _b| {
        d(bko_holt::other::bsdlabel::parse(t));
        lines(t, |l| d(bko_holt::other::bsdlabel::parse_mount_line(l)));
    }),
    ("other::dfly", |t, _b| {
        d(bko_holt::other::dfly::parse_diskinfo(t));
        d(bko_holt::other::dfly::parse_disklabel64(t));
    }),
    ("other::geli", |t, _b| {
        d(bko_holt::other::geli::parse_list(t));
        d(bko_holt::other::geli::parse_conf(t));
    }),
    ("other::freebsd::parse_tunefs_p", |t, _b| d(bko_holt::other::freebsd::parse_tunefs_p(t))),
    ("other::labelled::parse_wedges", |t, _b| d(bko_holt::other::labelled::parse_wedges(t))),
    ("other::softraid::parse_bioctl", |t, _b| d(bko_holt::other::softraid::parse_bioctl(t))),
    ("other::illumos", |t, _b| {
        d(bko_holt::other::illumos::parse_diskinfo(t));
        d(bko_holt::other::illumos::parse_mnttab(t));
        d(bko_holt::other::illumos::parse_iostat_en(t));
    }),
    ("other::haiku", |t, _b| {
        d(bko_holt::other::haiku::parse_df(t));
        d(bko_holt::other::haiku::parse_df_wrapped(t));
        d(bko_holt::other::haiku::parse_df_volume(t, "/boot"));
    }),
    ("other::parse_diskinfo_v", |t, _b| d(bko_holt::other::parse_diskinfo_v(t))),
    ("rolog", |t, _b| {
        d(bko_holt::rolog::parse_dumpe2fs(t));
        d(bko_holt::rolog::parse_dump_super(t));
    }),
    ("xfslog::parse_logprint", |t, _b| d(bko_holt::xfslog::parse_logprint(t))),
    ("report::zfs", |t, _b| {
        d(bko_holt::report::parse_zpool_status_text(t, "rpool").map(|v| v.compact()));
    }),
    ("report::btrfs", |t, _b| {
        d(bko_holt::report::parse_btrfs_qgroups(t).iter().map(bko_holt::json::Value::compact).collect::<Vec<_>>());
        lines(t, |l| d(bko_holt::report::parse_btrfs_subvol_line(l).map(|v| v.compact())));
    }),
    ("load::target::parse_zpool_status", |t, _b| d(bko_holt::load::target::parse_zpool_status(t))),
    ("load::efidedupe::parse_verbose", |t, _b| d(bko_holt::load::efidedupe::parse_verbose(t))),
    ("load::fatset", |t, _b| {
        use bko_holt::load::fatset;
        lines(t, |l| {
            d(fatset::parse_id(l));
            d(fatset::parse_oem(l));
        });
        let args: Vec<String> = t.split_whitespace().map(str::to_string).collect();
        d(fatset::parse(&args).map(|(p, _)| p));
    }),
    ("tinyhat", |t, _b| {
        d(bko_holt::tinyhat::parse_arch_cfg(t));
        d(bko_holt::tinyhat::squashfs_pacman_dirs(t));
        d(bko_holt::tinyhat::cmdline_mode(t));
    }),
    ("snapcore", |t, _b| {
        d(bko_holt::snapcore::Env::parse(t));
        d(bko_holt::snapcore::parse_model(t));
        d(bko_holt::snapcore::changes_in_progress(t));
        d(bko_holt::snapcore::recovery_key_bytes(t).is_ok());
    }),
    ("mounts::unescape", |t, _b| d(bko_holt::mounts::unescape(t))),
    // The private parsers, through the overlay.
    ("blockdev::parse_udev*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::udev(t));
        let _ = t;
    })),
    ("boot*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            use bko_holt::fuzz_api as f;
            d(f::boot_shell_assignments(t));
            d(f::boot_grub_cfg(t));
            d(f::boot_grubenv(t));
            d(f::boot_flat_yaml(t));
        }
        let _ = t;
    })),
    ("boot::packages*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            use bko_holt::fuzz_api as f;
            d(f::dpkg_status(t));
            d(f::apk_installed(t));
            d(f::xbps_pkgdb(t));
            d(f::debconf(t));
        }
        let _ = t;
    })),
    ("boot::slackware*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::slackware_lilo(t));
        let _ = t;
    })),
    ("abroot*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            d(bko_holt::fuzz_api::abroot_master(t));
            d(bko_holt::fuzz_api::abroot_cfg(t));
        }
        let _ = t;
    })),
    ("ostree*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            d(bko_holt::fuzz_api::ostree_ini(t));
            lines(t, |l| d(bko_holt::fuzz_api::ostree_deployment(l)));
        }
        let _ = t;
    })),
    ("transactional*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::transactional_state(t));
        let _ = t;
    })),
    ("sysupdate*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            d(bko_holt::fuzz_api::sysupdate_ini(t));
            d(bko_holt::fuzz_api::sysupdate_transfer(t));
            d(bko_holt::fuzz_api::sysupdate_names(t));
        }
        let _ = t;
    })),
    ("steamos*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            use bko_holt::fuzz_api as f;
            d(f::steamos_conf(t));
            d(f::steamos_grub_cfg(t));
            d(f::steamos_partsets(t));
            d(f::steamos_compsize(t));
            d(f::steamos_bytes(_b));
        }
        let _ = t;
    })),
    ("store*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            d(bko_holt::fuzz_api::store_sexps(t));
            d(bko_holt::fuzz_api::store_manifest(t));
            d(bko_holt::fuzz_api::store_parameters(t));
        }
        let _ = t;
    })),
    ("qubes*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            d(bko_holt::fuzz_api::qubes_xml(t));
            d(bko_holt::fuzz_api::qubes_status(t));
        }
        let _ = t;
    })),
    ("zfs_be*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        if let Ok(v) = bko_holt::json::parse(t) {
            d(bko_holt::fuzz_api::zfs_be_list(&v));
        }
        let _ = t;
    })),
    ("zfsbootmenu*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::zfsbootmenu_pe(_b));
        let _ = t;
    })),
    ("arch+keyboard*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        lines(t, |l| {
            d(bko_holt::fuzz_api::arch_parse(l));
            d(bko_holt::fuzz_api::keyboard_to_xkb(l));
        });
        let _ = t;
    })),
    ("tz*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        lines(t, |l| {
            d(bko_holt::fuzz_api::tz_parse_utc(l));
            d(bko_holt::fuzz_api::tz_rule(l, &[0, 1_700_000_000, -1, i64::from(i32::MAX), 4_102_444_800]));
        });
        let _ = t;
    })),
    ("keyboard::dconf+cosmic*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::keyboard_desktop_files(_b));
        let _ = t;
    })),
    ("qubes::parse_all_status*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::qubes_all_status(t));
        let _ = t;
    })),
    ("sys::parse_df_pk*", |t, _b| overlay(t, |t| {
        lines(t, |l| d(bko_holt::sys::BootId::parse(l)));
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::sys_df_pk(t));
        let _ = t;
    })),
    // And rewrite's reading of a restored file as text: unedited, it is written back byte for byte.
    ("load::rawlist*", |t, b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        {
            d(bko_holt::fuzz_api::rawlist_parse(t));
            assert!(bko_holt::fuzz_api::rewrite_raw_keeps(b), "rewrite's Raw: decode then encode isn't the file's bytes");
        }
        let _ = (t, b);
    })),
    // Rows inventory.tsv gained after OG2-4 (appended, as every arm).
    ("easyos", |t, _b| {
        d(bko_holt::easyos::parse_cmdline(t));
        d(bko_holt::easyos::parse_pupstate(t));
        d(bko_holt::easyos::parse_specs(t));
    }),
    ("puppy", |t, _b| {
        d(bko_holt::puppy::parse_distro_specs(t));
        d(bko_holt::puppy::parse_pupstate(t));
        d(bko_holt::puppy::parse_savespec(t));
    }),
    ("load::archcap+rootmeta", |t, _b| {
        lines(t, |l| {
            d(bko_holt::load::archcap::parse(l));
            d(bko_holt::load::rootmeta::Ts::parse(l));
        });
    }),
    ("mounts::parse_dmcrypt", |t, _b| d(bko_holt::mounts::parse_dmcrypt(t))),
    ("ovlorigin", |t, b| {
        d(bko_holt::ovlorigin::parse(b));
        lines(t, |l| d(bko_holt::ovlorigin::Handle::parse_text(l)));
        if let Ok(v) = bko_holt::json::parse(t) {
            d(bko_holt::ovlorigin::Paired::from_json(&v));
            for x in v.as_array().into_iter().flatten() {
                d(bko_holt::ovlorigin::Paired::from_json(x));
            }
        }
    }),
    ("sftp::parse", |t, _b| lines(t, |l| d(bko_holt::sftp::parse(l)))),
    ("source::state::Step::from_json", |t, _b| {
        if let Ok(v) = bko_holt::json::parse(t) {
            d(bko_holt::source::state::Step::from_json(&v));
            for x in v.as_array().into_iter().flatten() {
                d(bko_holt::source::state::Step::from_json(x));
            }
        }
    }),
    ("stick::boot::parse_choice", |t, _b| {
        let (id, timeout) = t.split_once('\n').map_or((t, None), |(a, b)| (a, Some(b)));
        d(bko_holt::stick::boot::parse_choice(id, timeout));
        d(bko_holt::stick::boot::parse_choice(id, None));
    }),
    ("zimaos", |t, _b| {
        d(bko_holt::zimaos::parse_answer(t));
        d(bko_holt::zimaos::parse_cmdline(t));
    }),
    ("boot::ugrd*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::ugrd_cryptsetup(t));
        let _ = t;
    })),
    ("stick::parse_settings*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::stick_settings(_b));
        let _ = t;
    })),
    ("ovlorigin::read_pairs*", |t, _b| overlay(t, |t| {
        #[cfg(feature = "overlay")]
        d(bko_holt::fuzz_api::ovlorigin_pairs(t));
        let _ = t;
    })),
    ("mounts::parse_mount_p", |t, _b| d(bko_holt::mounts::parse_mount_p(t))),
    ("load::ufsid::parse_id", |t, _b| lines(t, |l| d(bko_holt::load::ufsid::parse_id(l)))),
];

/// An overlay arm: runs only in a build with the overlay.
fn overlay(t: &str, f: impl Fn(&str)) {
    f(t);
}

/// The arm whose name is NAME (seeds and tests name them).
pub fn arm_of(name: &str) -> Option<u8> {
    ARMS.iter().position(|a| a.0 == name).and_then(|i| u8::try_from(i).ok())
}

pub fn text(data: &[u8]) -> Verdict {
    let (a, rest) = crate::util::arm(data, ARMS.len());
    (ARMS[a].1)(&lossy(rest), rest);
    Ok(())
}
