<h1 align="center">
  <img src="docs/images/gho.webp" alt="Gho, showing a folder of landscape pictures as a wall where every picture keeps its own shape">
</h1>

<p align="center">
  <strong>A native file explorer for Windows.</strong><br>
  See your pictures, look inside your files and move them where they belong, all in one window.
</p>

<p align="center">
  <a href="https://github.com/woguh/Gho/releases/latest"><img src="docs/images/download.webp" width="280" alt="Download for Windows"></a>
</p>

<p align="center">
  <a href="#install">How to install</a> &nbsp;&nbsp;&nbsp; <a href="CHANGELOG.md">What's new</a> &nbsp;&nbsp;&nbsp; <a href="#shortcuts">Shortcuts</a>
</p>

<br>

## Press Space to look inside

Quick Look opens a file right where you are. Zoom and rotate a photo, or walk through the whole folder with the arrow keys. Press <kbd>Esc</kbd> and you are back at the same spot.

<img src="docs/images/quick-look.webp" alt="Quick Look showing a photo of red mountains, with zoom and rotate buttons and a row of nearby photos">

It opens songs, videos, PDFs, Markdown, code, Office files and archives too.

<p>
  <img src="docs/images/quick-look-audio.webp" width="49.5%" alt="Quick Look playing a song, with its cover, title and waveform">
  <img src="docs/images/quick-look-pdf.webp" width="49.5%" alt="Quick Look showing the first page of a PDF">
</p>

<br>

## Two folders in one tab

Split a tab to see where files are and where they are going. Each side keeps its own view, and <kbd>Alt</kbd> + <kbd>C</kbd> copies what you selected to the other side.

<img src="docs/images/split-view.webp" alt="Split view with Downloads grouped by date on the left and a wall of pictures on the right">

<br>

## Search by what it is

Click a file type instead of remembering a name. Look in this folder, its subfolders or the whole PC, then narrow it down by size, date or the text inside.

<img src="docs/images/search.webp" alt="The search box with the Images filter on, and images from several folders listed below it">

<br>

## Make it yours

Start from a light or dark theme, or mix your own from any background and accent color. Buttons and menus are made of Liquid Glass, and sliders set how strong it looks.

<img src="docs/images/themes.webp" alt="One Gho window split into four themes: Light, Midnight, Pine and Plum">

<br>

## Also in the box

| | |
| --- | --- |
| **Tabs and workspaces** | Drag a tab out into its own window, or save a set of tabs to open again later. |
| **Colored tags** | Mark files and folders with a color, then show only those. |
| **Smart rename** | Select several files and press <kbd>F2</kbd>. You see the new names before anything changes. |
| **Paste a screenshot** | Press <kbd>Ctrl</kbd> + <kbd>V</kbd> in a folder and it is saved there as a picture. |
| **Archives** | Look inside ZIP, 7z, RAR and TAR files, and extract them. |
| **Servers** | Connect to SFTP and WebDAV next to your drives. |
| **Works with Windows** | Let Gho open with <kbd>Win</kbd> + <kbd>E</kbd>, and when another app asks you to pick a file. Both are off until you turn them on. |
| **Private** | No telemetry and no crash uploads. Read more in [Security](SECURITY.md). |

Gho is written in Rust and draws its own interface with DirectX. There is no web browser hiding inside.

<br>

## Install

Gho runs on 64-bit Windows 11, and on Windows 10 version 1809 or later.

Open the [latest release](https://github.com/woguh/Gho/releases/latest) and download one of these:

- **Installer:** the file that ends in `-setup.exe`. Pick this one if you are not sure. It installs Gho for your Windows account and needs no administrator approval.
- **Portable:** the other `.exe`. It runs without installing.

Windows may warn you about an unknown publisher, because Gho is not signed yet. Choose **More info**, then **Run anyway**.

Gho looks for new versions on GitHub once a week. You can change that in **Settings → About → Updates**.

<br>

## Shortcuts

| To do this | Press |
| --- | --- |
| Look inside a file | <kbd>Space</kbd> |
| Search this folder | <kbd>Ctrl</kbd> + <kbd>F</kbd> |
| Search the whole PC | <kbd>Ctrl</kbd> + <kbd>K</kbd> |
| Go to a folder | <kbd>Ctrl</kbd> + <kbd>T</kbd> |
| Reopen a closed tab | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>T</kbd> |
| See pictures as a wall | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>5</kbd> |
| See files as a list | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>6</kbd> |
| Find any command | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>P</kbd> |

You can change them all in **Settings → Keyboard shortcuts**.

<br>

## Build it yourself

The [build guide](RELEASING.md#build-locally) has the steps. Found a bug or have an idea? [Open an issue](https://github.com/woguh/Gho/issues).

## Credits and license

Gho started as a fork of [Arke v0.7.3](https://github.com/Koimsurai/Arke/tree/v0.7.3) and is built with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui). It is free software under the [AGPL-3.0](licenses/LICENSE). The [third-party notices](licenses/THIRD_PARTY_NOTICES.md) list the other work it builds on.
