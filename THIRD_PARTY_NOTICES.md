# Third-party notices

Gho is based on [Arke v0.7.3](https://github.com/Koimsurai/Arke/tree/v0.7.3).
The [dependency licenses](THIRD_PARTY_LICENSES.md) are also available in **Settings → About → Licenses**.

## GPUI (gpui-pre 0.3.11, Zed snapshot zed@f816e1f)

- License: Apache License 2.0
- Copyright © Zed Industries, Inc.
- Source: <https://github.com/zed-industries/zed/tree/main/crates/gpui>

Gho depends on GPUI as a library. `crates/app/src/text_input.rs` is adapted from GPUI's
`examples/input.rs` (single-line input and IME handling); the file header notes the source and
the changes. Full license text: in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) (under
gpui-pre) and at <https://www.apache.org/licenses/LICENSE-2.0>

## nucleo (0.5) / nucleo-matcher

- License: Mozilla Public License 2.0
- Source: <https://github.com/helix-editor/nucleo>

Used unmodified from crates.io for fuzzy matching. MPL-2.0 is a file-level copyleft and is
compatible with Gho's AGPL-3.0 license. Source is available at the link above or on crates.io.

## GitHub icon

The repository link uses the [GitHub icon from Bootstrap Icons](https://icons.getbootstrap.com/icons/github/).
Copyright (c) 2019–2024 The Bootstrap Authors.
Bootstrap Icons is distributed under its [MIT license](https://github.com/twbs/icons/blob/main/LICENSE).
The GitHub mark identifies the destination.

## Bundled interface fonts

Gho distributes [Allo](https://github.com/joshpuckett/allo) and
[Inter](https://github.com/rsms/inter) under the SIL Open Font License 1.1.
Their original notices are in `crates/app/assets/fonts/` and ship with the installer.

## Liquid Glass UI and Glisse

Gho’s HLSL glass adapts the bezel bend, color split, frost and rim light described in the
[Liquid Glass UI engine](https://github.com/bilalgursen/liquid-glass/blob/main/src/components/liquid-glass/engine.ts),
which credits [Glisse](https://github.com/0kzh/glisse). The native renderer and
Rust spring implementation are Gho code. The reference’s full-screen Sweep and
its Distortion Waves implementation were studied but are not distributed in Gho.

Gho 1.4.8 and earlier also adapted the squircle bevel and refraction math from
[Liquid Rust](https://github.com/al1h3n/liquid-rust/blob/e5558cea5c52d5c73ab4a3e01056868ab4a0d1f4/src/shaders/glass.wgsl).
See the [MIT license notices](crates/app/assets/Liquid-Glass-MIT.txt).

## Other dependencies

`image`, `zip`, `tar`, `flate2`, `sevenz-rust2`, `notify`, `flume`, `windows`, `russh` and
`russh-sftp` (SFTP, Apache-2.0), `tokio`, `roxmltree`, `quick-xml` (Office previews, MIT),
`lopdf` (PDF text for content search, MIT) and its dependencies (`nom`, `encoding_rs`, the
RustCrypto `aes`/`cbc`/`md-5`/`sha2` crates for PDFs encrypted without a password, and others) and the
remaining dependencies are permissively licensed (MIT, Apache-2.0, BSD, Zlib and similar) and used
unmodified. `cargo deny check licenses` enforces the allowlist in `deny.toml`, and
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) lists each crate with its license text.

## RAR and compressed tars (no bundled code)

Gho contains no RAR decoder. RAR, `.tar.xz`, `.tar.bz2` and `.tar.zst` are read by the copy of
libarchive that ships with Windows (`System32\archiveint.dll`, or `System32\tar.exe` on older
versions), loaded or run at run time as part of the operating system.

## Files app (MIT), design reference only

The folder handler registration (`Folder\shell\open` / `explore` with an empty `DelegateExecute`, the
Win+E class) and the stand-in shell window that receives "Show in folder" selections follow the design
of the Files app's launcher (`Files.App.Launcher`, https://github.com/files-community/Files). Gho
uses the documented shell interfaces and contains no Files app code.

Copyright (c) Files Community. Licensed under the MIT License.

## Zed `project_panel` / `worktree` (GPL-3.0)

No code was copied. They were only read to understand list virtualization and file watching;
Arke's implementation is independent.

## Animated controls

Gho adapts SVG artwork and motion from [AnimateIcons](https://github.com/Avijit07x/animateicons) in native Rust. The [license notices](crates/app/assets/AnimateIcons-LICENSE.txt) cover AnimateIcons, Lucide, Feather and Hugeicons.
