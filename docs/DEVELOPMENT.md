# Building and developing Tinycorder

Before a pull request, see [CONTRIBUTING.md](../CONTRIBUTING.md).

## Windows

Requires Rust 1.95 or later and the MSVC Build Tools with the Windows SDK (used to embed the icon).

```powershell
cargo build --release
.\target\release\tinycorder.exe
```

The installer is built from a release build
with [WiX](https://wixtoolset.org/) 6.0.2 (`installer/build.ps1`).

## Linux

The Flatpak is built from the repository root with `flatpak-builder` and the Flathub
remote (the build has no network, so the crates are vendored first):

```sh
cargo vendor --locked vendor > /dev/null
flatpak-builder --user --install-deps-from=flathub --force-clean --install \
  build-flatpak packaging/flatpak/io.github._25Dark25.Tinycorder.yml
```

A build outside Flatpak needs the GStreamer development files, and a desktop entry named
`io.github._25Dark25.Tinycorder.desktop` in `~/.local/share/applications` for global hotkeys (the
desktop identifies apps by it; `packaging/flatpak` has one). Ubuntu/Debian package names:

```sh
sudo apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev   # to build
sudo apt install gstreamer1.0-pipewire gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
  gstreamer1.0-plugins-ugly gstreamer1.0-libav     # to record: VA-API, NVENC, x264, AAC, MP4
cargo build --release
```

It uses the first H.264 encoder that is installed and encodes a test picture: VA-API (Intel/AMD),
NVENC, x264, then OpenH264.

## macOS

Only Rust and the Xcode Command Line Tools (`xcode-select --install`) are needed (the
[README's macOS section](../README.md#macos-experimental) has one command that installs them and
builds the app). `packaging/macos/bundle.sh` builds `target/release/Tinycorder.app`, signed ad hoc so
that macOS remembers its permissions (`--universal` builds one for Apple silicon and Intel, though
the Intel half is not tested; it needs `rustup target add x86_64-apple-darwin`):

```sh
cargo build --release
packaging/macos/bundle.sh
open "target/release/Tinycorder.app"
```

A bare `target/release/tinycorder` also runs: its Info.plist (the permission texts) is embedded in
the executable, and macOS then asks for the permissions on behalf of the terminal it runs from.

The macOS code can be checked from Windows or Linux, without building it:

```sh
rustup target add aarch64-apple-darwin
cargo clippy --locked --all-targets --target aarch64-apple-darwin -- -D warnings
```

## Self-test

`--selftest` records the primary display plus desktop audio through the same pipeline as the app:

```powershell
.\target\release\tinycorder.exe --selftest 6 test.mp4            # 6 s at 1080p60
.\target\release\tinycorder.exe --selftest 6 test.mp4 pause 720  # pauses the middle third, 720p output
.\target\release\tinycorder.exe --selftest 6 test.mp4 replay     # also saves the last 3 s as test-replay.mp4
```

It prints captured, encoded and dropped frame counts.

## Website

The website in `site/` is published to GitHub Pages by `.github/workflows/pages.yml`, on each push
to `site/` and each published release; `sh site/build.sh OUT_DIR` builds it locally (it needs `gh`,
to fill in the latest release's version, sizes and hashes, and `perl`). `site/index.html` is one
template for every language and `site/i18n/<language>.json` holds its texts: each language must have
every text, or the build stops. The build writes one page per language (`/es/`, `/de/`…) with its
`hreflang` links, the FAQ as structured data, and `sitemap.xml`. The main page opens in the language
chosen before in the menu or, failing that, the first of the browser's languages the site has;
search engines, which crawl in English, see every page through the `hreflang` links. After each
deploy the workflow sends the pages in `sitemap.xml` to [IndexNow](https://www.indexnow.org/) (Bing,
Yandex and others), so those search engines recrawl them without waiting.

## How it works

```
screen (Duplication) / window (WGC) ─┐
webcam (Media Foundation) ───────────┴─► GPU canvas (region crop + webcam overlay)
                                                │
recording clock ───────────────────► video thread converts the canvas every 1/fps
                                     to NV12 (GPU shaders, or the video processor when scaling)
                                     into a queue; shaders for both if the driver cannot scale
WASAPI desktop + mic + app ─► mixer paced by the same clock (fills silence)
                                                │
      H.264 encoder (hardware, or software) + AAC encoder ─► packets ─┬─► MP4 writer
                                                    replay buffer (in memory) ◄─┘ ─► MP4 on save
```

- `src/app.rs`: user interface (egui) and recording lifecycle.
- `src/media.rs`: recording clock, encoded packets, recording file and replay buffer.
- `src/fmp4.rs`, `src/mp4.rs`: writing the fragmented MP4 (Windows and macOS), and turning it into a
  regular one, also after a crash.
- `src/capture.rs`, `src/camera.rs`, `src/audio.rs`: sources, preview and picture helpers, webcam
  overlay, audio inputs, noise suppression and mixer.
- `src/linux/`: the Linux side: ScreenCast portal (`portal.rs`), PipeWire capture (`capture.rs`),
  X11 screens (`x11.rs`), frames that stay on the GPU (`gpu.rs`), GStreamer encoding and MP4
  (`encoder.rs`), audio (`audio.rs`), webcam through the Camera portal (`camera.rs`), hotkeys
  through the GlobalShortcuts portal (`hotkeys.rs`), system calls (`sys.rs`).
- `src/mac/`: the macOS side: ScreenCaptureKit (`sck.rs`) for screens and windows (`capture.rs`)
  and desktop audio, microphones (`audio.rs`), VideoToolbox and AudioToolbox encoding
  (`encoder.rs`), webcam (`camera.rs`), hotkeys (`hotkeys.rs`) and system calls (`sys.rs`).
- `src/win/`: the Windows side: capture sessions (`capture.rs`), display duplication
  (`duplication.rs`), canvas, frame queue and encoder (`encoder.rs`), conversion to NV12
  (`nv12.rs`), small preview pictures (`preview.rs`), Media Foundation (`mf.rs`), WASAPI
  (`audio.rs`), webcam (`camera.rs`), hotkeys (`hotkeys.rs`) and system calls (`sys.rs`).
- `src/hotkeys.rs`: hotkeys as text in the settings; registering them is platform code.
- `src/config.rs`: settings and their defaults.
- `src/tray.rs`: system tray icon and its menu.
- `src/update.rs`: update check and *Update now* (Windows).
- `src/report.rs`: the *Report a bug* link and the text of *Help › Diagnostics…*.
- `src/i18n.rs`, `src/i18n/`: interface texts; English and Spanish are next to the code that shows
  them.
- `packaging/flatpak/`: the Flatpak manifest, desktop entry and AppStream metadata.
- `build.rs`: draws the icon and embeds it in the executable.
