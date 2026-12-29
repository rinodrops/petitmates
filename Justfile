set windows-shell := ["sh", "-cu"]

# Git Bash otherwise treats Base64 keys beginning with "/" as Unix paths.
msys_exclusions := env_var_or_default("MSYS2_ENV_CONV_EXCL", "")
export MSYS2_ENV_CONV_EXCL := if os() != "windows" {
    msys_exclusions
} else if msys_exclusions == "*" {
    "*"
} else if msys_exclusions == "" {
    "PM_UPDATE_"
} else {
    msys_exclusions + ";PM_UPDATE_"
}

app_name  := "Petit Mates"
exe_name  := "petitmates"
bundle_id := "jp.emotiongraphics.petitmates"
min_macos := "13.0"
version   := `awk -F'"' '/^version *=/{print $2; exit}' Cargo.toml`
pkg_name  := replace(app_name, " ", "-")

rust_target_arm64 := "aarch64-apple-darwin"
rust_target_x86   := "x86_64-apple-darwin"

settings_dir    := env_var_or_default("SETTINGS_DIR", "../settings")
export SETTINGS_SCHEMA := justfile_directory() + "/schema.toml"
win_target_dir  := if os() == "windows" { "target" } else { "/tmp/pm-win" }
win_python      := if os() == "windows" { "python" } else { "python3" }
win_gnu         := "x86_64-pc-windows-gnu"
win_msvc_arm64  := "aarch64-pc-windows-msvc"
win_arch        := if os() + "-" + arch() == "windows-aarch64" { "arm64" } else { "x86_64" }
win_target      := if win_arch == "arm64" { win_msvc_arm64 } else { win_gnu }
dev_target_dir  := env_var_or_default("CARGO_TARGET_DIR", "target")

default: help

help:
    @just --list

dev: darwin-build-arm64 win-build

release: darwin-release win-release

# ---------------------------------------------------------------------------
# macOS
# ---------------------------------------------------------------------------

darwin-build: darwin-build-arm64 darwin-build-x86_64

darwin-build-arm64: _settings-icons
    just _darwin-bundle darwin-arm64 {{rust_target_arm64}}
    @echo "App bundle: dist/darwin-arm64/{{app_name}}.app"

darwin-build-x86_64: _settings-icons
    just _darwin-bundle darwin-x86_64 {{rust_target_x86}}
    @echo "App bundle: dist/darwin-x86_64/{{app_name}}.app"

# Debug .app with LSUIElement (menu-bar extra). Prefer this over `cargo run`.
darwin-run: _settings-icons
    cargo build --bins --features settings-host
    mkdir -p "dist/darwin-dev/{{app_name}}.app/Contents/MacOS"
    mkdir -p "dist/darwin-dev/{{app_name}}.app/Contents/Resources"
    cp "{{dev_target_dir}}/debug/{{exe_name}}" \
        "dist/darwin-dev/{{app_name}}.app/Contents/MacOS/{{exe_name}}"
    cp "{{dev_target_dir}}/debug/settings" \
        "dist/darwin-dev/{{app_name}}.app/Contents/MacOS/settings"
    just _copy-assets "dist/darwin-dev/{{app_name}}.app/Contents/Resources"
    just _plist "dist/darwin-dev/{{app_name}}.app/Contents"
    just _icns "dist/darwin-dev/{{app_name}}.app/Contents/Resources/AppIcon.icns"
    just _adhoc-sign "dist/darwin-dev/{{app_name}}.app"
    -pkill -x {{exe_name}}
    open -n "dist/darwin-dev/{{app_name}}.app"

darwin-sign-arm64: darwin-build-arm64
    just _require-cert
    xattr -cr "dist/darwin-arm64/{{app_name}}.app"
    python3 scripts/desktop_update.py sign darwin-arm64 "dist/darwin-arm64/{{app_name}}.app"
    @echo "Signed: dist/darwin-arm64/{{app_name}}.app"

darwin-sign-x86_64: darwin-build-x86_64
    just _require-cert
    xattr -cr "dist/darwin-x86_64/{{app_name}}.app"
    python3 scripts/desktop_update.py sign darwin-x86_64 "dist/darwin-x86_64/{{app_name}}.app"
    @echo "Signed: dist/darwin-x86_64/{{app_name}}.app"

darwin-notarize-arm64: darwin-sign-arm64
    #!/usr/bin/env bash
    set -euo pipefail
    just _require-notarize-env
    just _require-dmgbuild
    dmgbuild -s assets/darwin/dmg_settings.py \
        -D app="dist/darwin-arm64/{{app_name}}.app" \
        "{{app_name}}" "dist/{{pkg_name}}-v{{version}}-darwin-arm64.dmg"
    xcrun notarytool submit "dist/{{pkg_name}}-v{{version}}-darwin-arm64.dmg" \
        --apple-id  "${APPLE_ID}" \
        --password  "${APPLE_DEVELOPER_APP_PASSWORD}" \
        --team-id   "${APPLE_DEVELOPER_TEAM_ID}" \
        --wait
    xcrun stapler staple "dist/{{pkg_name}}-v{{version}}-darwin-arm64.dmg"
    xcrun stapler staple "dist/darwin-arm64/{{app_name}}.app"
    xcrun stapler validate "dist/darwin-arm64/{{app_name}}.app"
    echo "Notarized and stapled: dist/{{pkg_name}}-v{{version}}-darwin-arm64.dmg"

darwin-notarize-x86_64: darwin-sign-x86_64
    #!/usr/bin/env bash
    set -euo pipefail
    just _require-notarize-env
    just _require-dmgbuild
    dmgbuild -s assets/darwin/dmg_settings.py \
        -D app="dist/darwin-x86_64/{{app_name}}.app" \
        "{{app_name}}" "dist/{{pkg_name}}-v{{version}}-darwin-x86_64.dmg"
    xcrun notarytool submit "dist/{{pkg_name}}-v{{version}}-darwin-x86_64.dmg" \
        --apple-id  "${APPLE_ID}" \
        --password  "${APPLE_DEVELOPER_APP_PASSWORD}" \
        --team-id   "${APPLE_DEVELOPER_TEAM_ID}" \
        --wait
    xcrun stapler staple "dist/{{pkg_name}}-v{{version}}-darwin-x86_64.dmg"
    xcrun stapler staple "dist/darwin-x86_64/{{app_name}}.app"
    xcrun stapler validate "dist/darwin-x86_64/{{app_name}}.app"
    echo "Notarized and stapled: dist/{{pkg_name}}-v{{version}}-darwin-x86_64.dmg"

# Unsigned DMG for layout testing only (Gatekeeper blocks unsigned apps).
darwin-dmg-arm64: darwin-build-arm64
    just _require-dmgbuild
    dmgbuild -s assets/darwin/dmg_settings.py \
        -D app="dist/darwin-arm64/{{app_name}}.app" \
        "{{app_name}}" "dist/{{pkg_name}}-v{{version}}-darwin-arm64.dmg"
    @echo "Package: dist/{{pkg_name}}-v{{version}}-darwin-arm64.dmg"

darwin-dmg-x86_64: darwin-build-x86_64
    just _require-dmgbuild
    dmgbuild -s assets/darwin/dmg_settings.py \
        -D app="dist/darwin-x86_64/{{app_name}}.app" \
        "{{app_name}}" "dist/{{pkg_name}}-v{{version}}-darwin-x86_64.dmg"
    @echo "Package: dist/{{pkg_name}}-v{{version}}-darwin-x86_64.dmg"

# Sparkle zip — must be built from a notarized and stapled .app.
darwin-zip-arm64: darwin-notarize-arm64 _darwin-update-arm64

_darwin-update-arm64:
    ditto -c -k --keepParent \
        "dist/darwin-arm64/{{app_name}}.app" \
        "dist/{{pkg_name}}-v{{version}}-darwin-arm64.zip"
    @echo "Package: dist/{{pkg_name}}-v{{version}}-darwin-arm64.zip"
    python3 scripts/desktop_update.py publish darwin-arm64 "{{version}}"

darwin-zip-x86_64: darwin-notarize-x86_64 _darwin-update-x86_64

_darwin-update-x86_64:
    ditto -c -k --keepParent \
        "dist/darwin-x86_64/{{app_name}}.app" \
        "dist/{{pkg_name}}-v{{version}}-darwin-x86_64.zip"
    @echo "Package: dist/{{pkg_name}}-v{{version}}-darwin-x86_64.zip"
    python3 scripts/desktop_update.py publish darwin-x86_64 "{{version}}"

darwin-release: darwin-zip-arm64 darwin-zip-x86_64

[macos]
install: darwin-build-arm64
    rm -rf "/Applications/{{app_name}}.app"
    cp -r "dist/darwin-arm64/{{app_name}}.app" "/Applications/"

# ---------------------------------------------------------------------------
# Windows
# ---------------------------------------------------------------------------

# Build native Arm64 on Windows Arm and preserve x64 cross-builds on macOS and Linux.
win-build: (_win-build win_arch win_target)

win-zip: win-build (_win-zip win_arch)

win-build-x86_64: (_win-build "x86_64" win_gnu)

win-build-arm64: (_win-build "arm64" win_msvc_arm64)

win-zip-x86_64: win-build-x86_64 (_win-zip "x86_64")

win-zip-arm64: win-build-arm64 (_win-zip "arm64")

# Each release runner packages the target supported by its local toolchain.
win-release: win-build (_win-publish win_arch)

win-release-x86_64: win-build-x86_64 (_win-publish "x86_64")

win-release-arm64: win-build-arm64 (_win-publish "arm64")

_win-publish arch:
    {{win_python}} scripts/desktop_update.py publish windows-{{arch}} "{{version}}"

win-test-arm64: win-build-arm64
    cargo test --locked --release --target {{win_msvc_arm64}} --target-dir "{{win_target_dir}}" --features settings-host --bin petitmates
    SETTINGS_BINARY="dist/windows-arm64/Settings.exe" cargo test --locked --release --target {{win_msvc_arm64}} --target-dir "{{win_target_dir}}" --features settings-host --bin petitmates packaged_settings_uses_one_zoom_control -- --ignored

_win-build arch target: _settings-icons
    cargo build --locked --release --target {{target}} --target-dir "{{win_target_dir}}" --bins --features settings-host
    {{win_python}} scripts/windows_package.py stage {{arch}} "{{win_target_dir}}/{{target}}/release"

_win-zip arch:
    {{win_python}} scripts/windows_package.py zip {{arch}} "dist/{{pkg_name}}-v{{version}}-windows-{{arch}}.zip"

# ---------------------------------------------------------------------------
# Utilities
# ---------------------------------------------------------------------------

clean:
    rm -rf dist

# ---------------------------------------------------------------------------
# Internal
# ---------------------------------------------------------------------------

_settings-icons:
    just --justfile "{{settings_dir}}/Justfile" _ensure-icon-font

# Seal the bundle and its nested Settings executable for local launches.
_adhoc-sign app:
    codesign --force --sign - "{{app}}/Contents/MacOS/settings"
    codesign --force --sign - "{{app}}"

_darwin-bundle arch rust_target:
    MACOSX_DEPLOYMENT_TARGET={{min_macos}} cargo build --release --target {{rust_target}}
    mkdir -p "dist/{{arch}}/{{app_name}}.app/Contents/MacOS"
    mkdir -p "dist/{{arch}}/{{app_name}}.app/Contents/Resources"
    cp "target/{{rust_target}}/release/{{exe_name}}" \
        "dist/{{arch}}/{{app_name}}.app/Contents/MacOS/{{exe_name}}"
    cargo build --release --target {{rust_target}} --bin settings --features settings-host
    cp "target/{{rust_target}}/release/settings" \
        "dist/{{arch}}/{{app_name}}.app/Contents/MacOS/settings"
    just _copy-assets "dist/{{arch}}/{{app_name}}.app/Contents/Resources"
    just _plist "dist/{{arch}}/{{app_name}}.app/Contents"
    just _icns "dist/{{arch}}/{{app_name}}.app/Contents/Resources/AppIcon.icns"
    python3 scripts/desktop_update.py bundle "{{arch}}" "dist/{{arch}}/{{app_name}}.app"
    just _adhoc-sign "dist/{{arch}}/{{app_name}}.app"

_copy-assets res_dir:
    mkdir -p "{{res_dir}}/assets/bearded_dragon/sprite"
    cp assets/bearded_dragon/manifest.toml  "{{res_dir}}/assets/bearded_dragon/"
    cp assets/bearded_dragon/sprite/*.png   "{{res_dir}}/assets/bearded_dragon/sprite/"
    mkdir -p "{{res_dir}}/assets/pond_turtle/sprite"
    cp assets/pond_turtle/manifest.toml     "{{res_dir}}/assets/pond_turtle/"
    cp assets/pond_turtle/sprite/*.png      "{{res_dir}}/assets/pond_turtle/sprite/"
    mkdir -p "{{res_dir}}/assets/leopard_gecko/sprite"
    cp assets/leopard_gecko/manifest.toml   "{{res_dir}}/assets/leopard_gecko/"
    cp assets/leopard_gecko/sprite/*.png    "{{res_dir}}/assets/leopard_gecko/sprite/"
    mkdir -p "{{res_dir}}/assets/common"
    cp assets/common/params.toml            "{{res_dir}}/assets/common/"
    mkdir -p "{{res_dir}}/assets/vivarium"
    cp -R assets/vivarium/. "{{res_dir}}/assets/vivarium/"
    # These images are embedded in the macOS executable. Also prune copies from earlier builds.
    for image in assets/vivarium/backgrounds/*.jpg assets/vivarium/prop/soil01/sprite.png assets/vivarium/prop/wood1/sprite.png; do rm -f "{{res_dir}}/$image"; done

_plist contents_dir:
    sed 's/@VERSION@/{{version}}/g' assets/darwin/Info.plist > "{{contents_dir}}/Info.plist"

_icns icns_out:
    #!/usr/bin/env bash
    set -euo pipefail
    ICONSET_WORK="$(mktemp -d)"
    trap 'rm -rf "$ICONSET_WORK"' EXIT
    # Keep the common artwork unmasked. Icon Composer supplies a full-bleed
    # background so macOS does not shrink the dragon onto a system backplate.
    xcode_major="$(xcodebuild -version 2>/dev/null | awk -F '[ .]' '/^Xcode / {print $2}' || true)"
    if [[ "${xcode_major:-0}" -ge 26 ]]; then
        resources="$(cd "$(dirname "{{icns_out}}")" && pwd)"
        icon="$ICONSET_WORK/AppIcon.icon"
        mkdir -p "$icon/Assets"
        cp assets/darwin/icon.json "$icon/icon.json"
        cp assets/appicon.png "$icon/Assets/dragon.png"
        # Only retry the observed asset agent disconnect. Other errors need attention.
        disconnect="'IBPlatformToolFailureException', reason: 'The tool closed the connection (AssetCatalogAgent-AssetRuntime)"
        for attempt in 1 2 3; do
            work="$ICONSET_WORK/attempt-$attempt"
            mkdir -p "$work/output"
            echo "Compiling the macOS icon (attempt $attempt/3)." >&2
            status=0
            xcrun actool --compile "$work/output" --platform macosx --target-device mac \
                --minimum-deployment-target "{{min_macos}}" --app-icon AppIcon \
                --output-partial-info-plist "$work/icons.plist" "$icon" \
                >"$work/actool.log" 2>&1 || status=$?
            cat "$work/actool.log" >&2
            if (( status == 0 )); then
                break
            fi
            if (( status != 255 || attempt == 3 )) || ! grep -Fq "$disconnect" "$work/actool.log"; then
                echo "Icon compilation failed on attempt $attempt/3 (exit $status)." >&2
                exit "$status"
            fi
            delay=2
            if (( attempt == 2 )); then delay=5; fi
            echo "AssetCatalogAgent disconnected. Retrying in $delay seconds." >&2
            sleep "$delay"
        done
        # Never combine partial results with files from a previous build or attempt.
        for file in Assets.car AppIcon.icns; do
            if [[ ! -f "$work/output/$file" || ! -s "$work/output/$file" ]]; then
                echo "Icon compilation failed on attempt $attempt/3 ($file is missing or empty)." >&2
                exit 1
            fi
        done
        cp "$work/output/Assets.car" "$resources/Assets.car"
        cp "$work/output/AppIcon.icns" "{{icns_out}}"
        plutil -replace CFBundleIconName -string AppIcon "$resources/../Info.plist"
        echo "Icon compilation succeeded on attempt $attempt/3." >&2
        exit 0
    fi
    # Older local toolchains only support a standalone ICNS.
    ICONSET="${ICONSET_WORK}/AppIcon.iconset"
    mkdir -p "${ICONSET}"
    SRC_NORM="${ICONSET_WORK}/source-1024.png"
    sips -z 1024 1024 "assets/appicon.png" --out "${SRC_NORM}" >/dev/null
    sips --deleteColorManagementProperties "${SRC_NORM}" >/dev/null 2>&1 || true
    sips -z 16   16   "${SRC_NORM}" --out "${ICONSET}/icon_16x16.png"
    sips -z 32   32   "${SRC_NORM}" --out "${ICONSET}/icon_16x16@2x.png"
    sips -z 32   32   "${SRC_NORM}" --out "${ICONSET}/icon_32x32.png"
    sips -z 64   64   "${SRC_NORM}" --out "${ICONSET}/icon_32x32@2x.png"
    sips -z 128  128  "${SRC_NORM}" --out "${ICONSET}/icon_128x128.png"
    sips -z 256  256  "${SRC_NORM}" --out "${ICONSET}/icon_128x128@2x.png"
    sips -z 256  256  "${SRC_NORM}" --out "${ICONSET}/icon_256x256.png"
    sips -z 512  512  "${SRC_NORM}" --out "${ICONSET}/icon_256x256@2x.png"
    sips -z 512  512  "${SRC_NORM}" --out "${ICONSET}/icon_512x512.png"
    cp "${SRC_NORM}" "${ICONSET}/icon_512x512@2x.png"
    mkdir -p "$(dirname "{{icns_out}}")"
    ICNS_OUT_ABS="$(cd "$(dirname "{{icns_out}}")" && pwd)/$(basename "{{icns_out}}")"
    iconutil -c icns "${ICONSET}" -o "${ICNS_OUT_ABS}"

_require-dmgbuild:
    #!/usr/bin/env bash
    command -v dmgbuild >/dev/null 2>&1 || \
        { echo "Error: dmgbuild not found. Run: pipx install dmgbuild" >&2; exit 1; }

_require-cert:
    #!/usr/bin/env bash
    test -n "${APPLE_DEVELOPER_CERTIFICATE_NAME:-}" || \
        { echo "Error: APPLE_DEVELOPER_CERTIFICATE_NAME is not set" >&2; exit 1; }

_require-notarize-env:
    #!/usr/bin/env bash
    test -n "${APPLE_DEVELOPER_TEAM_ID:-}" || \
        { echo "Error: APPLE_DEVELOPER_TEAM_ID is not set" >&2; exit 1; }
    test -n "${APPLE_ID:-}" || \
        { echo "Error: APPLE_ID is not set" >&2; exit 1; }
    test -n "${APPLE_DEVELOPER_APP_PASSWORD:-}" || \
        { echo "Error: APPLE_DEVELOPER_APP_PASSWORD is not set" >&2; exit 1; }
