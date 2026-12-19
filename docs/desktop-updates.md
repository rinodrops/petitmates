# Signing desktop updates

Before shipping the first update-capable build, generate a dedicated Ed25519 key pair for Petit Mates on a trusted machine. Keep an offline backup. Existing installations trust the public key embedded at build time, so replacing the key without a migration will strand those installations.

Under the repository's **Settings → Secrets and variables → Actions**, configure the following values using standard Base64 with padding and no line breaks.

| Name | Store as | Encode |
| --- | --- | --- |
| `PM_UPDATE_PUBLIC_KEY` | Variable | Raw 32-byte Ed25519 public key |
| `PM_UPDATE_PRIVATE_KEY` | Secret | Corresponding raw 32-byte private seed |

Keep the seed out of source files, command histories, logs, and build artifacts. Give it only to the signing step. The macOS build also needs the existing Developer ID and notarization credentials. Builds without the public key omit update controls.

## Publishing

1. Match the stable tag `vX.Y.Z` to the version in `Cargo.toml`. Add a `### vX.Y.Z` section in both README files. The update dialog shows the first 1,400 characters of each localized entry.
2. Run the release workflow by pushing the reviewed release tag. It builds separate packages for Apple Silicon, Intel, Windows x64, and Windows Arm64. The signing step checks that the keys match. Only a release tag push creates a draft. Manual runs use temporary update keys on both platforms, even when launched against a tag. Use their artifacts for testing only.
3. Inspect the draft release. For each macOS architecture, check for a DMG, a Sparkle update ZIP, an appcast, and signed update JSON. For each Windows architecture, check for a portable ZIP, a full Velopack package, and signed update JSON. Keep all file names intact.
4. Publish the complete release as the latest stable version. Test the menu command on a previous signed version of each architecture. Confirm that deferring leaves the installed files untouched and that accepting updates both Petit Mates and Settings.

Users install the first update-capable version manually. On Windows, extract the entire ZIP to a writable folder and keep the launcher, updater, and current directory together.

Before downloading a Windows update and again before replacing the files, Petit Mates checks write access to the portable folder, its `current` directory, and any existing `packages` directory. If access is denied, the app stays open and keeps the update available. Quit Petit Mates, move the entire extracted folder to a writable location, and retry from the tray menu.
