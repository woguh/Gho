<p align="center">
  <img src="crates/app/assets/brand/gho.png" width="88" alt="">
</p>

<h1 align="center">Gho</h1>

<p align="center">
  A native file explorer for Windows, written in Rust.<br>
  Browse a folder, look inside a file and move it into place, all in one window.
</p>

<p align="center">
  <a href="https://github.com/woguh/Gho/releases/latest"><strong>Download for Windows</strong></a>
  &nbsp;·&nbsp; <a href="CHANGELOG.md">What's new</a>
  &nbsp;·&nbsp; <a href="#shortcuts">Shortcuts</a>
  &nbsp;·&nbsp; <a href="#install">Install</a>
</p>

<p align="center">
  <img src="docs/images/gho.webp" alt="Gho showing a folder of twelve landscape pictures, with the selected one in the preview pane">
</p>

## Press Space to look inside

Quick Look opens a file right where you are. Zoom and rotate photos, or walk through the folder on the strip below. Press <kbd>Esc</kbd> and you are back at the same spot.

<p align="center">
  <img src="docs/images/quick-look.webp" alt="Quick Look showing a picture of northern lights with zoom, rotate and a strip of nearby pictures">
</p>

It also reads PDFs, Markdown, code, Office files, audio, video and archives.

<table>
  <tr>
    <td width="50%"><img src="docs/images/quick-look-pdf.webp" alt="Quick Look showing the first page of a PDF"></td>
    <td width="50%"><img src="docs/images/quick-look-audio.webp" alt="Quick Look playing an audio file with its waveform"></td>
  </tr>
</table>

## Two folders, one tab

Split a tab to keep the source and the destination side by side. Each half has its own layout, and <kbd>Alt</kbd> + <kbd>C</kbd> copies your selection across. Downloads is grouped by date, so the newest files are easy to find.

<p align="center">
  <img src="docs/images/split-view.webp" alt="Split view with Downloads grouped by date on the left and picture thumbnails on the right">
</p>

## Find it by what it is

Search this folder, its subfolders or the whole PC. Narrow it down to images, documents or code with one click, or by size, date and the text inside files.

<p align="center">
  <img src="docs/images/search.webp" alt="Search card with the Images filter on and matching pictures from several folders listed behind it">
</p>

## Make it yours

Pick a light or dark theme, or mix your own with any background and accent color. Buttons and menus are panes of Liquid Glass, and you decide how strong the effect is.

<p align="center">
  <img src="docs/images/themes.webp" alt="One Gho window split into four themes: Light, Dark gray, Midnight and Plum">
</p>

## Also in the box

- **Tabs and workspaces.** Drag tabs into their own window, pin them, or save a set to open again later.
- **Colored tags.** Mark files and folders, then filter by tag.
- **Smart rename.** Select several files and press <kbd>F2</kbd> to number, replace or restyle their names, with a preview first.
- **Paste screenshots.** Copy one, press <kbd>Ctrl</kbd> + <kbd>V</kbd> in a folder, and it is saved as a PNG.
- **Archives.** Look inside ZIP, 7z, RAR and TAR files and extract them.
- **Servers.** Connect to SFTP and WebDAV next to your drives.
- **Private.** No telemetry and no crash uploads. See [Security](SECURITY.md).

Gho draws its own interface with DirectX. There is no browser engine inside.

## Shortcuts

| To do this | Press |
| --- | --- |
| Look inside a file | <kbd>Space</kbd> |
| Search this folder | <kbd>Ctrl</kbd> + <kbd>F</kbd> |
| Search the whole PC | <kbd>Ctrl</kbd> + <kbd>K</kbd> |
| Go to a folder | <kbd>Ctrl</kbd> + <kbd>T</kbd> |
| Reopen a closed tab | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>T</kbd> |
| Large thumbnails, or details | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>2</kbd>, or <kbd>6</kbd> |
| Find any command | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>P</kbd> |

You can change them in **Settings → Keyboard shortcuts**.

## Install

Gho runs on 64-bit Windows 11 and Windows 10 (version 1809 or later). Get the [latest release](https://github.com/woguh/Gho/releases/latest) and pick one file:

- **Installer:** the file ending in `-setup.exe`.
- **Portable:** the other `.exe`, which runs without installing.

Gho checks GitHub for new versions once a week. You can change that in **Settings → About → Updates**.

To build it yourself, follow the [build guide](RELEASING.md#build-locally).

## Credits and license

Gho started as a fork of [Arke v0.7.3](https://github.com/Koimsurai/Arke/tree/v0.7.3) and is built with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui). It is free software under the [AGPL-3.0](LICENSE). See the [third-party notices](THIRD_PARTY_NOTICES.md) for the other work it builds on.
