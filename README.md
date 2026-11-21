# Gho

Gho is a native Rust file explorer for Windows, based on [Arke 0.7.3](https://github.com/Koimsurai/Arke/tree/v0.7.3) and GPUI. It includes tabs, split panes, file previews, and smooth wheel scrolling through folders, Settings, and the sidebar.

## Download

Get the Windows x64 installer from the [latest GitHub release](https://github.com/woguh/Gho/releases/latest). Choose the file ending in `-setup.exe`. The release also includes a portable executable and SHA-256 checksums.

To check for a newer version in Gho, open **Settings → About → Updates → Check now**. Automatic checks are optional.


## GitHub releases

Use this `Gho` directory as the GitHub repository root. Keep the source, license notices, and generated branding assets in Git. Publish the installer and portable executable as release assets with their matching `.sha256` files from `dist/`.

`release.toml` points to `woguh/Gho`. Build the tagged version with `cargo xtask build stable --arch x64`, then upload the matching files under a tag such as `v0.8.12`. See the [publishing and update walkthrough](RELEASING.md).

For the next icon update, edit `crates/app/assets/brand/gho.svg` and `crates/app/assets/brand/gho-small.svg`, then run `cargo run -p genicon` to regenerate the Windows icon, in-app marks, and installer images before packaging.
