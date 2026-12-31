# Releasing Gho for Windows

## Publish with GitHub Actions

1. Update the version under `[workspace.package]` in [Cargo.toml](../Cargo.toml). In [CHANGELOG.md](../CHANGELOG.md), rename the "Unreleased" heading at the top to the version and date, like `## 2.1.0 (2026-12-31)`.
2. Review the diff for personal paths, settings, logs and credentials. Run the tests and merge the changes into `main`.
3. The [Windows workflow](../.github/workflows/build-installer.yml) builds the x64 installer and portable app, verifies their checksums and publishes a matching version tag. It runs on pushes to `main` that change the root `Cargo.toml` and on version tags. A version bump on `main` needs no separate tag push. Until the release is out, push no changes to the workflow: GitHub refuses to publish a commit whose workflows differ from those on `main`.

Keep both executables and their `.sha256` files in [Releases](https://github.com/woguh/Gho/releases). Gho uses the checksums to verify updates.

## Build locally

Use Rust 1.100.0 (`rustup default 1.100.0`), Windows MSVC build tools, cargo-about and Inno Setup 6.6 or later. From the repository root in PowerShell, run the same build steps as the workflow.

```powershell
cargo update --workspace
$env:GHO_REQUIRE_SETUP = '1'
$ghoSource = (Get-Location).Path
$env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$ghoSource=/gho") -join [char]31
cargo xtask build stable --arch x64
```

Check the files in `dist`. For a manual release, use the exact commit that produced the files.

## Verify updates

`RELEASES_REPO` in [xtask](../tools/xtask/src/main.rs) points Gho at `woguh/Gho`. From an earlier installation, open **Settings → About**, press **Check for updates** and confirm that Gho offers the published version. Drafts stay hidden from the updater.
