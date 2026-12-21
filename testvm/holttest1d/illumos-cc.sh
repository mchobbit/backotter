# shellcheck shell=bash
# vm_illumos_cc PLATFORM, sourced by build-holt.sh and holt-e2.sh after vm-lib.sh (its vm_ssh):
# illumos alone (else nothing), write /tmp/bko-cc in the guest, gcc with each -lgcc_s turned
# into -lgcc_eh (libgcc linked statically: std's unwind crate names -lgcc_s, rustc links with
# -nodefaultlibs), and make it cargo's linker in the caller's env (the string its vm_ssh
# commands start with: CARGO_TARGET_X86_64_UNKNOWN_ILLUMOS_LINKER).  build-holt.sh's VM build
# and holt-e2.sh's native tests link through it.  Non-zero, env as it was, when the write
# fails.  Not in vm-lib.sh, which is SticTest2's and GuestTest2's plumbing and the gate loop
# layers' harness: this file, as its two callers, is no cell's input (classes.json
# policy.unmapped_ignore).

vm_illumos_cc() {
    [[ $1 == illumos ]] || return 0
    printf '%s\n' '#!/bin/sh' \
        'for a do shift; if [ "$a" = -lgcc_s ]; then set -- "$@" -lgcc_eh; else set -- "$@" "$a"; fi; done' \
        'exec gcc "$@"' | vm_ssh 'cat >/tmp/bko-cc && chmod 755 /tmp/bko-cc' || return
    env+="; CARGO_TARGET_X86_64_UNKNOWN_ILLUMOS_LINKER=/tmp/bko-cc; export CARGO_TARGET_X86_64_UNKNOWN_ILLUMOS_LINKER"
}
