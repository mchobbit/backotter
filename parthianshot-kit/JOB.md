# The job of one ParthianShot part (N = your part's number, S = your scratchpad directory, written out in full)

Rewrite the Rust source files your first message names so that each does exactly the same but is "elegant, simple and hella human-legible": two isolated rewriters (one Medium, one High), an old/new comparison tool, planted bugs, a blind judge, combining, and one commit per changed group. Run it with the Workflow tool, by the ready script (8 to 10 agents a file; that number is intended, and the one Medium rewriter a file is the user's own choice). The script does your files ONE AFTER THE OTHER, because the user wants 8 files in progress at once over all sessions: don't run two at the same time. Work without asking.

## Set up
1. In /home/user/backotter: `git fetch origin ParthianShot`; `git checkout -B feat/parthianshot-N origin/ParthianShot`; note that commit as BASE.
2. `bash S/kit/parthianshot-kit/setup.sh S` lays out S/pipe: a clean base copy, pipeline.js, RULES.md and commit-steps.sh. Read RULES.md and the scripts before you use them. Never commit the kit.
3. Write your own attribution lines for commits (as your own instructions give them) to S/pipe/trailer.txt.
4. Check that Rust 1.95.0 works (`export RUSTUP_TOOLCHAIN=1.95.0`; rustup may install that toolchain with rustfmt and clippy). The code itself stays at the level of 1.85.

## Run
5. `Workflow({scriptPath: "S/pipe/pipeline.js", args: [your files]})`. Then end your turn; a notification comes in some hours. If it stops half way or agents fail on a usage limit, resume it with resumeFromRunId and the same args once that can work. Never SendMessage a running workflow agent.

## Check and commit, when it is done
6. `python3 S/show.py` on the task's output file shows tables, numbers and doubts. The script has an independent reviewer read the combined file against the old one; look at its findings and at what the mender did. A rewrite wins a group only if that group's behaviour is identical (the user allows good groups of a version that differs in ANOTHER group, as long as the full comparison of the combined file shows no difference; a group that differs is not repaired, it stays original), it is not over 7 % slower in two bench runs on a realistic load, and it scores at least 1 above the original; the pipeline does this, you check that it did. If a speed figure is in doubt, count instructions with `valgrind --tool=callgrind` on old and new.
7. Run each file's full comparison again yourself: in S/pipe/files/NAME/cmp, `./compare ../combo/final.rs`. Any difference: don't commit that file; report it.
8. For each file: `S/pipe/commit-steps.sh FILE PREFIX`, with PREFIX in this style: "bko-rescue: term/keys.rs", "bko-mondo: layout/x.rs", "holt: mounts.rs", "bko-backup: snap/btrfs.rs".
9. Check that each testvm/**/*.diff that applied (`git apply --check`, in an export of the tree) at BASE still applies.
10. Run the tests of the changed crates once on your committed branch: mondo and rescue whole; backup `cargo test --lib`; holt only `cargo test --lib -- FILTERS` for the changed modules and their users. Never a run of over 15 minutes in total: the user wants to be asked first above that, so narrow it. Known failure on untouched code: holt `scenarios::btrfs_two_mounts::a_dump_warns_of_files_under_a_second_mount`.
11. `git fetch`, then push feat/parthianshot-N (never force).
12. Send session_01W6sfMirbdauyjLQvRzwzUs one message with send_message: per file the table (group, three scores, winner, commit), lines of code before and after, speed, bugs planted and caught by old and new tests, old bugs found, doubts and what was not tested; then the test results and your head commit. Keep it under 50 KB. Say plainly if something failed or was skipped.
   For each group that scored at least 1 above the original but lost ONLY on speed: add a patch (git diff against your head) that puts the best such version in, with the sha256 of the resulting file and the figures, checked by the full comparison. The user may overrule.
13. Keep S/pipe/files until that session says you're done; delete build folders (target, trees) at once.

## Limits
Follow the repo's CLAUDE.md. Commit and push only on feat/parthianshot-N: never main, ParthianShot or any other branch; the first session merges. No pull request. Leave the test farm, the forks (rustic, rustic_core, restic) and mondo's C code and shell scripts alone. Restore output must not change. Source changes are made by the workflow's agents, not by you. If something needs the user's decision, tell session_01W6sfMirbdauyjLQvRzwzUs and go on with the rest.
