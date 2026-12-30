//! Tests of commands/restore.rs.

use super::{built_from, text};
use crate::load::commands::cmd::Cmd;
use crate::load::commands::restore::with_repo_env;
use crate::load::layout::sample;
use crate::load::{Stage, shell_quote};

/// The password in --repo's address, however that is typed, is in no line
/// nor event of the restore stage, a command or a script (third review of
/// QA 30: `# snapshot latest of ...` had a part of it): hidden by itself,
/// not looked for in the line.  The archiver is given it as it is.
#[test]
fn no_step_shows_the_repositorys_password() {
    let addresses = [
        (
            "rest:https://zelda:my Tr1f@0rce w1sdom@hyrule:8000/castle",
            "rest:https://zelda:REDACTED@hyrule:8000/castle",
        ),
        (
            "rest:https://zelda:Tr1f/0rce - it's w1sdom@hyrule/castle",
            "rest:https://zelda:REDACTED@hyrule/castle",
        ),
        (
            "rest:https://zelda:Tr1f@0rce w1sdom/7@hyrule/castle",
            "rest:https://zelda:REDACTED@hyrule/castle",
        ),
        (
            "rest:zelda:Tr1f@0rce w1sdom@hyrule:8000/castle",
            "rest:zelda:REDACTED@hyrule:8000/castle",
        ),
        (
            "rclone::smb,host=hyrule,pass=Tr1f@0rce w1sdom:castle",
            "rclone::smb,host=hyrule,pass=REDACTED",
        ),
    ];
    let dump = |guest: &str| {
        let of = env!("CARGO_MANIFEST_DIR");
        std::fs::read_to_string(format!("{of}/tests/corpus/{guest}/src.json")).unwrap()
    };
    // The restore alone, in the msdosfs wrapper, and with a shared
    // snapshot's script: how many steps have the address.
    for (layout, steps) in [
        (sample::bios_mbr(), 1),
        (dump("freebsd15"), 1),
        (dump("tumbleweed"), 2),
    ] {
        for (repo, shown) in addresses {
            let b = built_from(&layout, &["--repo", repo]);
            let stage = b.stage(Stage::Restore);
            let mut all = text(stage);
            let mut given = 0;
            for c in stage.iter().filter(|c| c.archiver) {
                let event = crate::load::jsonout::cmd_event("restore", 1, 1, c, false, None);
                all += &(event.compact() + "\n");
                let quoted = shell_quote(repo);
                given += usize::from(c.argv.iter().any(|a| a == repo || a.contains(&quoted)));
            }
            assert_eq!(given, steps, "{all}");
            for word in ["Tr1f", "0rce", "w1sdom"] {
                let line = all.lines().find(|l| l.contains(word));
                assert_eq!(line, None, "{repo}");
            }
            assert!(all.contains(&format!("# snapshot latest of {shown}, with ")));
            assert!(all.contains(&format!(" --repository {} ", shell_quote(shown))));
            assert!(all.contains(&format!("\"--repository\",\"{shown}\"")));
        }
    }
    // A script that a step writes to a file.
    for (repo, shown) in addresses {
        let step = |repo| {
            let script = format!("restic-bko -r {} check\n", shell_quote(repo));
            Cmd::write_file("/run/bko-holt/a.sh", script)
        };
        let known = with_repo_env(vec![step(repo)], &[], repo);
        assert_eq!(known[0].shell(), step(shown).shell());
        assert_eq!(known[0].stdin, step(repo).stdin);
    }
}
