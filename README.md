# Gho

Gho is a native Rust file explorer for Windows, based on [Arke 0.7.3](https://github.com/Koimsurai/Arke/tree/v0.7.3) and GPUI. It includes tabs, split panes, file previews, and smooth wheel scrolling through folders, Settings, and the sidebar.

## Download

Get the Windows x64 installer from the [latest GitHub release](https://github.com/woguh/Gho/releases/latest). Choose the file ending in `-setup.exe`. The release also includes a portable executable and SHA-256 checksums.

To check for a newer version in Gho, open **Settings → About → Updates → Check now**. Automatic checks are optional.

## Build on Windows

Use the Rust toolchain pinned in `rust-toolchain.toml` and the MSVC Windows build tools with a Windows SDK. From this directory, build the x64 executable:

```powershell
cargo build --locked --release -p arke-app --bin gho --target x86_64-pc-windows-msvc
```

The executable is `target/x86_64-pc-windows-msvc/release/gho.exe`. If Inno Setup 6.6 or later is installed, build the Windows installer with:

```powershell
$exe = (Resolve-Path 'target/x86_64-pc-windows-msvc/release/gho.exe').Path
iscc /DAppVersion=0.8.12 /DArch=x64 "/DSourceExe=$exe" installer/gho.iss
```

The installer defaults to `C:\Program Files\Gho`. Fresh profiles start with Allo, a dark gray theme, teal accents, and top tabs. Gho can import pinned folders from earlier Gho installations on the same PC.

Gho has no telemetry or automatic report submission. **Settings → About → Diagnostics** can copy a report to the clipboard or save it locally. Automatic update checks are off by default. Release builds use the GitHub repository configured in `release.toml`. The optional index service and Windows folder integration are managed through Gho’s Settings.

## Source and license

This fork was adapted from Arke 0.7.3 on 2026-11-20. Changes include the Gho application and installer branding, separate settings and Windows service identities, and a one-time import of old Gho pins. Arke’s authors retain credit for the upstream application.

The application is licensed under the [GNU Affero General Public License v3](LICENSE). The upstream [third-party notices](THIRD_PARTY_NOTICES.md) and [license texts](THIRD_PARTY_LICENSES.md) are included. Distributions of Gho should point users to the corresponding Gho source, including this fork’s modifications.

Gho bundles Allo Medium and SemiBold as its default interface font under the [SIL Open Font License](crates/app/assets/fonts/Allo-OFL.txt). Choose another font in **Settings → Appearance**.

## GitHub releases

Use this `Gho` directory as the GitHub repository root. Keep the source, license notices, and generated branding assets in Git. Publish the installer and portable executable as release assets with their matching `.sha256` files from `dist/`.

`release.toml` points to `woguh/Gho`. Build the tagged version with `cargo xtask build stable --arch x64`, then upload the matching files under a tag such as `v0.8.12`. See the [publishing and update walkthrough](RELEASING.md).

For the next icon update, edit `crates/app/assets/brand/gho.svg` and `crates/app/assets/brand/gho-small.svg`, then run `cargo run -p genicon` to regenerate the Windows icon, in-app marks, and installer images before packaging.
