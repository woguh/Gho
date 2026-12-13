# Releasing Gho for Windows

Work from the root of [woguh/Gho](https://github.com/woguh/Gho).

## Put the source on GitHub

Create a branch from the current `main`:

```powershell
git clone https://github.com/woguh/Gho.git
cd Gho
git switch -c gho-release
```

Review `git status --short` and `git diff`. Commit the Gho source, branding, and license notices on that branch, then push the branch and merge it through a pull request. Only use these commands inside the `Gho` folder. Keep personal settings exports, test data, and build logs local.

## Build and publish the installer

Change only the `version` line under `[workspace.package]` in `Cargo.toml`. GitHub refreshes the generated `Cargo.lock` entries, builds both EXEs and their checksums, and publishes a matching tag when the version change reaches `main`. You can add release notes in `CHANGELOG.md`; this does not set the build version.

To build and publish manually:

1. Build from the commit you plan to tag so the published installer and source archive correspond.
2. Use the pinned Rust toolchain, Windows MSVC build tools, `cargo-about`, and Inno Setup. The following PowerShell commands require an installer and remap local source paths before compilation.

   ```powershell
   $env:GHO_REQUIRE_SETUP = '1'
   $ghoSource = (Get-Location).Path
   $env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$ghoSource=/gho") -join [char]31
   cargo xtask build stable --arch x64
   ```
3. In the GitHub repository, open **Releases → Draft a new release**. Choose a tag like `v0.8.12` for the commit that produced the binaries and paste the matching changelog notes.
4. Attach these files from `dist`, then publish when ready.

   - `gho-0.8.12-setup.exe`
   - `gho-0.8.12-setup.exe.sha256`
   - `gho-0.8.12.exe`
   - `gho-0.8.12.exe.sha256`

Versioned binaries belong on the release page. GitHub includes the tagged source in the release's source archives. [GitHub’s release publishing guide](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository)

## Check updates

`release.toml` points release builds at `woguh/Gho`. Gho reads published releases from that public repository and checks the asset and checksum for the installed architecture. User installations need no GitHub authentication. New installations check weekly and existing profiles retain their schedule. Manual checks remain available under **Settings → About → Updates**.

From an earlier updater-enabled build, open **Settings → About → Updates → Check now** and confirm it offers the new version. GitHub drafts are for review and are not visible to ordinary update checks. [GitHub Releases API](https://docs.github.com/en/rest/releases/releases#list-releases)

For a public build, inspect the release inputs and confirm they contain no personal paths, local profiles, or credentials. The defaults in `crates/app/src/settings.rs` describe appearance and behavior using generic values.
