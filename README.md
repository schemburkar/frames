<img src="assets/frames.png" width="88" alt="Frames icon">

# Frames

A native photo and video gallery for Windows, built in Rust. Open a photo from Explorer and use the arrow keys to browse its neighbours, or bring your Pictures library and synced folders together in one gallery.

**[Download Frames for Windows 11 x64](https://github.com/schemburkar/frames/releases/latest)**

Choose the **MSI** for a per-user installation with a Start menu shortcut and Windows **Open with** integration. Choose the **portable EXE** to run Frames directly. Neither changes your default viewer. Both downloads are unsigned.

**Updates are manual.** Close Frames and run the latest MSI or replace your portable EXE. Frames does not contact GitHub to check for releases. Starting with 0.2.0, the official x64 downloads include the C runtime and load Windows video support on demand. Codec availability still affects which files open.

Drop a file or folder onto Frames to get started. Press **F11** for full screen, **F5** for a slideshow and **1** for actual pixels.

## Library

Frames combines Windows Pictures library locations with folders you add. The × next to a folder removes it from Frames only. Add the same folder again to restore it. The Library button returns to the combined view. Opening a single file directly starts a temporary view of its neighbouring files.

The heart filters the current collection to favourites. Search matches filenames and folder paths. The gallery starts with the most recently modified files first. Use the sort icon beside Search for newest, oldest, filename or folder order. The view icon switches between the default **Grid** with filenames and **Tiles**, which arranges portraits and landscapes in tight rows. Hover over a tile for its filename. Refresh to pick up file changes. Hover over a sidebar folder for its full path. The arrow beside Shortcuts collapses the sidebar.

Settings and favourite paths are stored in %LOCALAPPDATA%\Frames. No Frames account or web server is required. Installed sync providers can fetch files when you open them. Use downloaded folders for offline viewing. There is no direct Google Photos sign-in.

## Keyboard

| Key | Action |
| --- | --- |
| Ctrl+O / Ctrl+L | Open a file / add a folder |
| Ctrl+B | Collapse or expand the gallery sidebar |
| Ctrl+F / Esc | Search / clear search |
| F1 | Show gallery shortcuts |
| Left / Right | Previous / next file |
| F / I / E | Favourite / photo details / show file in Explorer |
| Wheel / Drag | Zoom at pointer / pan |
| 0 / 1 | Fit / actual pixels |
| R | Retry the original image |
| H | Toggle HDR on compatible displays |
| F11 or double-click | Toggle full screen |
| F5 | Toggle slideshow. Use the arrow beside Slideshow to select 3 (default), 5, 10 or 15 seconds |
| Space / M | Play or pause video / mute |
| Ctrl+Left or Ctrl+Right | Seek five seconds |
| Up / Down | Adjust playback volume |
| Esc | Close details, leave full screen or return to the gallery |

Right-click a gallery item to view it, open it in another window, change its favourite status or reveal it in Explorer. In the viewer, the first menu item opens full screen.

## Rendering and tests

Windows Imaging Component decodes photos. Frames converts supported embedded RGB profiles to standard SDR sRGB, then uses Lanczos3 for fitted photos. A temporary Shell preview can appear while the original decodes. The ring beside the filename indicates activity. Frames can prepare one local photo in advance after you hover over a thumbnail or pause while browsing. This skips online-only placeholders and keeps at most 96 MiB of decoded image data in the read-ahead cache. Media Foundation plays videos. Format support depends on installed Windows codecs. Animated GIFs display a still frame.

Build with Rust and the Windows MSVC toolchain.

```powershell
cargo build --release --locked
cargo test --release
```


### HDR and loading

On a monitor with Windows HDR enabled, Frames automatically reconstructs highlights in supported gain-mapped HEIC and Ultra HDR JPEG photos and presents them in 16-bit floating-point scRGB. The HDR badge indicates active output. The base photo stays visible as the gain map loads. Ordinary SDR photos, unsupported maps and displays in SDR mode keep the standard render. The details panel shows the SDR layer while open. The base image uses the existing sRGB conversion, so colours outside sRGB may clip. This does not add HDR video output.

The original starts decoding in a private Frames process in parallel with the thumbnail. Switching photos cancels obsolete work. If a JPEG fails or takes over three seconds, Frames tries the Rust JPEG decoder with a five-second limit. Other formats get twelve seconds. Press R to retry. Decoded pixels pass through a local pipe and are not saved to disk.

### Integration checks

Build the release executable first. Set FRAMES_TEST_IMAGE to a local 4000 × 3000 wide-gamut SDR JPEG in Pictures. Optionally set FRAMES_VIDEO to a silent, seekable MP4 and FRAMES_REFERENCE to a Python interpreter with Pillow and Little CMS.

```powershell
cargo test --release -- --include-ignored --skip hdr_probe --test-threads=1 --nocapture
```

For the HEIC check, change FRAMES_TEST_IMAGE to a gain-mapped HEIC with bright highlights and run `cargo test --release hdr_probe -- --ignored --nocapture`. The test uses an offscreen Direct3D surface and reports the active Windows output mode.

## Build, contribute and license

See [Building Frames](BUILD.md) for requirements and local checks, and [Contributing](CONTRIBUTING.md) for ways to help.

Frames is released under the [MIT license](LICENSE). Dependencies retain their respective licenses.
