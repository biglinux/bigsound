#!/usr/bin/env bash
# The package's install script against a scratch root: on an upgrade, the
# links older packages left in /etc/systemd/user for units no package ships
# any more go, the others stay, and a second run changes nothing. systemctl
# is a stub that logs what it is asked; nothing outside the scratch root is
# touched.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
etc=$root/etc/systemd/user
sed "s|/etc/systemd/user|$etc|g" pkgbuild/bigsound.install >"$root/bigsound.install"
retired=(
    default.target.wants/biglinux-microphone-mic.service
    pipewire.service.wants/biglinux-microphone-mic.service
    default.target.wants/biglinux-microphone-call-source.service
    pipewire.service.wants/biglinux-microphone-call-source.service
    pipewire.service.wants/biglinux-microphone-aec.service
    default.target.wants/biglinux-microphone-aec.service
    default.target.wants/biglinux-microphone-route.service
    pipewire.service.wants/biglinux-microphone-output.service
    default.target.wants/biglinux-microphone-output.service
    default.target.wants/bigsound-daemon.service
)
kept=(
    wireplumber.service.wants/biglinux-microphone.service
    wireplumber.service.wants/bigsound-sync.service
)
for link in "${retired[@]}" "${kept[@]}"; do
    mkdir -p "$etc/${link%/*}"
    ln -s "/usr/lib/systemd/user/${link##*/}" "$etc/$link"
done
# A file an administrator put at a retired unit's path is no link of ours.
plain=pipewire.service.wants/biglinux-microphone-route.service
printf '[Service]\n' >"$etc/$plain"
# Run function $1 of the install script with the arguments pacman gives it.
hook() {
    (
        # shellcheck disable=SC2329 # called by the sourced install script
        systemctl() { printf '%s\n' "$*" >>"$root/systemctl.log"; }
        # shellcheck source=/dev/null
        source "$root/bigsound.install"
        "$@"
    )
}
upgrade() { hook post_upgrade 26.11.19-0000 "$1"; }
upgrade 26.11.18-0640
for link in "${retired[@]}"; do
    if [[ -L $etc/$link ]]; then
        printf 'not removed: %s\n' "$link" >&2
        exit 1
    fi
done
for link in "${kept[@]}"; do
    if [[ ! -L $etc/$link ]]; then
        printf 'removed: %s\n' "$link" >&2
        exit 1
    fi
done
if [[ -L $etc/$plain || ! -f $etc/$plain ]]; then
    printf 'removed: %s\n' "$plain" >&2
    exit 1
fi
before=$(find "$etc" | sort)
upgrade 26.11.18-0640
if [[ $(find "$etc" | sort) != "$before" ]]; then
    echo 'a second upgrade changed the links' >&2
    exit 1
fi
if [[ -e $root/systemctl.log && $(<"$root/systemctl.log") == *@(biglinux-microphone-@(mic|call-source|aec|route|output)|bigsound-daemon)* ]]; then
    echo 'systemctl was asked about a unit with no file' >&2
    exit 1
fi
# Past 26.11.18 a daemon's link is one a package failed to remove, and the
# units an administrator disabled since stay off.
if [[ -e $root/systemctl.log && $(<"$root/systemctl.log") == *preset* ]]; then
    echo 'an upgrade from a release without the daemon applied a preset' >&2
    exit 1
fi
daemon=$etc/default.target.wants/bigsound-daemon.service
ln -s /usr/lib/systemd/user/bigsound-daemon.service "$daemon"
upgrade 26.11.16-0000 >/dev/null
if [[ -L $daemon || $(<"$root/systemctl.log") != *'--global preset bigsound-sync.service bigsound-faults.path'* ]]; then
    echo 'an upgrade from the daemon did not enable the units that replace it' >&2
    exit 1
fi
# Without its link an administrator had disabled the daemon.
: >"$root/systemctl.log"
upgrade 26.11.16-0000 >/dev/null
if [[ $(<"$root/systemctl.log") == *bigsound-sync* ]]; then
    echo 'an upgrade from a disabled daemon enabled the units that replace it' >&2
    exit 1
fi
# Before 26.11.15 /usr/lib wanted the daemon, and a mask was the only way off.
: >"$root/systemctl.log"
ln -s /dev/null "$etc/bigsound-daemon.service"
upgrade 26.11.14-0000 >/dev/null
if [[ $(<"$root/systemctl.log") == *bigsound-sync* ]]; then
    echo 'an upgrade from a masked daemon enabled the units that replace it' >&2
    exit 1
fi
rm "$etc/bigsound-daemon.service"
# The microphone filter's unit is enabled coming from a BigSound without it,
# or where its old package had enabled it.
all='bigsound-sync.service bigsound-faults.path biglinux-microphone.service'
expect_systemctl() {
    if [[ $(<"$root/systemctl.log") != *"$1"* ]]; then
        printf 'systemctl was not asked for "%s", %s\n' "$1" "$2" >&2
        exit 1
    fi
    : >"$root/systemctl.log"
}
: >"$root/systemctl.log"
upgrade 26.11.17-0000 >/dev/null
expect_systemctl '--global preset biglinux-microphone.service' 'upgrading from a release without the microphone filter'
ln -s /usr/lib/systemd/user/biglinux-microphone.service "$etc/default.target.wants/"
upgrade 26.11.18-0640 >/dev/null
expect_systemctl '--global preset biglinux-microphone.service' "upgrading over the old package's link"
rm -f "$etc/default.target.wants/biglinux-microphone.service"
hook post_install 26.11.19-0000 >/dev/null
expect_systemctl "--global preset $all" 'installing'
hook pre_remove 26.11.19-0000 >/dev/null
expect_systemctl "--global disable $all" 'removing'
printf 'Install: %d links of retired units removed, %d others and a plain file kept, a second upgrade changes nothing, units preset only coming from an unmasked daemon\n' \
    "${#retired[@]}" "${#kept[@]}"
