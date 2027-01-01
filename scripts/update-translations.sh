#!/usr/bin/env bash
# The messages of the window (crates/gtk-app/po) and of the Plasma applet and
# the voice filter's output (microphone/po).
#
#   update-translations.sh          refresh the templates and the catalogs
#   update-translations.sh --check  change nothing; exit 1 when a template or
#                                   a catalog is behind the code
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# extract TEMPLATE PROJECT: the messages of the files on standard input, with
# the xgettext options that follow.
extract() {
    local template=$1 project=$2
    shift 2
    LC_ALL=C sort | xgettext --files-from=- --from-code=UTF-8 --add-location=file \
        --package-name="$project" --copyright-holder='BigLinux Team' \
        --msgid-bugs-address=https://github.com/biglinux/bigsound/issues \
        --output="$template" --join-existing "$@"
}

touch "$work/bigsound.pot" "$work/biglinux-microphone.pot"
find crates/gtk-app/src -name '*.rs' |
    extract "$work/bigsound.pot" BigSound --language=Rust \
        --keyword=tr --keyword=n --keyword=counted:1,2
echo crates/gtk-app/data/com.bigcommunity.BigSound.metainfo.xml |
    extract "$work/bigsound.pot" BigSound
find microphone/applet -name '*.qml' |
    extract "$work/biglinux-microphone.pot" BigSound --language=JavaScript --keyword=i18nd:2
echo crates/biglinux-microphone/src/pipeline/voice_filter.rs |
    extract "$work/biglinux-microphone.pot" BigSound --language=Rust --keyword=dgettext:2

behind=0
for template in crates/gtk-app/po/bigsound.pot microphone/po/biglinux-microphone.pot; do
    extracted="$work/${template##*/}"
    if ! diff -q <(grep -v '^"POT-Creation-Date' "$template") \
        <(grep -v '^"POT-Creation-Date' "$extracted") >/dev/null; then
        if [[ ${1-} == --check ]]; then
            printf '%s: behind the code; run scripts/update-translations.sh\n' "$template" >&2
            behind=1
        else
            cp "$extracted" "$template"
        fi
    fi
    for catalog in "${template%/*}"/*.po; do
        if [[ ${1-} != --check ]]; then
            msgmerge --quiet --no-location --backup=none --update "$catalog" "$template"
            msgattrib --no-obsolete --output-file="$catalog" "$catalog"
        fi
        msgfmt --check --output-file=/dev/null "$catalog"
        msgcmp --use-untranslated --use-fuzzy "$catalog" "$template" || behind=1
        incomplete=$(msgattrib --untranslated "$catalog")$(msgattrib --only-fuzzy "$catalog")
        if [[ -n $incomplete ]]; then
            printf '%s: messages without a reviewed translation\n' "$catalog" >&2
            behind=1
        fi
    done
done
if [[ ${1-} == --check ]]; then
    exit "$behind"
fi
