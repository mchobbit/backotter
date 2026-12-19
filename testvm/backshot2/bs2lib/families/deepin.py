"""deepin 25's immutable system (docs/design/deepin.md; deepin25): load restores
/boot (every GRUB entry, with its kernel and initramfs), the ESP, the
deployments and their layers verbatim and runs no update-initramfs,
update-grub, grub-install or chroot (holt/src/load/deepin.rs).

- Sweep: no --reformat.  load refuses it on deepin (reformat.rs
  layout_refusal, "own_tools": "--reformat isn't built for deepin"): its
  fstab and boot configuration are deepin-immutable-ctl's, and its boot stage
  doesn't run `bko-holt rewrite`.  bs2a-20261216-0535's sweep drew two such
  cases, both tier 0 FAIL "load plan exit 4".
- Tier 0's tools are its default deployment's /usr and /etc, put together
  from its layers (bs2-host deepin_view()).
"""

from .base import Trait, no_reformat


def deepin(source, dump):
    """Whether DUMP is deepin's, as load's deepin::of() takes it: boot.deepin, or os.id."""
    return bool((dump.get("boot") or {}).get("deepin")) or (dump.get("os") or {}).get("id") == "deepin"


TRAITS = [Trait(
    name="deepin",
    matches=deepin,
    sweep=no_reformat,
)]
