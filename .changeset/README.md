# Recording Gho changes

Gho has English-only release notes.

Record a change with:

`cargo xtask change patch "Describe the fix"`

Use `minor` for features or `major` for breaking changes. The command writes a file under `.changeset/`.

Run `cargo xtask status` to review upcoming changes, then `cargo xtask version` to update `Cargo.toml` and the English `CHANGELOG.md`.
