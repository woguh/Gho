<p align="center">
  <img src="crates/app/assets/brand/gho.png" width="74" alt="">
</p>

<h1 align="center">Gho</h1>

<p align="center">
  A native Windows file explorer built in Rust.<br>
  Browse a folder, inspect a file, and move it into place in one window.
</p>

<p align="center">
  <a href="https://github.com/woguh/Gho/releases/latest"><strong>Download for Windows x64</strong></a>
  &nbsp; · &nbsp; <a href="CHANGELOG.md">What's new</a>
  &nbsp; · &nbsp; <a href="#install">Install</a>
</p>

![Gho showing twelve landscape prints with High desert selected and its dimensions in the preview pane](docs/screenshots/file-browser.jpg)

## A closer look

Select a file and press <kbd>Space</kbd>. Zoom into a photo, jump between images on the filmstrip, or scroll through a PDF. Press <kbd>Esc</kbd> to return to the same spot in your folder.

![Quick Look showing Glacier with zoom controls, the photo filmstrip and the image dimensions](docs/screenshots/quick-look.jpg)

## Two folders, one tab

Open split view to put your source and destination side by side. Each pane has its own layout. Keep filenames and dates on the left, check thumbnails on the right, then use **Copy to** or **Move to** to send your selection across.

![Gho comparing a list of original prints with six exported images in a second pane](docs/screenshots/split-view.jpg)

## Shortcuts

| To do this | Press |
| --- | --- |
| Find a file in this folder, its subfolders, or This PC | <kbd>Ctrl</kbd> + <kbd>F</kbd> |
| Open a new tab | <kbd>Ctrl</kbd> + <kbd>T</kbd> |
| Show extra-large thumbnails | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>1</kbd> |
| Switch to details | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>6</kbd> |
| Find a command | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>P</kbd> |

## Install

Open the [latest release](https://github.com/woguh/Gho/releases/latest) and choose one download.

- **Installer** — Run the file ending in `-setup.exe` for a standard Windows installation.
- **Portable** — Run the other `.exe` directly. You can skip the `.sha256` files unless you want to verify your download.

Go to **Settings → About → Updates** to check for a new version or change the automatic check schedule.

---

Gho is a fork of [Arke v0.7.3](https://github.com/Koimsurai/Arke/tree/v0.7.3), built with Rust and GPUI.

[Build guide](RELEASING.md) · [Security](SECURITY.md) · [AGPL-3.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
