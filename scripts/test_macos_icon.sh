#!/usr/bin/env bash
# Run on macOS with bash scripts/test_macos_icon.sh. No release credentials required.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
contents="$root/Petit Mates.app/Contents"
resources="$contents/Resources"
mkdir -p "$root/bin" "$resources"
export PATH="$root/bin:$PATH"
export ICON_TEST_DIR="$root"

cat > "$root/bin/xcodebuild" <<'SH'
#!/bin/bash
echo "Xcode $TEST_XCODE_MAJOR.0"
SH
cat > "$root/bin/sleep" <<'SH'
#!/bin/bash
echo "$1" >> "$ICON_TEST_DIR/delays"
SH
cat > "$root/bin/xcrun" <<'SH'
#!/bin/bash
set -eu
[[ $1 == actool && $2 == --compile ]]
output=$3
while [[ $1 != --output-partial-info-plist ]]; do shift; done
plist=$2
cd "$ICON_TEST_DIR"
echo "$output" >> calls
n=$(( $(wc -l < calls) ))
step=$(sed -n "${n}p" steps)
echo "Tool output $n"
echo "Tool diagnostic $n" >&2
[[ -d $output && ! -e $plist && ! -e $output/Assets.car && ! -e $output/AppIcon.icns ]]
echo "$n" > "$plist"
disconnect="*** Terminating app due to uncaught exception 'IBPlatformToolFailureException', reason: 'The tool closed the connection (AssetCatalogAgent-AssetRuntime)"
case "$step" in
    disconnect) echo "$n" > "$output/Assets.car"; echo "$disconnect" >&2; exit 255 ;;
    canceled) echo "$disconnect" >&2; exit 130 ;;
    wrong_status) echo "$disconnect" >&2; exit 65 ;;
    other) echo "Invalid icon data" >&2; exit 255 ;;
    unrelated) echo "IBPlatformToolFailureException: another failure" >&2; exit 255 ;;
    missing) echo "$n" > "$output/AppIcon.icns" ;;
    empty) echo "$n" > "$output/Assets.car"; : > "$output/AppIcon.icns" ;;
    success)
        echo "dyld: symbol missing from root" >&2
        echo "$n" > "$output/Assets.car"
        echo "$n" > "$output/AppIcon.icns"
        ;;
    *) exit 99 ;;
esac
SH
chmod +x "$root/bin/"*
export TEST_XCODE_MAJOR=26

check_icon_build() {
    local expected=$1 delays=$2 status=0 n path delay
    shift 2
    echo "Checking $*"
    printf '%s\n' "$@" > "$root/steps"
    : > "$root/calls"
    : > "$root/delays"
    # Seed a prior build to catch false successes and partial writes.
    echo old > "$resources/Assets.car"
    echo old > "$resources/AppIcon.icns"
    just _plist "$contents" > /dev/null 2>&1
    just _icns "$resources/AppIcon.icns" > "$root/log" 2>&1 || status=$?
    if [[ $status != "$expected" ]]; then
        cat "$root/log" >&2
        echo "Expected exit $expected, got $status" >&2
        exit 1
    fi
    [[ $(wc -l < "$root/calls") -eq $# ]]
    [[ $(paste -sd, "$root/delays") == "$delays" ]]
    while IFS= read -r delay; do
        grep -Fq "Retrying in $delay seconds" "$root/log"
    done < "$root/delays"
    for ((n=1; n <= $#; n++)); do
        grep -Fq "attempt $n/3" "$root/log"
        grep -Fq "Tool output $n" "$root/log"
        grep -Fq "Tool diagnostic $n" "$root/log"
    done
    while IFS= read -r path; do [[ ! -e $path ]]; done < "$root/calls"
    if (( status == 0 )); then
        [[ $(cat "$resources/Assets.car") == "$#" && $(cat "$resources/AppIcon.icns") == "$#" ]]
        [[ $(plutil -extract CFBundleIconName raw "$contents/Info.plist") == AppIcon ]]
    else
        [[ $(cat "$resources/Assets.car") == old && $(cat "$resources/AppIcon.icns") == old ]]
        if plutil -extract CFBundleIconName raw "$contents/Info.plist" >/dev/null 2>&1; then
            echo "Unexpected icon name after failure" >&2
            exit 1
        fi
    fi
}

check_icon_build 0 "" success
check_icon_build 0 2 disconnect success
check_icon_build 0 2,5 disconnect disconnect success
check_icon_build 255 2,5 disconnect disconnect disconnect
check_icon_build 255 "" other
check_icon_build 255 "" unrelated
check_icon_build 65 "" wrong_status
check_icon_build 130 "" canceled
check_icon_build 255 2 disconnect other
check_icon_build 1 2 disconnect missing
check_icon_build 1 "" empty

echo "Checking the legacy iconutil path"
rm "$resources/Assets.car" "$resources/AppIcon.icns"
: > "$root/calls"
TEST_XCODE_MAJOR=25 just _icns "$resources/AppIcon.icns" > "$root/log" 2>&1
[[ ! -s "$root/calls" && ! -e "$resources/Assets.car" && -s "$resources/AppIcon.icns" ]]
echo "All macOS icon checks passed."
