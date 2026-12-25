#!/usr/bin/env bash
# The package's install script against a scratch root: on an upgrade, the
# links older packages left in /etc/systemd/user for units no package ships
# any more go, the others stay, and a second run changes nothing. Then
# scripts/install.sh into a scratch home, over stand-in builds: the
# microphone filter comes along. systemctl, cargo and sudo are stubs that log
# what they are asked; nothing outside the scratch root is touched.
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

# scripts/install.sh for a person: the stand-ins take the place of the build,
# which a stub cargo skips. The stubs are exported functions, not files on
# PATH: bash skips a file on a noexec mount, such as /tmp when TMPDIR is
# unset, and runs the next cargo, systemctl or sudo it finds.
home=$root/home built=$root/target/release
mkdir -p "$home" "$built"
for name in bass clarity space cross eq loud; do
    : >"$built/libbig_$name.so"
done
for program in bigsound bigsound-app biglinux-microphone-cli biglinux-microphone-probe; do
    : >"$built/$program"
done
export stubs_log=$root/stubs.log
cargo() { printf '%s\n' "cargo $*" >>"$stubs_log"; }
systemctl() { printf '%s\n' "systemctl $*" >>"$stubs_log"; }
sudo() { printf '%s\n' "sudo $*" >>"$stubs_log"; }
export -f cargo systemctl sudo
bash -c 'cargo stub-check; systemctl stub-check; sudo stub-check' || :
if [[ $(<"$stubs_log") != $'cargo stub-check\nsystemctl stub-check\nsudo stub-check' ]]; then
    echo 'a stub did not answer: the real program would run' >&2
    exit 1
fi
HOME=$home CARGO_TARGET_DIR=$root/target scripts/install.sh >"$root/install.log"
units=$home/.config/systemd/user
for file in .local/bin/biglinux-microphone-cli .local/bin/biglinux-microphone-probe \
    .local/share/wireplumber/scripts/biglinux/echo-cancel-routing.lua \
    .local/share/wireplumber/scripts/biglinux/output-filter-not-default.lua \
    .config/wireplumber/wireplumber.conf.d/60-biglinux-echo-cancel-routing.conf \
    .config/wireplumber/wireplumber.conf.d/60-biglinux-output-filter-not-default.conf \
    .config/pipewire/pipewire.conf.d/60-bigsound-capture-loop.conf \
    .config/pipewire/pipewire-pulse.conf.d/60-bigsound-keep-microphone-volume.conf; do
    if [[ ! -f $home/$file ]]; then
        printf 'install.sh left out %s\n' "$file" >&2
        exit 1
    fi
done
for unit in biglinux-microphone.service biglinux-microphone-agc.service; do
    if [[ $(<"$units/$unit") != *'ExecStart="%h/.local/bin/biglinux-microphone-cli" '* ]]; then
        printf '%s does not run the copy in ~/.local/bin\n' "$unit" >&2
        exit 1
    fi
done
for enabled in 'bigsound-sync.service biglinux-microphone.service' '--now bigsound-faults.path'; do
    if [[ $(<"$stubs_log") != *"systemctl --user enable --quiet $enabled"* ]]; then
        printf 'install.sh did not enable %s\n' "$enabled" >&2
        exit 1
    fi
done
# BigSound's own part: the six plugins, the head models, the graph with
# every path filled in, the search path, and its units on the copy.
for name in bass clarity space cross eq loud; do
    if [[ ! -f $home/.local/lib/ladspa/big_$name.so ]]; then
        printf 'install.sh left out big_%s.so\n' "$name" >&2
        exit 1
    fi
done
if ! compgen -G "$home/.local/share/bigsound/hrir/*.wav" >/dev/null \
    || [[ ! -f $home/.local/share/bigsound/hrir/NOTICE ]]; then
    echo 'install.sh left out the head models' >&2
    exit 1
fi
graph=$home/.config/wireplumber/wireplumber.conf.d/80-bigsound.conf
if [[ ! -f $graph ]] || grep -q '__BIG' "$graph"; then
    echo 'install.sh left 80-bigsound.conf out or a path in it unfilled' >&2
    exit 1
fi
# LADSPA_PATH replaces PipeWire's own search path: the system's plugins stay in it.
generator=/usr/lib/systemd/user-environment-generators/30-systemd-environment-d-generator
searched=$(env -i HOME="$home" "$generator" | sed -n 's/^LADSPA_PATH=//p')
if [[ $searched != "$home/.local/lib/ladspa:"*:/usr/lib/ladspa:* ]]; then
    printf 'install.sh sets the plugins search path to "%s"\n' "$searched" >&2
    exit 1
fi
for unit in bigsound-sync.service bigsound-faults.service; do
    if [[ $(<"$units/$unit") != *'ExecStart="%h/.local/bin/bigsound" '* ]]; then
        printf '%s does not run the copy in ~/.local/bin\n' "$unit" >&2
        exit 1
    fi
done
# What it prints to uninstall leaves a person's own profile and nothing of
# BigSound's; the caches belong to the desktop.
own=$home/.config/bigsound/profiles/99-user-mine.json
: >"$own"
sed -e '1,/^To uninstall everything:$/d' -e $'s/\e\\[[0-9;]*m//g' "$root/install.log" >"$root/uninstall.sh"
HOME=$home bash -eu "$root/uninstall.sh"
if [[ $(grep '^sudo ' "$stubs_log") != $'sudo stub-check\nsudo rm -f /etc/alsa/conf.d/70-bigsound-surround.conf' ]]; then
    printf 'the commands ask sudo for more than the ALSA file:\n%s\n' "$(grep '^sudo ' "$stubs_log")" >&2
    exit 1
fi
left=$(find "$home" -type f ! -name '*.cache')
if [[ $left != "$own" ]]; then
    printf 'the uninstall commands leave:\n%s\n' "$left" >&2
    exit 1
fi
echo 'Source install: the microphone filter installed with BigSound, its units on the copy in ~/.local/bin, and uninstalled whole'
