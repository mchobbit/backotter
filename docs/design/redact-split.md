# Splitting `holt/src/redact.rs`

Status: done 2026-11-30 (bc093c8e..30d1445e).

## Why

`holt/src/redact.rs` is 3,539 lines: about 2,330 of code and 1,200 of tests in one `mod tests`. It does five separate jobs in one file:

1. the tables of which keys and names are identifying;
2. pattern finders for UUIDs, MACs, LVM and md forms;
3. learning the identifiers (`Collector`);
4. choosing pseudonyms (`Sealer`, the largest piece at about 670 lines);
5. rewriting and un-rewriting (`Redactor`).

The always-on scrubbing of recovery keys and passwords is mixed in with all of this.

The split is a **pure move**: no logic changes, no renames, and no change to the public paths. Everything outside imports `crate::redact::…`, and those paths stay as they are.

## Target layout

`holt/src/redact.rs` becomes the directory `holt/src/redact/`, the same shape as `holt/src/load/`. Line numbers below are today's.

| File | From (today's lines) | About | What |
|---|---|---|---|
| `redact/mod.rs` | 1-147, 2316-2333 | 170 | Module doc; `Kind`, `Entry`, `Edge`, `Sub`, `Ident`; `redact()`, `kind_key()`; `mod` lines and `pub use` re-exports |
| `redact/tables.rs` | 148-410, 432-465, 1059-1078 | 320 | `HOST_KEYS`…`TYPE_KEYS`, `WELL_KNOWN`, `GENERIC_HOSTS`, `GENERIC_LABELS`, `GENERIC_QUBES`, `GENERIC_USERS`, `STRIP_MIN`; `generic_qube`, `release_label`; `is_mbr_partuuid`, `is_blob_key`, `is_hex_blob_key`, `is_b64_key` |
| `redact/spans.rs` | 466-618, 973-1058 | 240 | Byte and pattern helpers: `is_hex`, `is_alnum`, `hex_val`, `hex_bytes`, `uuid_spans`, `lvm_spans`, `md_spans`, `mac_spans`, `load_option_macs`, `pattern_spans`, `fits`, `user_like`, `link_serials`, `strip_slice` |
| `redact/collect.rs` | 414-431, 619-972 | 370 | `Collector` and its `learn*`, `walk`, `scan` and `seal` |
| `redact/seal.rs` | 1079-1261 | 190 | `Sealer` core: `new`, `next`, `sub`, `whole`, `bin`, `entry`, `kept`, `run`, `generic_host` |
| `redact/seal_names.rs` | 1262-1508 | 250 | `impl Sealer`: `label`, `name`, `path`, `strip` (hosts, labels, users, paths) |
| `redact/seal_ids.rs` | 1509-1750 | 245 | `impl Sealer`: `uuid`, `lvm`, `hex`, `dec` (GUIDs, serials, hex and decimal ids) |
| `redact/scrub.rs` | 1751-1915 | 165 | `RECOVERY_KEY_MARK`, `scrub_recovery_keys`, `PASSWORD_MARK`, `scrub_passwords`, `scrub_passwords_as`, `contains_word` |
| `redact/redactor.rs` | 1916-2315 | 400 | `Redactor`: `index`, `text`, `value`, `bytes`, `fat_serials`, `leaks`, `summary`, plus `unredact`, `unredact_value`, `unval`, `unbytes` |
| `redact/tests/mod.rs` | 2334-2382 + shared helpers | 120 | `dump()`, `text()`, `keys()` fixtures; `mod` lines |
| `redact/tests/*.rs` | 2383-3539 | 4 x 250-350 | Topic files, as below |

The largest code file is then about 400 lines.

**Sealer:** it spans three files because Rust allows several `impl Sealer` blocks across a module's children. That divides its 670 lines along the lines its own methods already follow.

**Redactor:** it stays one file, because rewrite and un-rewrite are mirror images and read best side by side. If it grows past about 500 lines, `unredact*`/`unval`/`unbytes` can move into `redact/unredact.rs` the same way.

**Tests:** they move unchanged into topic files. The file names below are suggestions, and the exact split follows the tests' own subjects:
- `tests/collect.rs`: `stripped_strings`, `identifiers_go_everywhere_they_appear`, `spans`;
- `tests/kept.rs`: `kept_what_identifies_no_one`, `defaults_and_words_are_left_alone`, `image_labels_and_build_paths_are_kept`, and the per-distro `*_host_and_release_are_kept` and `*_labels_are_kept`;
- `tests/forms.rs`: `boot_code_keeps_its_length`, `fat_serial_in_an_esp_image`, the md and colon cases, `hostid_hex_maps_back_in_its_case`;
- `tests/inverse.rs`: `unredact_inverts_text`, `stable_and_consistent`, and the round-trip and plan-equality cases;
- `tests/scrub.rs`: the recovery-key and password tests.

## Visibility

The pieces now live in sibling modules, so private items need `pub(super)`. This exposes nothing outside `redact`.

- **Struct fields:** the fields of `Collector`, `Sealer`, `Redactor`, `Sub` and `Ident` become `pub(super)`. So do the `Edge` and `Ident` variants as used, and the free helpers.
- **Methods:** the private methods of `Sealer` and `Redactor` called from another file get `pub(super)`.
- **Public items:** what is `pub` today stays `pub`, re-exported from `mod.rs`: `Kind`, `Entry`, `Collector`, `Redactor`, `redact`, `STRIP_MIN`, `is_blob_key`, `is_b64_key`, `scrub_recovery_keys`, `scrub_passwords`, `RECOVERY_KEY_MARK`, `PASSWORD_MARK`.
- **Imports elsewhere:** the eleven or so `crate::redact::` imports in other files do not change.
- **Tests:** they keep `use super::*`-style access through `tests/mod.rs`, with `use super::super::*` or explicit `use crate::redact::{…}` lines as needed.

## Steps

Each step is one commit on main. Each is built with `cargo build` and `cargo clippy --all-targets`, and runs the existing redact tests with `cargo test --lib redact`, on one farm host via `pick-host`. Those are the same tests as today; no new ones are written.

1. **`git mv redact.rs redact/mod.rs`** with no other change. This keeps `git log --follow` history.
2. **Tests out:** move `mod tests` to `redact/tests/mod.rs` unchanged. This is the biggest single drop, about 1,200 lines.
3. **`tables.rs` and `spans.rs` out.** These are leaf code that the others only call into.
4. **`scrub.rs` out.** It is independent of the rest.
5. **`collect.rs` out.**
6. **`seal.rs`, `seal_names.rs`, `seal_ids.rs` out.**
7. **`redactor.rs` out.**
8. **Tests into topic files.**
9. **Check:** `cargo test` (the whole lib once), `rustfmt --check` on the new files, and a diff of the public API: the item list from `cargo doc`, or a grep of every `pub` before and after, must match.

Steps 2-8 each move code verbatim, adding only `use` lines and `pub(super)`. A reviewer can check one with `git diff --color-moved=dimmed-zebra`: everything should show as moved, except the added `use` and `pub(super)` lines.

## Risks and rules

- **Other sessions:** the holt re-land and the RustAudit1 holt half may touch `redact.rs`. Do this in one short window when nobody else is editing `holt/src/redact*`, and rebase any open holt work onto it afterwards. `git blame -C -C` follows the moved lines.
- **Toolchain:** Rust 1.85 or newer, edition 2024, no new dependencies. It builds on the farm only, since there is no Rust on the Mac.
- **Behaviour:** nothing changes, so no BackShot2, HoltTest or image round is needed. If a step needs more than moves, `use` lines and `pub(super)`, it stops and the change gets its own commit.
- **Rollout:** no promotion is needed, because binaries built from it are identical in behaviour. It rides the next normal bko-holt round.

## Effort

About an hour or two of agent time at High effort, plus one farm build per step. It can be done as one agent working step by step, or the steps batched into three commits (1-2, 3-7, 8-9) if a shorter history is preferred.
