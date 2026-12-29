# Libraries of others, copied here

bko-backup uses one: with a copy here it builds offline, and from this folder
alone. Its files are as published: don't edit or reformat them (`SHA256SUMS`
has the sum of each, and testvm/test2/tests/test_release_manifest.py compares
them).

## minisign-verify

| | |
|---|---|
| Version | 0.3.2, of 2026-12-10, by Frank Denis |
| Source | https://static.crates.io/crates/minisign-verify/minisign-verify-0.3.2.crate |
| SHA-256 of that file, also in crates.io's index | `beec7eed7f5c4e28fcd0d431e33deda1cc005573e05cf652d00039e7a8877075` |
| Its commit in https://github.com/jedisct1/rust-minisign-verify | 98b672329991efbed8714b3ca8850670faaeddd8 |
| Licence | MIT. Parts are from rust-crypto, with the same terms and its own copyright lines: `minisign-verify/LICENSE`. Our packages repeat it: stick/backup-package-licence.txt |

**What for:** `bko-backup verify-release` (src/release/keys.rs) checks a
release's signature with it. The user allowed it as the one outside library
(decision D8, docs/design/distribution.md): signature code of our own would be
less safe.

**What was read** (2026-12-29): all but the arithmetic of `curve25519.rs` line
by line. It has no `unsafe`, no build script, no dependency, and uses no
network, process or environment. It opens files only in `from_file`, which we
don't call. Lengths are checked before use, and bad base64 is an error, not a
panic. But for `cryptoutil.rs`, which lost its `unsafe`, the Ed25519 code is
byte for byte that of 0.2.5 (March 2026). New in 0.3 are SLH-DSA
(post-quantum) signatures, which count only for a key of that kind in
`../release-keys`.

**Why not 0.2.5:** it has `unsafe` code, and it can't check the keys that
minisign 2 makes unless told otherwise.

**To check this copy again**, in an empty folder:

```
curl -fLO https://static.crates.io/crates/minisign-verify/minisign-verify-0.3.2.crate
sha256sum minisign-verify-0.3.2.crate          # the sum above
tar -xf minisign-verify-0.3.2.crate
diff -r minisign-verify-0.3.2 REPO/backup/vendor/minisign-verify && echo the same
```

**A newer version:** do the same with it, read what changed, replace the
folder whole, make `SHA256SUMS` again (in this folder:
`find minisign-verify -type f | LC_ALL=C sort | xargs sha256sum >SHA256SUMS`),
and change this page, `../Cargo.lock` and the licence text if they differ.
