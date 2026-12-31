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
Their original notices are in this folder and ship with the installer.

## Liquid Glass UI and Glisse

Gho’s HLSL glass adapts the bezel bend, color split, frost and rim light described in the
[Liquid Glass UI engine](https://github.com/bilalgursen/liquid-glass/blob/main/src/components/liquid-glass/engine.ts),
which credits [Glisse](https://github.com/0kzh/glisse). The native renderer and
Rust spring implementation are Gho code. The reference’s full-screen Sweep and
its Distortion Waves implementation were studied but are not distributed in Gho.

See the [MIT license notice](Liquid-Glass-MIT.txt).

## Other dependencies

`image`, `zip`, `tar`, `flate2`, `sevenz-rust2`, `notify`, `flume`, `windows`, `russh` and
`russh-sftp` (SFTP, Apache-2.0), `tokio`, `roxmltree`, `quick-xml` (Office previews, MIT),
`lopdf` (PDF text for content search, MIT) and its dependencies (`nom`, `encoding_rs`, the
RustCrypto `aes`/`cbc`/`md-5`/`sha2` crates for PDFs encrypted without a password, and others) and the
remaining dependencies are permissively licensed (MIT, Apache-2.0, BSD, Zlib and similar) and used
unmodified. The release build checks them against the allowlist in `about.toml`, and
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) lists each crate with its license text.

## Animated controls

Gho adapts SVG artwork and motion from [AnimateIcons](https://github.com/Avijit07x/animateicons) in native Rust. The [license notices](AnimateIcons-LICENSE.txt) cover AnimateIcons, Lucide, Feather and Hugeicons.
