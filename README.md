# Tinycorder

[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/17716/badge)](https://www.bestpractices.dev/projects/17716)
[![OpenSSF Scorecard](https://api.securityscorecards.dev/projects/github.com/25Dark25/Tinycorder/badge)](https://scorecard.dev/viewer/?uri=github.com/25Dark25/Tinycorder)

Lightweight screen recorder for Windows and Linux (macOS experimental), a small alternative to OBS
Studio for recording: on Windows a single ~8 MB `.exe`, on Linux a ~4 MB Flatpak, with no bundled
browser. The interface has the layout of OBS Studio, so OBS users find their way around it at once.

On Windows, recording 1080p60 with audio takes about 200 MB of memory and 1.5 % of the CPU
([how it was measured](#resource-use)).

**Website and downloads: <https://25dark25.github.io/Tinycorder/>** (in the same 11 languages as the
app)

> **Tinycorder is an independent project.** It is not affiliated with, endorsed by or sponsored by
> the OBS Project or OBS Studio, and contains no OBS code. "OBS" and "OBS Studio" are trademarks of
> their respective owners.

<img src="docs/images/main-window.png" alt="Tinycorder recording: the preview, the Sources, Audio Mixer and Controls docks, and the timer" width="838">

<img src="docs/images/record.webp" alt="Start Recording, a few seconds of recording, Stop Recording and the saved file" width="838">

**Contents:** [Quick start](#quick-start) ·
[Requirements](#requirements) ·
[Resource use](#resource-use) ·
[Tinycorder vs OBS Studio](#tinycorder-vs-obs-studio) ·
[Interface](#interface) ·
[Features](#features) ·
[Linux](#linux) ·
[macOS (experimental)](#macos-experimental) ·
[Configuration](#configuration) ·
[Known limitations](#known-limitations) ·
[Verifying a release](#verifying-a-release) ·
[Code signing policy](#code-signing-policy) ·
[Privacy](#privacy) ·
[Security](#security) ·
[Development](#development) ·
[License](#license)

## Quick start

1. Download Tinycorder from [Releases](https://github.com/25Dark25/Tinycorder/releases) (see
   [Requirements](#requirements)):
   - **Windows, installer**: `tinycorder-X.Y.Z-windows-x64.msi`. It needs no administrator rights,
     installs to `%LOCALAPPDATA%\Programs\tinycorder` and adds *Tinycorder* to the Start menu and, if
     you tick the box, to the desktop. A newer `.msi` upgrades it in place; uninstall it from
     *Settings › Apps*.
   - **Windows, portable**: `tinycorder-X.Y.Z-portable-windows-x64.zip`. Unzip it anywhere and run
     `tinycorder.exe`. To keep its settings in that folder too, see [Configuration](#configuration).
   - **Linux**: `tinycorder-X.Y.Z-linux-x86_64.flatpak`. Install it with
     `flatpak install --user tinycorder-X.Y.Z-linux-x86_64.flatpak` (it fetches the runtime from
     Flathub the first time). From 1.2.0 on, `flatpak update` keeps it up to date. Without
     downloading it first:
     `flatpak install --user https://25dark25.github.io/Tinycorder/flatpak/tinycorder.flatpakref`.
   - **Arch Linux**: an unofficial community package, which can be some versions behind. Follow
     the steps in [tinycorder-arch](https://github.com/jaweed3/obslite-arch): they add its signing
     key and its repository to `pacman`. To record it also needs an H.264 encoder, from
     `gst-plugins-bad` (VA-API, NVENC) or `gst-plugins-ugly` (x264).
   - **macOS**: experimental, one command builds and installs it; see [macOS](#macos-experimental).
   - **With Rust**: `cargo install tinycorder --locked` builds it from
     [crates.io](https://crates.io/crates/tinycorder), and running it again updates it. It needs what
     a build from source needs; see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).
2. On Windows, SmartScreen may warn the first time, as the files have no Windows code signature yet.
   They are signed with OpenPGP instead: [check your download](#verifying-a-release), then choose
   *More info* and *Run anyway*.
3. Press *Start Recording*, or `Ctrl+Alt+R`. By default it records the main display and desktop
   audio at 60 fps to your *Videos* folder. The microphone is off at first; turn it on with its
   switch in the *Audio Mixer*. On Linux, most desktops first ask which screen or window to share.

## Requirements

> **Status: stable (1.2.0).** Tested on one Windows 11 laptop and three Linux desktops;
> [docs/TESTING.md](docs/TESTING.md) says what was and was not verified. It has not had any security
> audit or independent code review. Most of the code was written with an AI coding assistant (Claude
> Code) and then built and tested as described there.

- **Windows** 10 version 2004 or later, or Windows 11. The N and KN editions need the Media Feature
  Pack to record (*Settings › Optional features*). A user reports hours of recording on Windows 10
  22H2 without problems.
- **Linux**: Flatpak and PipeWire, and either a desktop with the screen-sharing portal (GNOME, KDE
  Plasma and most Wayland desktops) or an X11 session, such as Cinnamon, MATE or Xfce on Linux Mint.
  Tested: GNOME 50 on Wayland (Ubuntu 26.04, in a virtual machine) with the x264 software encoder,
  COSMIC (Pop!_OS 24.04) with Intel VA-API, and Linux Mint 22.3 Cinnamon on X11 in a virtual
  machine.
- **macOS** 14 or later: experimental, built from source only; see [macOS](#macos-experimental) for
  what was and was not tested.
- **A GPU with a working driver** (NVIDIA, Intel or AMD). Its hardware H.264 encoder is used;
  without one, a software encoder takes over (more CPU). Tested on Windows: Intel Quick Sync, and
  the software encoder.

## Resource use

| | Idle (preview + audio) | Recording 1080p60 + audio |
|---|---|---|
| Windows: memory | ~80 MB | ~200 MB |
| Windows: CPU | ~0.3 % | ~1.5 % |
| Linux: memory | ~115 MB | ~225 MB |
| Linux: CPU | ~0.2 % | ~0.7 % |

<details>
<summary>How it was measured</summary>

On a laptop with an Intel Core i7-13620H (16 threads) and an RTX 4060 GPU, encoding on its Intel
integrated GPU, without a webcam; your numbers will vary. The CPU is a share of all 16 threads.

- **Windows 11**: private memory, idle on a still screen and recording with Quick Sync with the
  window open. About 15 MB of the recording figure is the converted frames the encoder is reading;
  if it briefly falls behind, up to about 22 MB more is set aside so that it does not drop frames.
- **Linux**: the Flatpak on Pop!_OS 24.04 (COSMIC, Wayland), recording the whole screen with VA-API;
  memory is the proportional set size (PSS) of every process in the Flatpak's sandbox. With VA-API
  (Intel, AMD) each frame stays on the GPU, as on Windows. With NVENC or a software encoder it is
  still copied and converted on the CPU, which costs more.

</details>

## Tinycorder vs OBS Studio

Tinycorder does one thing, record, and leaves out what it would need a much larger program for.

| | Tinycorder | OBS Studio |
|---|---|---|
| Windows installer: download / on disk | 3.3 MB / 8.3 MB | 185 MB / 588 MB |
| Windows, idle: memory / CPU | 89 MB / 0.2 % | 238 MB / 1.0 % |
| Windows, recording 1080p60: memory / CPU | 198 MB / 1.2 % | 477 MB / 1.1 % |
| Record the screen or a window, with desktop audio and microphone | ✓ | ✓ |
| Replay buffer | ✓ | ✓ |
| Recording kept after a crash | ✓ (fragmented MP4, repaired at the next start) | ✓ (MKV, or hybrid MP4) |
| Microphone noise suppression | ✓ (RNNoise) | ✓ (RNNoise, Speex, NVIDIA) |
| Separate audio tracks | each source, plus the mix | up to 6, chosen per source |
| Webcam | one, anywhere, any size | any number, anywhere |
| Region of the source | ✓ | ✓ (crop filter) |
| Scenes, several sources, filters, transitions | — | ✓ |
| Streaming | — | ✓ |
| Plugins, browser source | — | ✓ |
| Formats | H.264 + AAC in MP4 | H.264, HEVC, AV1… in MP4, MKV, MOV… |
| Interface languages | 11 | many |

Tinycorder uses less than half the memory and much less CPU idle; recording, about the same CPU.
These figures come from a separate test, with a window changing colour on the screen, so they differ
a little from the ones in [Resource use](#resource-use).

<details>
<summary>How it was measured</summary>

Measured on 2026-12-14 on the same Windows laptop, Tinycorder 0.9.11 and OBS Studio 33.0.3, 3 runs
each, alternating: the private memory and CPU time of all of each app's processes over 15 s, with
the window open and a window changing colour on the screen, desktop audio on, idle with the preview
and then recording the whole 1920×1080 screen at 60 fps, 12 Mbit/s, a keyframe every 2 s and no
B-frames. OBS Studio renders on the RTX 4060 and records with NVENC, its default on this laptop (its
Quick Sync encoder does not start here: `MFX_ERR_NOT_FOUND`); Tinycorder records with Quick Sync on
the Intel GPU that drives the screen. The sizes are the installers and the files each puts on disk
(for OBS Studio, its portable zip unpacked). The CPU is a share of all 16 threads; as a share of one
core, as the website gives it, it is 3.2 % (Tinycorder) and 15.7 % (OBS Studio) idle, and 19 % and 18
% recording.

</details>

## Interface

The layout of OBS Studio, its dark *Yami* palette and most of its wording, in the system's language
(change it in *Settings › General*):

- **Preview** on top, with a thin red frame while recording, yellow while paused. Right-click it to take
  a screenshot, or untick *Enable Preview* to stop drawing it: with something moving on the screen,
  Tinycorder then uses about a third less CPU while the window is open.
- **Sources**: *+ Add Source*, in the dock's title, adds a display, a window, the sound of one
  application or a webcam. Click a source (or right-click it) for its options: capture the cursor,
  *Stretch to 16:9* to fill the 16:9 frame with a narrower source, *Select Region…* or *Vertical
  Region 9:16…* (with a region selected, Stretch does nothing), or remove the application audio or
  the webcam.
- **Audio Mixer**: each channel has a stereo meter that holds its peaks, a mute button (also while
  recording) and a volume slider in dB: 100 % in the middle, up to +12 dB for a quiet source. The
  slider moves only when dragged by its handle, and a double click goes back to 100 %. The
  microphone is off at first: its switch turns it on, and off again.
- **Controls**: *Start Recording*, in blue; while recording, *Stop* with the elapsed time and a
  pause button. Below, the replay buffer's switch (with a *Save Replay* button while it runs),
  *Screenshot*, *Recordings* (opens their folder) and *Settings*. Closing Tinycorder while it records
  asks first; the recording is then stopped and saved.
- **Settings**:
  - *General*: language, notifications, copying screenshots to the clipboard, preview FPS and, on
    Windows, minimize to tray, hide Tinycorder from capture and update check at start-up.
  - *Recording*: folder, resolution, FPS and quality, with how much a minute takes; replay buffer
    time, with the memory it needs; separate audio tracks.
  - *Audio*: devices, microphone noise suppression.
  - *Hotkeys*: click a field and press the combination.
- **Status bar**: messages (a saved file with *Open* and *Show in folder* links), CPU usage,
  dropped frames and, while recording, the recording's size and the free space on its disk, in
  yellow below 5 GB. The window title shows the elapsed time too.
- **File** menu: *Take Screenshot*, *Show Recordings*, *Export Settings* (see
  [Configuration](#configuration)) and *Exit*. **Help** menu: *Check for updates…* (Windows),
  *Report a bug* and the version.
- **System tray icon**: grey when idle, in colour while recording, half transparent while only the
  replay buffer runs. Its menu has the recording, replay and screenshot actions; a left click shows
  the window.

## Features

### Picture

- **Display or window capture**, with or without the cursor. On Windows it uses the same APIs as OBS
  Studio: a display is duplicated (DXGI Desktop Duplication), which also records a game in exclusive
  full screen; windows go through Windows Graphics Capture, and a window that fills its screen alone
  (a game in full screen) is recorded by duplicating that screen.
- **Region recording**: drag a rectangle on the preview to record only that part.
- **Vertical 9:16 recording** for TikTok, Shorts or Reels: *Vertical Region 9:16…*, in the options of
  the source, gives a frame of that shape; click on the preview to place it (608×1080 on a 1080p
  screen), or drag to draw a smaller one.
- **Webcam overlay** (picture-in-picture): drag it on the preview to move it, or its corner to
  resize it, also while recording. It stays there for the next start.
- **Hardware scaling** to 1440p, 1080p or 720p (downscale only, aspect ratio preserved).
- **Constant frame rate** (30, 60 or 120 fps), suitable for video editors. When the screen does not
  change the last frame is repeated; when the machine falls behind, slots are skipped and reported
  as dropped frames. 120 is for screens of 120 Hz or more; sizes that H.264 cannot take at 120,
  such as 4K, are recorded at 60.
- **Screenshots** as full-resolution PNG, with the region and webcam applied, also copied to the
  clipboard, to paste them anywhere.
- **Sharp preview**, legible also for text, at 5 fps (up to 30 in *Settings › General*, which
  uses more CPU). The webcam in the preview follows the same rate. Recordings are not affected.

### Sound

- **Desktop audio and microphone**, mixed together. If they go over the maximum, a limiter lowers
  the volume at those moments instead of letting it distort, and the mixer says so.
- **Application audio** (Windows 10 version 2004 or later): the sound of a single application (and
  its child processes), e.g. a game without Discord, as its own mixer channel. Desktop audio then
  leaves that application out, so it is heard once.
- **Separate audio tracks** for editing (*Settings › Recording*, off by default): each source on its
  own track at its volume (Desktop Audio, Microphone, then the application), and the mix as the last
  track, which is what players play. Each extra track is another AAC encoder (192 kbps).
- **Microphone noise suppression** with RNNoise, like OBS's filter.

### Recording

- **H.264 + AAC in MP4**, which plays everywhere, with the GPU's hardware encoder (NVENC, Quick Sync
  or AMF on Windows), or a software encoder if the GPU has none. A keyframe every 2 s; BT.709
  colours, signalled in the file.
- **Recordings survive a crash**: if Tinycorder or the PC stops mid-recording (a crash, a power cut),
  the file keeps all but the last fraction of a second, and the next time Tinycorder starts it turns
  that file into a regular MP4.
- **Pause and resume** without gaps: paused time never reaches the file, in video or audio.
- **Replay buffer**, like OBS's: keeps the last 20 s (5–600, in *Settings › Recording*) in memory,
  and *Save Replay* writes them to a new MP4. It can run on its own or together with a recording;
  one started while it runs begins at once. When it stops by itself (the captured window was
  closed), what it held can still be saved. It takes about 30 MB of memory for 20 s at 1080p60 in
  medium quality.

### Around it

- **Global hotkeys** for start/stop (`Ctrl+Alt+R`), pause/resume (`Ctrl+Alt+P`), the replay buffer,
  saving a replay, screenshot, muting the microphone and push-to-talk (heard only while the hotkey
  is held; on Windows it can be Ctrl, Alt, Shift or Caps Lock alone). They work from any
  application, and each can have a second combination.
- **Hidden from capture** (Windows): like OBS's option, the Tinycorder window never appears in
  recordings or in its own preview.
- **11 languages**: English, Spanish, German, French, Italian, Polish, Brazilian Portuguese,
  Russian, Japanese and Chinese (Simplified and Traditional). Brazilian Portuguese was translated by
  a user; all the others but English and Spanish are machine translations, so corrections are
  welcome: each is one file in [src/i18n/](src/i18n/). Without a system font for Japanese or
  Chinese, Tinycorder shows in English and says why.
- **Update notice** (Windows): at start-up it asks GitHub for the latest release and, if there is a
  newer one, says so. Nothing is downloaded unless asked; *Settings › General* turns it off.
  - *Update now*, in a copy installed with the installer, downloads the new installer, checks it
    against its SHA-256 published by GitHub, closes, installs it and opens again. Not while
    recording or while the replay buffer runs.
  - The portable version links to the [website](https://25dark25.github.io/Tinycorder/), to download
    the new zip.
  - *Don't remind me* stops the dialog until the next release; *Help › Check for updates…* checks
    again at any time.

## Linux

The same interface and recordings, with what Linux desktops allow:

- **Screen or window**: *Sources › + Add Source › Screen or Window Capture…* asks the desktop, which
  shows its sharing dialog. With *Remember this decision* ticked it asks only once; choosing the
  source again asks again. Works on Wayland and X11 (through PipeWire).
- **Display Capture on X11**: in an X11 session each monitor is listed in *Sources › + Add Source ›
  Display Capture* and read directly, without a dialog, also where the desktop has no screen-sharing
  portal (Cinnamon, MATE, Xfce). It is the first source on a new installation there. X11 does
  not say when the picture changes, so it is read at the recording's frame rate, and at the
  preview's while not recording.
- **Global hotkeys** go through the desktop, which keeps them: Tinycorder proposes its combinations
  and GNOME asks to confirm them; they can be changed in the system's keyboard settings.
  Push-to-talk needs a desktop that tells when a shortcut is let go; otherwise the
  microphone stays on after the first press.
- **Webcam**: the desktop asks for permission the first time a camera is chosen.
- **Encoding** with GStreamer: VA-API (Intel/AMD) or NVENC if the GPU has them, otherwise x264.
  With VA-API the desktop's frames go to the encoder without leaving the GPU, the region and the
  webcam included.
- **Not on Linux**: application audio, minimizing to the tray, hiding Tinycorder from capture (Wayland
  cannot keep a window out of a capture) and the update notice. So a capture of the whole screen
  shows Tinycorder, with its preview inside itself; capture a window instead, or minimize Tinycorder
  while recording. Screenshots are copied to the clipboard on X11 only.
- **Privacy**: the Flatpak has no network access. It can use the display, the GPU, the sound
  server (desktop audio and the microphone; there is no portal for desktop audio) and the *Videos*
  folder; the screen, the webcam, hotkeys and any other folder go through the desktop, which
  asks. The full list, with the reason for each, is in
  [the manifest](packaging/flatpak/io.github._25Dark25.Tinycorder.yml).

## macOS (experimental)

Experimental and built from source only: there is no signed or notarized app and no macOS
release. I don't have a Mac to check it on, so reports that give the Mac model and the macOS
version help a lot.

To install it, paste this in *Terminal*. It installs the Xcode Command Line Tools (macOS asks
first) and Rust when they are missing, builds the latest release (about 5 to 15 minutes, with
3 GB of free disk space) and puts *Tinycorder* in *Applications*. Run it again to update:

```sh
curl -fsSL https://raw.githubusercontent.com/25Dark25/Tinycorder/main/packaging/macos/install.sh | sh
```

Built on the Mac itself, the app is not quarantined, so it opens without a Gatekeeper warning
although it is not notarized. It is signed ad hoc, which macOS ties to one build, so after each
update it asks again for the Screen Recording, Camera and Microphone permissions. To remove it,
delete *Tinycorder* from *Applications* and `~/Library/Application Support/tinycorder` (its
settings), and run `rustup self uninstall` if Rust is not used for anything else.

Native, without GStreamer: ScreenCaptureKit captures displays, windows and desktop audio,
VideoToolbox encodes H.264 and AudioToolbox AAC, written to the same fragmented MP4 that is
repaired after a crash.

- **Tested**, on macOS 27 on a MacBook Air (M4): Display and Window Capture, desktop audio, the
  built-in microphone and camera, regions, pause, the replay buffer, the preview, screenshots and
  recording from the interface.
- **Not tested yet**: *Application Audio Capture*, global hotkeys, the menu-bar icon's menu, other
  microphones and cameras, the message when microphone access is denied, Intel Macs, and macOS
  14, 15 and 26. It uses ScreenCaptureKit calls from macOS 14, so it does not run on older
  versions.
- **Permissions**: the first capture asks for *Screen Recording* (*System Settings › Privacy &
  Security*); macOS then wants Tinycorder opened again.
- **Not on macOS yet**: *Stretch to 16:9*, minimizing to the tray, hiding Tinycorder from capture (a
  capture of the whole display shows Tinycorder; capture a window instead, or minimize it),
  push-to-talk on a key alone and the update notice.

## Configuration

Everything is set from the interface (*Settings* and the docks) and saved in `settings.json`. Delete
that file to go back to the defaults.

| | Folder of `settings.json` |
|---|---|
| Windows | `%APPDATA%\tinycorder` |
| Linux, Flatpak | `~/.var/app/io.github._25Dark25.Tinycorder/config/tinycorder` |
| Linux, other builds (such as the Arch package) | `~/.config/tinycorder` |
| macOS | `~/Library/Application Support/tinycorder` |

The defaults: main display, cursor captured, desktop audio on, microphone off, 60 fps, native
resolution, medium quality, output to the *Videos* folder, hotkeys `Ctrl+Alt+R` and `Ctrl+Alt+P`,
Tinycorder hidden from capture, notifications off, screenshots copied to the clipboard, preview on,
update check on, 20 s replay buffer.

*File › Export Settings* saves a copy of the settings in use wherever you choose, as a backup or
to take them to another copy of Tinycorder. To make the portable version fully portable, for example
on a USB drive, save it as `settings.json` next to its `tinycorder.exe` (the portable version opens
that folder in the save window). From its next start, that copy keeps its settings there and leaves
`%APPDATA%` alone. Without that file nothing changes. The folder must be one Tinycorder can write to,
so not *Program Files*.

With *Show notifications* on (*Settings › General*), a notification says when a recording, a replay
or a screenshot has been saved or could not be, and when the replay buffer stopped by itself. On
Windows the app then registers its name for notifications in
`HKCU\Software\Classes\AppUserModelId\io.github.25Dark25.Tinycorder`; uninstalling removes it, and
with the portable version it can be deleted by hand. On Windows, a hotkey that starts or stops the
recording or the replay buffer, or that could not do what it was pressed for (with the reason),
also shows a small notice at the top of the screen for two seconds, kept out of every capture (a
notification there would end up in a recording of the screen).

Recordings are named after their start time (`2026-10-16 13-45-02.mp4`), and replays and screenshots
likewise (`Replay 2026-10-16 13-45-02.mp4`, `Screenshot 2026-10-16 13-45-02.png`), in the language
of the interface.

## Known limitations

### General

- The hardware encoder takes 0.2–1 s to start; that span is not recorded (the status bar shows
  *Starting…*).
- Until Tinycorder starts again, a recording cut short by a crash or a power cut is a fragmented
  MP4: it plays, but some players show no duration and some editors may not open it.
  `ffmpeg -i in.mp4 -c copy out.mp4` turns it into a regular MP4 too.
- One display or window source plus an optional webcam. No streaming, scenes, video filters or other
  codecs: Tinycorder only records.
- A window resized while recording keeps the recording's size: on Windows it is scaled down to
  fit (never up, so a smaller window stays sharp) and centred, with black around it; on Linux it
  is cropped or padded with black, except with *Stretch to 16:9* and a GPU, where it stays
  stretched to the frame.
- On a laptop with two GPUs the image is captured, and so encoded, on the GPU driving the display
  (usually the integrated one).
- A replay starts at a keyframe (one every 2 s), so it is up to 2 s longer than the maximum
  replay time.
- Noise suppression downmixes the microphone to mono.
- Hotkeys need Ctrl or Alt (F-keys excepted), and are off while Settings is open, except during a
  recording or while the replay buffer runs.

### Windows

- On Windows 10, Window Capture shows a yellow border around the captured window on screen (not in
  the recording), which apps can't remove; not while the window fills its screen (a game in full
  screen), nor with Display Capture.
- While the Windows session is locked, Windows delivers no new frames.
- A PC without a GPU driver (for example a virtual machine without graphics acceleration) cannot
  record: colour conversion needs the GPU's video processor.
- Push-to-talk can also be Ctrl, Alt, Shift or Caps Lock alone; while it is, Tinycorder is told of
  every key press (it looks only at that key), as Windows has no other way to watch a key alone.
  The key still does what it does in Windows: Caps Lock turns capitals on and off, Alt let go by
  itself selects the menu of the program in front, and Shift can bring up Sticky Keys or Filter
  Keys. On Left Ctrl, push-to-talk turns on about 40 ms late: Tinycorder waits to tell it from AltGr.
- With desktop audio set to a specific output device (not *Default*), desktop audio still includes
  the application captured on its own, so that application is heard twice. The application is
  chosen among applications with a window and found again by executable name; if it starts after
  Tinycorder, its audio is picked up when the recording starts.
- Minimize to tray keeps the window minimized and removes its taskbar button (a hidden window would
  stop handling hotkeys); it still appears in Alt+Tab.
- Neither the executable nor the installer has an Authenticode signature (they are signed with
  OpenPGP instead), so Windows SmartScreen may warn before running them the first time and the
  installer shows an unknown publisher.
- The installer is per user: each Windows account that wants Tinycorder installs it. Uninstalling
  keeps the settings in `%APPDATA%\tinycorder`.

### Linux

- With no network access, the Flatpak has no update notice of its own: `flatpak update`, or a
  software centre that updates Flatpaks, does it. Versions before 1.2.0 are not updated: uninstall them (the
  settings stay) and install the bundle of a newer one.
- A folder outside *Videos* can only be chosen with *Browse*, which grants access to it.
- Tested on GNOME in a virtual machine without a GPU, where the window is drawn in software (about
  6 % of a CPU core while idle and silent, more while the meters move), and on COSMIC with Intel
  VA-API. KDE Plasma, GNOME on X11, AMD and recording with NVENC have not been tested.
- Cinnamon, MATE and Xfce (Linux Mint and others) have no screen-sharing or global-shortcuts
  portal: the screen is captured with *Display Capture* (X11), but windows cannot be captured on
  their own and hotkeys do not work there; the status bar says so. Seen on Linux Mint 22.3
  Cinnamon in a virtual machine.
- COSMIC (Pop!_OS 24.04): its screen-sharing portal crashes now and then (a COSMIC bug).
  Tinycorder shares the screen again by itself; a recording keeps going, with the picture frozen
  for under a second. COSMIC has no global-shortcuts portal yet, so hotkeys do not work there (the
  status bar says so at start-up).

## Verifying a release

Each release zip, installer and Flatpak bundle has a detached signature (`.asc`) made with this
OpenPGP key:

```
A7FC EDEA D7E6 C343 7312  284A 442D A687 E0FF 73EE
```

1. Import the key and check that the fingerprint matches the one above **and** the one published
   in at least one other independent place (for example <https://github.com/25Dark25.gpg>):

   ```sh
   curl -sL https://github.com/25Dark25.gpg | gpg --import
   gpg --fingerprint A7FCEDEAD7E6C3437312284A442DA687E0FF73EE
   ```

2. Verify the signature of the zip (or, the same way, of the `.msi` or the `.flatpak`):

   ```sh
   gpg --verify tinycorder-1.2.0-portable-windows-x64.zip.asc tinycorder-1.2.0-portable-windows-x64.zip
   ```

   The output must say `Good signature` and show the fingerprint above.

3. Optionally, compare the file's SHA-256 with the one in the release notes:
   `sha256sum tinycorder-1.2.0-portable-windows-x64.zip`, or on Windows
   `Get-FileHash tinycorder-1.2.0-portable-windows-x64.zip -Algorithm SHA256`.

Releases after 0.8.0 also have a build provenance attestation from GitHub for each file. It shows
that the file was built by this repository's *Release build* workflow, and from which commit. With
the [GitHub CLI](https://cli.github.com/):

```sh
gh attestation verify tinycorder-<version>-portable-windows-x64.zip -R 25Dark25/Tinycorder
```

Releases after 0.9.9 also have that attestation as a file, `tinycorder-<version>.sigstore.json`,
to verify without asking GitHub for it (add `--bundle tinycorder-<version>.sigstore.json` to the
command above), and an SBOM in CycloneDX format for each system (`*.cdx.json`): the crates
compiled into the program, with their versions, licenses and hashes.

`gpg` ships with [Gpg4win](https://gpg4win.org/) and with Git for Windows.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committers and reviewers: [25Dark25](https://github.com/25Dark25). Pull requests from others
  are reviewed before merging, including changes to the workflows and build files.
- Approvers: [25Dark25](https://github.com/25Dark25).

Once signing starts, only `tinycorder.exe` and the MSI installer are signed, and only when built by
[`release-build.yml`](.github/workflows/release-build.yml) on GitHub's hosted runners from `main`.
Every signing request is approved by hand. Windows will then show *SignPath Foundation* as the
publisher.

Privacy policy: see [Privacy](#privacy). Tinycorder collects no data and has no telemetry. Its only
automatic network request is the update check at start-up (Windows only), on by default, which asks
GitHub for the latest version and can be turned off in *Settings › General*.

## Privacy

Tinycorder collects no data: no telemetry, no crash reports, no analytics, no accounts. Nothing it
records is uploaded or sent anywhere. Recordings, replays and screenshots are written only to the
folder in *Settings › Recording* (*Videos* by default; screenshots use the same folder), and the
settings to the file named in [Configuration](#configuration). On Windows it goes online only to
GitHub, in these cases:

- **Update check**, on by default: at start-up it asks `api.github.com` for the latest release.
  *Settings › General* turns it off. *Help › Check for updates…* makes the same request when you
  choose it.
- ***Update now***, only when you click it: it downloads the new installer from
  `github.com/25Dark25/Tinycorder/releases`.

Those requests carry nothing but the program's name and version (`tinycorder/<version>`); GitHub sees
your IP address like for any web page, under the [GitHub Privacy
Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
Links in the app (the website, a release page) open in your browser. For no network at all on
Windows, turn the update check off, or block Tinycorder in Windows Firewall. On Linux and macOS, Obs
Lite makes no network requests, and the Flatpak has no network access at all: `flatpak update`, or
your desktop, asks GitHub Pages for its new versions, not Tinycorder.

## Security

Please report vulnerabilities privately; see [SECURITY.md](SECURITY.md).

## Development

It needs Rust 1.95 or later and, on Windows, the MSVC Build Tools with the Windows SDK:

```powershell
cargo build --release
.\target\release\tinycorder.exe
```

[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) has the rest: building on Linux and macOS, the self-test,
the installer, the website and how the code is organised. Before a pull request, see
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE). Each release also ships `THIRD-PARTY-LICENSES.html` with the licenses of the crates
compiled into `tinycorder.exe`, generated with
[cargo-about](https://github.com/EmbarkStudios/cargo-about) (`cargo about generate --locked --fail
about.hbs -o THIRD-PARTY-LICENSES.html`).
