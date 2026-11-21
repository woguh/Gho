# Security

Gho has no telemetry, crash upload, or automatic diagnostic submission. Reports in Settings can be copied or saved locally. Update checks start off and require a configured Gho release repository.

Windows folder integration is opt-in. Gho backs up the per-user folder handler before registering itself and restores it when you turn the setting off or run `gho --restore-explorer`. The optional search service requires administrator approval and uses a local named pipe. It reads the file system’s master file table and change journal.

Gho runs shell extensions in a separate `--shell-host` process. Saved SFTP and WebDAV passwords use Windows Credential Manager. Gho records SFTP host keys in `%APPDATA%\Gho\known_hosts`.
