# shellcheck shell=bash
# The two KDE Linux daily builds BackOtter installs, and their pinned
# SHA-256s: sourced by make-kdelinux.sh (the kdelinux and kdelinux-luks
# guests) and realworld/kdelinux-bootstrap.sh (BackShot1's A100 run and its
# QEMU rehearsal), so both install the same bytes.  V1 is installed by
# install.sh, V2 comes by systemd-sysupdate from a mirror of the sysupdate
# set (docs/design/kde-linux.md, K0).  The .efi and .erofs are also in the
# set's signed SHA256SUMS; ISO is V2's live ISO (--calamares-diff only).
# Global even when sourced from a function (declare -g: bash 4.2).
# shellcheck disable=SC2034  # (its readers use them)

V1=202611240254 V2=202611270255
declare -gA PIN=(
    [kde-linux_${V1}.efi]=e57847777a1743d8c864a88dff32e8b8c6ba624cbca02e259e3b0d277e038405
    [kde-linux_${V1}_root-x86-64.erofs]=58b8f40bbd775c2d131d9b8d691a97022964f5e8ec11373f18178646d56f14e3
    [kde-linux_${V1}_root-x86-64.caibx]=315b81a33dff861e86f9f8f99e9ed23fd32834fd9949fc9bf684d0d9730b8fb8
    [kde-linux_${V2}.efi]=e0450fd98483103b1edc424bfbd88792a813104ba50acd5fe689659db0c549c6
    [kde-linux_${V2}_root-x86-64.erofs]=ef8ad47da56c78a0a84abce7c906cbf7ed3d2fe1631352824c59b2ed20c50902
    [kde-linux_${V2}_root-x86-64.caibx]=367273c8c9c42143c21625b1fe18f11e433190f86edcbc1d7af3ede060663335
)
ISO=kde-linux_${V2}.iso
ISO_SHA256=f3e253ae84c141aa6b2f07129b34d41b3715a17be3ba66254f0060d5b9332baa
