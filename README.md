# Gho

Gho is a native Rust file explorer for Windows, based on [Arke 0.7.3](https://github.com/Koimsurai/Arke/tree/v0.7.3) and GPUI. It includes tabs, split panes, file previews, and smooth wheel scrolling through folders, Settings, and the sidebar.

## Download

Get the Windows x64 installer from the [latest GitHub release](https://github.com/woguh/Gho/releases/latest). Choose the file ending in `-setup.exe`. The release also includes a portable executable and SHA-256 checksums.

To check for a newer version in Gho, open **Settings → About → Updates → Check now**. Automatic checks are off by default. Gho checks for releases on GitHub without signing in or sending analytics, and verifies the checksum before installing an update. GitHub receives the usual connection information, such as your IP address.


## GitHub releases

Use this `Gho` directory as the GitHub repository root. Keep the source, license notices, and generated branding assets in Git. Publish the installer and portable executable as release assets with their matching `.sha256` files from `dist/`.

`release.toml` points to `woguh/Gho`. Build the tagged version with `cargo xtask build stable --arch x64`, then upload the matching files under a tag such as `v0.8.13`. See the [publishing and update walkthrough](RELEASING.md).

For the next icon update, edit `crates/app/assets/brand/gho.svg` and `crates/app/assets/brand/gho-small.svg`, then run `cargo run -p genicon` to regenerate the Windows and in-app icons before packaging.
