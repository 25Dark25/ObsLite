# Testing

## Automated

Run by CI on every push to `main` and every pull request that changes more than text (`*.md`),
`docs/` or `site/` (Windows and Ubuntu, Rust 1.95 and stable), together with clippy,
a release build, `cargo deny` and `zizmor` (a security lint of the workflows). `mf::software_encoder_encodes_the_canvas` is Windows-only.
The macOS code is checked from Linux (`clippy (macos)`), and `cargo deny` runs for the macOS targets
(`macos-deny`), for pull requests that change something the macOS build uses. The `macos` jobs, which
build it, run the `mac::` tests and try the install script on a Mac, run on every push to `main` and
for pull requests that change `src/mac/`, `packaging/macos/` or `ci.yml`. None of them is part of the
required `all-tests` check, as macOS support is experimental. CI also builds the MSI, validates it (ICE) and runs `installer/test.ps1`,
which installs it for the runner's user and checks the files, the *Tinycorder* Start menu shortcut,
that there is no desktop shortcut by default, the *Installed apps* entry and its icon, a clean
uninstall, an install with the desktop shortcut and an upgrade that keeps it, then an update of Obs
Lite 1.2.0, the application's former name, and what is left of it. The `flatpak` job does the same with
`flatpak update` (`packaging/flatpak/test-repo.sh`):

```powershell
cargo test --locked
```

Each test is named after what it checks: `cargo test --locked -- --list` lists them all.

These are skipped by default, as they need a graphics card, the network or the keyboard:

| Test | Checks | Run with |
|---|---|---|
| `win::encoder::a_hardware_encoder_that_fails_at_once_gives_way_to_the_software_one` | A hardware encoder shut down before its first frame: the recording goes on with the software one and is saved. | `cargo test gives_way -- --ignored` |
| `win::mf::hardware_encoders_give_their_memory_back` | Five rounds of a new device and hardware encoder: the process's GPU memory does not grow. | `cargo test --release give_their_memory -- --ignored` |
| `win::mf::two_recordings_at_once_have_an_encoder_each` | Of two hardware encoders open at once, the first goes on when the second is shut down. | `cargo test an_encoder_each -- --ignored` |
| `win::mf::a_still_picture_does_not_take_the_whole_bitrate` | A picture that does not change takes less than 70 % of the bitrate after two seconds. | `cargo test --release a_still_picture -- --ignored` |
| `win::hotkeys::another_key_held_down_is_seen` | Another key held down with push-to-talk's is seen. It presses Left Shift and F24. | `cargo test another_key_held_down -- --ignored` |
| `update::the_latest_installer_is_downloaded_and_checked` | The latest release's installer is downloaded and matches its SHA-256; with a wrong one it is refused. | `cargo test the_latest_installer -- --ignored` |
| `camera::resize_speed`, `capture::preview_downscale_speed` | How long scaling the webcam and the preview takes. | `cargo test --release _speed -- --ignored --nocapture` |

## Results

Capture and encoding need a GPU and a desktop session, which CI runners do not have, so they were
checked on real machines. What was checked, and what was not:

2026-12-26, changes by contributors together (#477, #479, #480, #482, #486, #487, #488), Windows 11,
Intel UHD with Quick Sync, 1920x1080, a release build next to the published 1.3.0:

| Check | 1.3.0 | The changes |
|---|---|---|
| A still desktop recorded for 8 s, High quality, 2 runs each | 2.53, 2.51 MB | 0.99, 0.99 MB, no frames lost |
| A page of text in several sizes recorded, the same frame of both decoded | | PSNR 58 dB between them, the letters look the same enlarged four times |
| Window open, preview at 30 fps, 3 runs each in turn: CPU / private memory | 62, 39, 44 ms a second / 90-92 MB | 36, 36, 29 ms / 90-92 MB |
| `tinycorder.exe` | 8,095,744 bytes | 8,540,160 bytes (most of it for screen readers) |
| What programs ask Windows to keep on | | Nothing before a recording, the screen and the PC during it, nothing after |
| *Start Recording* with the folder on a network address that does not answer | | The window answers in 7 ms at most during 22 s, then says that the path was not found |
| *Close to the system tray* on, window closed while recording | | The recording goes on, the window comes back and the file is saved |

Not verified here: the window on a virtual display or by Remote Desktop, a screen reader (tried by its
author with NVDA), a screen left alone until it would turn off, NVIDIA's encoder, Linux and macOS
(automated tests and clippy only).

2026-12-25, Windows 11, a laptop's Integrated Camera (1280×720 at 30 fps at most) captured by
itself, as *Record Only the Camera* does, by a test without a window in an optimized build. Two
recordings at 60 fps on the hardware encoder: every camera picture used (240 in 8 s), no frame
slot skipped, 0.8–1.0 s of CPU time in 8 s; only previewed at 5 fps, 0.5 s in 8 s. In a debug
build, a screenshot and a saved replay were right as well. Not verified: a USB capture card,
1080p at 60 fps, and unplugging the camera.

2026-12-24, minimized with nothing recording, Windows 11, Intel UHD with Quick Sync, 1920x1080 at
144 Hz, the published 1.2.0 and a release build of the change, portable copies with the same settings
(desktop audio on, microphone off, preview at 5 fps), a window changing colour every 15 ms on the
screen, 8 s each:

| Check | 1.2.0 | The change |
|---|---|---|
| Minimized after being shown: CPU, millions of cycles a second / private memory | 40.0 / 87 MB (one run) | 10.5, 13.7, 11.5 / 56, 55, 57 MB |
| Minimized from the start, 2 runs each alternating | 36.0, 34.4 / 65 MB | 10.8, 10.9 / 44 MB |
| Window shown | 107.7 / 91 MB | 104.3, 105.1, 101.0 / 90 MB |
| Recording started with its hotkey while minimized, 3 runs: the file is there after | 415, 306, 321 ms | 392, 276, 281 ms |
| Length of those recordings, the hotkey pressed again 3.0 s later | 2.82, 2.90, 2.90 s | 2.85, 2.92, 2.93 s |
| Sound of a steady tone in them, decoded, level every 20 ms | From the second 20 ms on, without a gap | The same |
| Screenshot with its hotkey while minimized | After 112 ms | After 341 ms, with the picture of that moment |
| The window comes back, the colour in its preview read every 30 ms, 3 times | A new picture within 0.2 s | The same, never black |

Of what is left minimized, about 10 million cycles a second are a thread of Intel's OpenGL driver,
which wakes at the screen's rate, also without vertical sync. Not verified by hand: Window Capture, a
display disconnected while minimized (only its test), Windows 10, and AMD and NVIDIA graphics cards.

2026-12-24, a smaller program, Windows 11, Intel UHD, 1920x1080 at 100 %, the published 1.2.0 and a
release build of the change: `tinycorder.exe` 8,679,936 bytes before, 8,106,496 now. The main window and
the first page of Settings in Spanish, Russian and Japanese are the same pixel for pixel, but for the
CPU figure. The icon Windows reads from the `.exe` is the same at 16, 24, 32, 48, 64, 128 and 256
pixels. Window open with something moving on the screen, 2 runs each alternating: 97 and 102 million
CPU cycles a second before, 99 and 103 now; 90 and 91 MB of private memory before, 90 and 92 now.
The tests that lay out dialogs and the window now use the program's own font. Not verified by hand:
Linux and macOS (automated tests and clippy only), and the installer's icon.

2026-12-25, a lower resolution without the driver's video processor (issue #437), Windows 11, Intel UHD
with Quick Sync, release build, the 1920x1080 screen recorded at 1280x720 and 60 fps for 6 s, three
runs each in turn, as usual and with the video processor made to fail with 0x80004005. As usual:
0.92-1.11 s of CPU, 156-157 MB at most. With our shaders instead: 0.72-1.14 s, 138 MB; 344 or 345
frames and none lost both ways, and before this change no recording. The two pictures look the same
side by side, enlarged twice. On Windows' software device, as on a PC without a graphics driver, a
1202x804 window recorded at 1076x720 with the software encoder lost no frames at 30 or 60 fps, with
little moving in it. Not verified: a graphics card whose driver fails by itself, a real PC without a
driver, Display Capture on the software device. A card that cannot draw into NV12 either still cannot
record.

2026-12-24, frames lost while a game fills an Intel graphics card (issue #447), Windows 11, Intel UHD
with Quick Sync, 1920x1080, release builds of `main` and of the change, alternating. In place of a
game, a full-screen window that draws a slow shader as fast as it can, with the number of its
picture in 16 black or white squares; 4 s self-tests at 60 fps, 2 runs each, decoded again with
Media Foundation to read the numbers:

| The window draws | `main`: frames in the file / different pictures, a second | The change |
|---|---|---|
| 135 a second | 60 / 60.0 and 56.6 | 60 / 56.7 and 57.3 |
| 92 a second | 55 / 49.2 and 48.6 | 60 / 56.6 and 56.7 |
| 63 a second | 46 / 38.6 and 40.1 | 60 / 52.7 and 52.2 |
| 41 a second | 29 / 23.9 and 26.2 | 60 / 35.5 and 37.0 |

No picture went back to an earlier one or had a square of two pictures, also at 120 fps. The window
draws as many pictures a second with either build. Low latency off alone, or converting ahead alone,
gained less: with the last window 36 % and 50 % of the frames were still dropped, 0 to 6 % with both.
A higher priority on the graphics card (`SetGPUThreadPriority`) changed nothing. With low latency off
and frames given back by count, as before, the encoder still held 11 to 13 % of the slots written
again under this load, also at 120 fps, where it was already off; none of them now. Without the load,
3 runs each, still screen and moving window: 0 lagged, the same CPU time (0.61 to 0.91 s and 0.67 to
0.83 s), private memory at its most 147 to 158 MB before and 164 to 171 MB now. The files of plain,
paused, 720p, 30 fps, 120 fps, replay and webcam recordings have every frame once, evenly spaced. A
replay ends up to four frames before the moment it is saved, 0.1 s at 30 fps; at 5 fps it was 0.8 s,
so below 30 fps low latency stays on, and nothing is missing. Not verified: older Intel graphics cards, NVIDIA and AMD ones (they keep low latency), and real games.

2026-12-23, Window Capture where Windows refuses part of what is asked (0x80004002, reported on
Windows 10): checked by the automated test, with a simulated Windows that refuses each call, and on
Windows 11, where nothing is refused, by the tests that capture a real window. Not verified: Windows 10
itself.
2026-12-23, Windows 11, Intel UHD with Quick Sync, debug build. A hardware encoder that fails before
its first packet: Quick Sync was shut down on purpose in the test above, and the recording went on
with Windows' software encoder and was saved. Not verified: a graphics driver that fails by itself.
2026-12-23, Linux Mint 22.3 in a VirtualBox VM, Flatpak 1.14.6. A Flatpak repository with a test key,
made from the released bundles: 1.0.0 installed from its new bundle updated to 1.1.0 with
`flatpak update`; so did 0.9.13, from its original bundle, once the new bundle of 1.0.0 was installed
over it; the `.flatpakref` installed 1.1.0. A repository signed with another key was refused, except
by the copy first installed from an original bundle: Flatpak leaves the signature check off there
(`flatpak remote-modify --user --gpg-verify --gpg-import=KEY tinycorder-origin` turns it on, checked).
CI repeats the installation, the update and the refusal (`packaging/flatpak/test-repo.sh`). Not
verified: GNOME Software, KDE Discover and Mint's Update Manager.

2026-12-24, from Obs Lite to Tinycorder, on GitHub's runners. Windows: Obs Lite 1.2.0, installed from
its release with a desktop shortcut, updated to this build: one entry in *Installed apps*, both
shortcuts with the new name and none with the former one, `obs-lite.exe` still there as the new
program, also after one more update, and nothing left once uninstalled. Linux: Obs Lite 1.2.0,
installed from its released bundle and pointed at a test repository, was replaced by `flatpak
update`, and the new application reads the settings of the former one. macOS: the install script
puts Tinycorder in place of the former application. On Windows 11, starting the `obs-lite.exe` left at the former path opened
Tinycorder and closed itself. Not verified: GNOME Software, KDE Discover and Mint's Update Manager.

2026-12-23, Windows 11, Intel UHD with Quick Sync, 1920x1080 at 100 %, debug build. Vertical region:
chosen from the options of the display, placed with a click on the preview and recorded: an MP4 of
608x1080, 231 frames in 3.85 s, without gaps. A smaller one, dragged up and to the left: 434x772.
Not verified by hand: Linux and macOS (automated tests and clippy only).

2026-12-23, Windows 11, Intel UHD with Quick Sync, 1920x1080 at 100 %. The new look of the window:
looked at in English and Spanish, and in German and Japanese at the smallest size (900x620),
idle, recording, paused, with a saved file, with three sources, on the four pages of Settings and in
the question asked when closing; no text was cut except the names of sources, and the shapes were
checked enlarged 4 times. A recording was started, paused and stopped with the new buttons.
Resource use against the version before, release builds, three runs of each in turn, not recording,
with the same quiet tone moving the desktop audio meter: 206 million CPU cycles a second (before,
211), 87 MB of private memory (86), 135 MB of peak working set (134); the `.exe` is 37 KB larger.
Not verified by hand: Linux and macOS (automated tests and clippy only).

2026-12-23, Windows 11, Intel UHD with Quick Sync, 1920x1080 at 100 %, debug build. Closing while
recording: the window's close button asked, with the recording going on; Escape closed the
question and the recording went on; closed again from the taskbar while minimized, the window came
back with the question; *Exit* closed Tinycorder and left a regular MP4 of 12.8 s, 766 frames,
without gaps. Not verified by hand: Linux and macOS (automated tests and clippy only), the tray's
*Exit*, and Cmd+Q on macOS.

2026-12-23, Windows 11, laptop's microphone, debug build. Turning Mic/Aux on in the mixer: with
the microphone off, its line shows below Desktop Audio; *Turn on* is greyed out while recording and
works once it stops: the channel appears with its meter moving, and the settings file has the
microphone on. Not verified by hand: Linux and macOS (automated tests and clippy only).

2026-12-23, Windows 11, 1920x1080, debug build. Copying screenshots: *File › Take Screenshot*
saved the PNG, said "Captura copiada y guardada en …", and the clipboard had a 1920x1080 picture
with the same pixels as the file (compared after decoding both). No new library: `arboard` was
already built in for the text fields. Not verified by hand: X11 and macOS (clippy only there).

2026-12-21, a chosen audio device plugged in or out between recordings (Windows, Linux, macOS):
starting a recording or the replay buffer lists the devices again when a device is chosen in
Settings, and restarts Desktop Audio or Mic/Aux when its input failed or runs on another device
than the one to use now. Checked by the automated tests and clippy in CI only. Not verified by
hand: unplugging a chosen USB microphone and starting a recording (this PC has no second audio
device).

2026-12-20, Windows 11, Integrated Camera and the laptop's microphone, debug build. Plain
errors: with *Let desktop apps access your microphone* and *... your camera* turned off in
Settings > Privacy & security, a test that opens the default microphone and the first camera got
"Tinycorder no tiene acceso al micrófono: actívalo en Configuración > Privacidad y seguridad >
Micrófono (0x80070005)" and the same for the camera (Spanish system); with both turned on again,
no error. Turning the same switches off only in the registry (ConsentStore, NonPackaged) had no
effect. Not verified by hand: an audio device or camera used by another app or unplugged, and a
screen too many apps capture at once (their codes are matched as above; a unit test covers the
wording and the code).

2026-12-20, Windows 11, Intel UHD with Quick Sync, 1920x1080. Separate audio tracks (#308):
`--selftest 4 out.mp4 tracks replay` (desktop audio with music playing, and the laptop's
microphone) wrote video and three audio tracks of the same length, Desktop Audio, Mic/Aux and the
mix, in the recording and in the saved replay. Decoded with Media Foundation, the Mic/Aux track
was near silence (-71 dBFS) and the other two at -34 dBFS, the mix with the microphone added.
Media Foundation (Windows' players) plays the last audio track and ignores the tracks' flags,
language and ids: in the first build the mix was the first track and Windows played the
microphone; with the mix last it plays the mix. Settings › Output shows the new row in Spanish,
sharp at 3x. Cost, release build, 20 s at 1080p60, desktop audio and microphone, 3 runs
alternated: one track 2.33-3.14 s of CPU and 153-154 MB peak working set, three tracks
2.13-3.28 s and 171-173 MB (two more AAC encoders, about 9 MB each). Not verified: which track
VLC, QuickTime, mpv, browsers and video editors play or show first (the file marks the mix as
the default and the others as alternatives, as ffmpeg does), and macOS (CI builds it).

2026-12-20, Linux Mint 22.3 Cinnamon (X11) in the VirtualBox VM, the Flatpak of this change built
by the Release build workflow. Separate audio tracks: `--selftest 6 out.mp4 tracks replay` wrote
video and three audio tracks of the same length through GStreamer's muxer, in the recording and
the saved replay; after `mp4::defragment` the audio tracks are in alternate group 1 with only the
last, the mix, enabled. The VM's desktop audio was silent (6-byte AAC packets) and its virtual
microphone and the mix carried the same faint noise.

2026-12-20, Windows 11, Intel UHD with Quick Sync, debug build. Graphics driver that cannot convert
the video (#357): with the converter made to fail with E_FAIL (0x80004005), as a GeForce GT 240
on Windows 11 does, `--selftest` stopped with "el controlador gráfico no puede convertir el vídeo:
Error no especificado (0x80004005)" in Spanish; before, only "Error no especificado (0x80004005)".
Not verified on such a card.

2026-12-19, Windows 11, Intel UHD with Quick Sync, 1920x1080 at 100 %, release builds. Large
mouse pointer (#346): with the pointer set to 128 px in Settings › Accessibility, Windows still
gives the standard 32x32 picture through `GetIconInfo`, which is what was drawn before, while the
screen duplication gives the shape as shown, 128x128. With this change a screenshot of a screen
recording shows the pointer at its full size with its hot spot on the pointer's position, crisp
when zoomed 3x; back at the standard size it is the same 32 px arrow as before. Window Capture
already showed the large pointer, as Windows draws it there. Cost, main against this change,
recording 20 s, runs alternated: 2.84-3.70 s of CPU against 2.48-3.34 s, peak working set
153.7-154.0 MB against 154.1-154.3 MB; the executable grew by 2,560 bytes. The shape is read only
when it changes. Not verified by hand: a monochrome or inverting pointer on the screen (their
drawing is covered by the tests above).

2026-12-19, Linux Mint 22.3 Cinnamon (X11, 1024x768, 24-bit) in the VirtualBox VM without a GPU,
the Flatpak of this change built by the Release build workflow. X11 Display Capture: on a new
installation the source is *Display Capture · Display 1 (1024×768) VGA-1*, with no dialog, and the
preview shows the screen with the pointer; *+ › Display Capture* lists the monitor. A 20 s
recording played as 1024x768 at 60 fps, 21.8 s; a screenshot from *File* kept its colours (the
red record dot stayed red) and the pointer was drawn with its outline. CPU of the capture thread
alone (reading the screen, drawing the pointer, the preview picture and handing frames to the
encoder): 0.75 s in 20 s with the preview at 5 fps, 1.6 s in 20 s recording at 60 fps, about
1.3 ms a frame; the whole app used 6.6 s and 15 s, most of it drawing the window in software
(llvmpipe) and x264. Two monitors, made by splitting the screen with `xrandr --setmonitor` into
512x768 at x 0 and 512x768 at x 512: both listed, *Display 1 (512×768) izquierda* chosen on its own,
*Display 2* showed exactly the right half with the pointer in its place, and recorded 512x768.
*Screen or Window Capture…* fails there, as Cinnamon has no portal, and now says "this desktop does
not offer screen sharing to apps: use Display Capture". In this VM x264 drops frames while
recording (59 % at 60 fps, shown in the status bar): the encoder's clock asks for 60 pictures a
second and repeats the newest one when none is new, so the drops are x264 falling behind on two
slow virtual cores mostly taken by drawing the window, not the capture.

2026-12-19, Windows 11, Intel UHD with Quick Sync, release build. Recording's size and free space:
recording the screen in Spanish, the status bar read "15 MB · 784 GB libres" at 20 s, with the
file at 14.7 MB and Windows reporting 783.9 GB free on the disk; the tooltip reads *Tamaño de la
grabación y espacio libre en el disco*. A build with the limit raised showed the text in yellow
with *Queda poco espacio en el disco: la grabación se detendrá si se llena.* Cost, main against this change, recording 20 s, runs
alternated in both orders: 2.42-3.69 s of CPU (9 runs, mean 3.03 s) against 2.05-3.80 s (10
runs, mean 3.04 s), peak working set 236.3-242.0 MB against 236.4-242.1 MB. The executable grew
by 4,608 bytes. Not verified: a disk really below 5 GB, and Linux and macOS (their free space
comes from `statvfs`, and on macOS, since, from `statfs`).

2026-12-19, Windows 11, 1920x1080 at 100 %, MSI from the Release build workflow (unsigned).
Installer pictures: installed with the full interface, every page was checked; the welcome and
finish pages show the dark panel with Tinycorder's icon, the other pages the white banner with the
icon at the right, at their exact size and without WiX's red pictures. The MSI is 3,469,312
bytes, 53,248 less than before. The official 0.9.12 was installed back afterwards and its
executable matched the release.

2026-12-19, Windows 11, release build. With Settings open, the real mouse pointer over *Report a
bug* is the pointing hand, over the version next to it the text cursor, and over empty space the
arrow, read from Windows with `GetCursorInfo`.

2026-12-19, Windows 11, Intel UHD with Quick Sync, 1920x1080 at 100 %, release builds. Interface
polish, checked by hand in Spanish, German, Russian and Japanese, with screenshots zoomed 6-16x:
the text is Segoe UI and the titles Segoe UI Semibold; the Display, Window, Application Audio
and Camera icons of the Sources list and the stop square sit on whole pixels, with sharp edges;
a left click on a source opens its options, as a right-click does, and the row stays blue while
they are open; with the chosen window closed, the preview shows *+ Add Source*, whose menu adds a
display; while recording, *Stop Recording* is red and the window title reads "● 00:00:06 ·
Tinycorder", "00:00:15 · Tinycorder · Paused" while paused, and "Tinycorder" again once stopped; the saved
recording shows a green check mark and a *Show in folder* link; the *Help* menu has *Check for
updates…*, *Report a bug* and the version. The longest labels (German, Russian) fit the docks.
Cost, main against this change, three alternating runs of each: idle with the preview on for 20
s, 0.45-0.67 s of CPU against 0.41-0.63 s, peak working set 134.7-135.4 MB against 134.9-135.3
MB; recording 20 s, 2.81-3.13 s of CPU against 2.47-3.11 s, peak working set 236.3-236.8 MB
against 236.6-241.2 MB. Segoe UI is mapped from the Fonts folder, not read into memory. The
executable grew by 31,744 bytes (8,433,152 to 8,464,896). Not verified: other screen scales
than 100 %, Linux and macOS (they keep the bundled font; CI builds and tests them).

2026-12-18, Linux Mint 22.3 Cinnamon (X11) in a VirtualBox VM, xdg-dbus-proxy 0.1.5, Flatpak
1.14.6. The 0.9.11 Flatpak showed "D-Bus handshake failed: Unexpected EOF during handshake" and
"Invalid message header read" warnings, as reported in #328. The Flatpak of this change, built
by the release workflow, showed neither: it reached the portals. Screen capture still fails on
this desktop, for another reason: Cinnamon has no screen-sharing portal (only the XApp and GTK
portals are installed), so no screen can be asked for. Not verified: a desktop with an
xdg-dbus-proxy older than 0.1.6 and a screen-sharing portal, such as Ubuntu 24.04 with GNOME. The
Flatpak bundle shrank from 4,419,480 to 4,221,984 bytes.

2026-12-18, Windows 11, Intel UHD with Quick Sync, 1920x1080, release build. Colours: a full-screen
chart of 18 flat patches (black, greys, white, red, green, blue, cyan, magenta, yellow, a skin
tone, orange and four darker colours) was recorded with `--selftest` and one frame decoded with
Media Foundation, both to NV12 and to RGB32 by Windows' own converter. Every patch came back
within 1 of its screen value (0-255) in each channel, before and after this change. Read as
BT.601 instead, the same frame is up to 22 off (pure red 233 instead of 255); read as full range,
up to 20 (black 16, white 235). The MP4's `colr` box said BT.709, limited range, but Quick Sync's
SPS had no colour description; after this change it gives BT.709 primaries, transfer and matrix
(1, 1, 1), the same in the `avcC` and in every keyframe. The release exe grew by 8 KB (8,408,576
to 8,416,768 bytes). Nothing changes per frame: only a keyframe's SPS is rewritten, once every
2 s.

2026-12-18, Windows 11, Intel UHD with Quick Sync, 1920x1080, release builds of `main` and of this
change. Chroma is now the average of each 2x2 block instead of the left column of each pair.
Red crosses with lines 1 to 16 pixels wide, on white and on dark grey, were recorded with
`--selftest` and shown full screen in VLC 3.0.24; the screen was read back pixel by pixel. Pure red
(255, 0, 0) on screen showed as follows in VLC, the vertical lines before and after (horizontal
lines did not change, as the two rows were averaged already):

| Vertical red line | Before | After |
|---|---|---|
| 1 pixel wide, odd column | grey (54, 54, 54) | 129, 34, 33 |
| Left edge of a wider shape, odd column | 104, 40, 40 | 180, 20, 20 |
| Right of a shape, on dark grey | red (180, 0, 0) spilled one pixel | 106, 11, 11, as on the left |

A one-pixel line still shows darker than on screen: with chroma at half size (4:2:0) a red line
cannot keep its colour. A test of moving the brightness to make up for the lost colour gave almost
nothing (a one-pixel line 155, 27, 27 became 170, 43, 43) and was left out. Recording 1080p60 of a
moving window, 3D engine 5.2-6.2 % before and 5.0-6.4 % after (6 runs each), CPU 459-539 and
492-536 million cycles a second (4 runs each, in ABBA order): no difference. The release exe grew
by 1 KB.

2026-12-18, Windows 11, 1920x1080, release build, in German. Small text at 11 px instead of 9: the
status bar, the version in Settings and the note under the hotkeys are larger and sharp at 3x;
the longest hotkey row and the Settings footer still fit, and the status bar keeps its height.

2026-12-19, Linux Mint 22.3 Cinnamon (X11) in a VirtualBox VM, the Flatpak of this change built by
the release workflow. *Report a bug* in Settings opened the form in Firefox through the portal,
with version `0.9.11`, install `Linux Flatpak` and system `Linux Mint 22.3, X-Cinnamon, x11` in
the link (GitHub asked to sign in first, as the VM has no account).

2026-12-18, Windows 11 26H2 (build 26300), Intel UHD + RTX 4060 Laptop, debug and release builds.
*Report a bug* in Settings, in Russian (the longest label): the link sits next to the version
with room to spare, its hover text shows, and the text is sharp at 6x. A click opened the form on
GitHub in the browser with the version (`0.9.11`) and the system (`Windows 11 26H2 (build 26300),
Intel(R) UHD Graphics + NVIDIA GeForce RTX 4060 Laptop GPU`) filled in. The install kind was in
the link too (`Windows portable zip`), but the form still had a list there, which GitHub does not
fill from a link; it is a text field from this change on, so that part shows only once it is on
`main`. With the small text at 11 px (#337) the link still fits in Russian, with room to spare.
Nothing is read until the link is clicked. The release exe grew by 9 KB (8,416,768 to 8,425,984
bytes).

2026-12-10, macOS 27.0.1, MacBook Air (M4), Rust 1.99, release builds. Recording now hands
ScreenCaptureKit's frames to VideoToolbox in GPU memory instead of copying them; CPU is one core,
by `/usr/bin/time -l` over a 10 s `--selftest` (start-up included) and, steady, from `ps` between
3 s and 8 s, with desktop audio, on a mostly still Retina display (3420×2224); webcam is the
self-test's stand-in picture:

| Self-test | CPU before (whole / steady) | CPU after (whole / steady) | Peak memory before / after |
|---|---|---|---|
| Whole display, 3420×2224 at 60 fps | 58–63 % / 70–71 % | 12–13 % / 13–14 % | 134–145 MB / 57 MB |
| 720p output | 36–38 % / 47 % | 12 % / 10–13 % | 112 MB / 12 MB |
| 960×540 region | 10–11 % / 11 % | 13 % / 11–12 % | 17 MB / 15 MB |
| Webcam on the whole display | 80–85 % / 85–86 % | 17–19 % / 14–24 % | 172–181 MB / 123 MB |

About 11–13 % is there in every case, before and after, whatever the size: a profile shows
the audio mixer and the frame producer's thread as the busiest, each well under 5 %.

In the app itself (2026-12-11, same Mac, release build with the second review's fixes): whole
display at 3420×2224 and 60 fps, the MacBook Air camera on, a YouTube video playing with its sound
and the preview shown. Sampled once a second for 20 s while recording:

| In the app | CPU (one core) | Memory (`phys_footprint`) | Frame slots missed |
|---|---|---|---|
| Whole display, real camera, video playing | 45–57 % | 878–944 MB | 82 of 1943 (4 %), one at a time, in 32 s |

CPU is from `ps`. Memory is `phys_footprint` by `footprint`, the figure in Activity Monitor's
*Memory* column; the resident size leaves out the GPU surfaces queued for the encoder. Most of it
is *Malloc Large*: after an earlier recording with the camera, `footprint` put 523 MB there,
while `heap` counted only 93 MB of live allocations in all. Where the rest comes from is not
known yet. The file decodes without errors, with a keyframe every 2 s.

| Step | Result |
|---|---|
| Self-tests: whole display, 720, region, webcam, Window Capture, and pause + replay + preview + shot | 0 frames dropped; every file and the replay decode without errors; the region is cropped and the stand-in webcam is bottom right; audio now ends within 0.07 s of the video (was 0.15 s short) |
| Recording from the interface's buttons, 21 s with a video playing, before the change to GPU memory | 3420×2224 at a steady 60 fps (every frame 1/60 s apart), a keyframe every 2 s, desktop audio in the file |
| Recording from the interface at 1080p, with the MacBook Air camera and the built-in microphone | 1660×1080, every frame 1/60 s apart (0 of 362 missed), a keyframe every 2 s; the webcam bottom right from the third frame; the microphone the same on both sides (mono), set in *Settings › Audio*; decodes without errors |
| The same at the display's 3420×2224 | 17 of 347 and 51 of 1690 frame slots missed (3–5 %): the hardware encoder falls behind while the camera and the preview run too. The old build misses about as many under that load (19 against 24 in an 8 s self-test with the interface open); with nothing else running neither misses any |
| *Display Capture* menu, and a missing Screen Recording permission | Displays labelled in pixels (`Display 1 (3420×2224)`); without the permission, its message in the status bar and the + menu. An ad-hoc signed app counts as a new app for each build, so the permission has to be given again (`tccutil reset ScreenCapture io.github.25Dark25.Tinycorder`) |
| *Stretch to 16:9* | Not in the source's menu on macOS |
| **Not checked** | The microphone permission message when access is denied, hotkeys and the menu-bar menu, Application Audio Capture, macOS 14, 15 and 26, Intel Macs |

2026-12-09, macOS 27.0.1 on Apple silicon (Retina display, 1710×1112 points), Rust 1.99, release
build; the files were checked with AVFoundation (tracks, durations, every sample decoded):

| Step | Result |
|---|---|
| Self-test, 4 s, whole display | 3420×2224 at 60 fps, VideoToolbox hardware encoder, 0 dropped; plays, every frame decodes, AAC stereo 48 kHz |
| Self-test 6 s with pause, replay, 720, preview, shot and webcam, a sound playing | 4.37 s file (pause left out), 1106×720; desktop audio heard in the file and the replay (3.2 s from a keyframe); 37 preview pictures; 3420×2224 screenshot; the stand-in webcam bottom right |
| Self-test with a region, and with Window Capture | 960×540 region; a VSCodium window at its pixel size |
| Interface, idle with the preview | Display Capture and Desktop Audio by default, menu-bar icon, CPU 1.8 %, 146 MB footprint |
| `packaging/macos/bundle.sh`, and `--universal` | Ad-hoc signed `.app` with its icon; universal (arm64 + x86_64) executable |
| **Not checked** | Microphone and webcam capture on a real device (only device listing), recording from the interface's buttons, hotkeys and the menu-bar menu, Application Audio Capture, and macOS 14 or 15 |

2026-10-16, Windows 11, RTX 4060 Laptop GPU, Rust 1.99, on commits `96413f0` and `b6cdad1` (with the
settings BOM fix):

| Step | Result |
|---|---|
| Self-test, 6 s and 15 s at 1080p60, screen in motion | 60 fps exactly, 0 dropped frames, AAC stereo 48 kHz |
| Self-test with pause, 720p | 3.65 s, 1280×720, 60 fps |
| Interface flow | Valid file; status bar shows the saved path |
| Hotkeys: record, pause 2 s, resume, stop | 5.63 s file (pause excluded) |
| Window shrunk, grown, then closed | Recording stopped on close; valid file (7.03 s, 626×392, 30 fps); status bar kept *Grabación guardada en …*; source deselected |
| Every desktop and microphone device (2 + 2) | No errors; signal on the active devices |
| Exit while recording, and right after *Detener* (while saving) | File finalized in both cases (3.67 s, 1080p30); app exits in 0.2 s |
| Settings *Aceptar* / *Cancelar* | *Cancelar* kept 30 fps after picking 60; *Aceptar* wrote `fps: 30` to `settings.json` at once and the next recording was 30 fps |
| Release workflow artifact (`b6cdad1`), `--selftest 3` | Hashes match the run log; 2.73 s, 1080p60, 0 dropped frames |
| Resource use | Idle ~85 MB private / 0.3 % CPU; recording 1080p60 ~180 MB / 1.1 % CPU |

2026-10-16, Windows 11, RTX 4060 Laptop GPU, Rust 1.99, `features` branch:

| Step | Result |
|---|---|
| Language | English and Spanish switch live; source label "Pantalla 1" / "Display 1" follows |
| Hide from capture | A GDI screenshot of the desktop shows what is behind the window |
| Screenshot | Context menu and `Ctrl+Alt+S`: 1920×1080 PNG with correct colours |
| Hotkeys | `Ctrl+Alt+S` and `Ctrl+Alt+M` assigned by pressing them; both worked; a stray "Ctrl+ControlLeft" capture was found and fixed (test added) |
| Region | 840×504 region: recording 840×504 at 60 fps, screenshot 840×504 with the selected content |
| Noise suppression | Built-in microphone, quiet room: noise floor about −76 dBFS off, −105 dBFS on |
| Tray | Taskbar button removed when minimized; hotkey recording while minimized (3.82 s); tray menu start/stop (5.44 s); left click restores |
| Webcam | Added from *+ › Video Capture Device*; overlay in the chosen corner of preview and recording. Static window recorded with a 400×300 region and the webcam: 400×300, 60 fps, the camera corner changes every frame while the rest does not |
| Black frames | Before the fix, counted with ffmpeg: 1 per 15 s on the screen without webcam (also on `main`), 5 per 15 s with it, up to 27 per 10 s in a debug build. After: 0 in 5 webcam recordings and 5 self-tests (6–15 s each), 0 lagged frames |
| Preview sharpness | Preview drawn at about 1170 px wide on a 1920×1080 display: text in it is legible (it was 640 px, one pixel per block). Idle CPU 4.2 → 7.5 % of one core (0.3 → 0.5 % of 16 threads), private memory 95 → 98 MB (105 MB maximized) |
| Update notice | A build labelled 0.2.0 queried the real GitHub API at start-up and showed "Nueva versión 0.2.1 disponible" in the status bar |
| Application audio | A PowerShell window looping a 440 Hz tone: captured on its own at −14 dBFS while VSCodium, captured at the same time, gave silence; recording with desktop audio off had the tone (mean −14.1 dB, ffmpeg volumedetect); mixer channel and source row shown |

2026-10-18, Windows 11, laptop with Intel UHD and RTX 4060 GPUs, new encoding engine (capture
and so encoding on the Intel GPU, *Intel Quick Sync Video H.264 Encoder MFT*):

| Step | Result |
|---|---|
| Self-test 6 s 1080p60 | 350 frames, 60 fps, H.264 High, AAC-LC 48 kHz stereo, keyframes at 0/2/4 s, BT.709 signalled, 0 black, 0 decode errors |
| Self-test with pause, 720p | 1280×720, 3.88 s, 233 frames, 0 black |
| Window grown and shrunk while recording | Cropped / padded with black as documented; 0 black frames, 0 decode errors |
| Region | Region past the right edge clipped to 520×360; 0 black frames |
| Black frames, 15 s with webcam | 890 frames, 0 black |
| Application audio with a region | Tone at −14.1 dB mean, desktop audio off |
| Audio/video sync, 10 min | 35 993 frames, 0 lagged; offset 0.211 s at the start and 0.207 s at the end (the same 0.2 s as 0.2.1, so it comes from the test signal); video 599.88 s, audio 599.87 s; private memory 225 → 229 MB |
| Software encoder | 1080p60: 359 frames, 0 lagged, about one CPU core; 720p with pause: 239 frames; correct colours |
| Resource use | Idle 98 MB / 0.5 % CPU; recording 1080p60 270 MB / 1.5 % CPU (0.2.1: ~350 MB / 1.3 %) |
| Replay buffer | Self-test with `replay`: 3 s asked, 4.83 s saved (from the keyframe before), audio −14.1 dB. In the app: two replays of 20.87 s and 20.90 s, first frame a keyframe, 0 decode errors; a recording started while it ran lasted 6.00 s for 6 s between hotkeys (forced keyframe), and another, paused 2 s, lasted 5.03 s with a 440 Hz tone at −14.1 dB; private memory 280 MB with both running. A bug where stopping a recording without the replay buffer left the MP4 unfinished was found here and fixed before commit. Not tested: the new tray menu items |

2026-10-18, installer (WiX 6.0.2), same machine:

| Step | Result |
|---|---|
| `installer/test.ps1` | All 23 checks passed (install, uninstall, desktop shortcut, upgrade 0.2.1 → 0.2.2 keeping it, clean uninstall) |
| Installer, interactive | Welcome, *Shortcuts* (box unticked), *Ready*, *Completed*; no UAC prompt; installed to `%LOCALAPPDATA%\Programs\tinycorder`; MSI 3.1 MB. Started from the Start menu shortcut, whose icon is the tinycorder one |
| `wix msi validate` | Passes; warnings ICE69 (shortcut and executable in different components of the same feature) and ICE91 (per-user folder), expected for a per-user package |

2026-10-18, release preparation for 0.3.0 (`main` plus the version bump), same machine:

| Step | Result |
|---|---|
| Automated tests and clippy | 33 passed; clippy clean |
| Self-test 6 s 1080p60, 440 Hz tone playing | 352 frames, 0 lagged, 5.87 s, audio −14.0 dB |
| Self-test with pause, 720p and `replay` | 1280×720, 3.87 s, 0 lagged, audio −14.1 dB; replay 3.85 s with audio |
| `installer/test.ps1` on the 0.3.0 MSI | All checks passed |

2026-10-22, Linux: Ubuntu 26.04.1 LTS (GNOME on Wayland, PipeWire, GStreamer 1.28.2) in a Hyper-V
VM without a GPU, so x264 in software; desktop audio through the VM's dummy output's monitor:

| Step | Result |
|---|---|
| Portal | The sharing dialog appears once ("Remember this decision" ticked); later sessions start without it (restore token), in under 0.1 s |
| Self-test 8 s with `replay`, test pattern moving and a 440 Hz tone | 1024×768, 60 fps, 479 frames, 0 lagged; H.264 High (x264) + AAC-LC; audio −33.2 dB; 0 decode errors; first frame a keyframe; replay 3.92 s with audio. About 3 s of CPU for 8 s of recording; 117 MB peak memory |
| Interface flow | The app starts with the preview of the shared screen, the desktop's sharing indicator and the tray icon (red while recording); *Start/Stop Recording* saved a 7.6 s file (456 frames at 60 fps, AAC) to `~/Vídeos` |
| Bug found and fixed | Audio was missing from files: video packet times carried GStreamer encoders' 1000-hour offset, so all audio fell before the file's start. Times are now running times (test added; it fails without the fix) |

Later the same day, hotkeys and webcam, same VM; a desktop entry for `io.github._25Dark25.Tinycorder`
installed in `~/.local/share/applications`, as the Flatpak will have:

| Step | Result |
|---|---|
| Automated tests and clippy | 41 passed; clippy clean on 1.95 and stable (Linux and Windows); 38 passed on Windows |
| Hotkeys | GNOME's *Add Keyboard Shortcuts* dialog listed the proposed combinations; `Ctrl+Alt+R` started a recording with another window focused, `Ctrl+Alt+P` paused and resumed it, `Ctrl+Alt+R` stopped it: 24.65 s file (1479 frames, AAC, 0 decode errors), pauses excluded. Without the desktop entry the portal refuses ("An app id is required") and the status bar says so |
| Webcam | A virtual camera (`v4l2loopback` fed with a GStreamer test pattern). Before access is granted, *Video Capture Device* shows one "Camera" entry and nothing is asked; choosing it brings GNOME's *Allow Tinycorder to Use the Camera?* dialog; then the overlay shows in the preview and in an 8.45 s recording (507 frames, AAC) and the desktop's camera indicator is on. After a restart the camera comes back without asking and the menu lists it by name; choosing it by name works. Without the desktop entry GNOME asks generically ("Allow Apps…") and the camera works too |
| Bugs found and fixed | GNOME refused the camera dialog ("Only the focused app is allowed to show a system access dialog") because the window did not carry the app id; it does now. The camera list showed each camera twice; it is deduplicated |

Not verified on Linux: VA-API and NVENC encoders (no GPU in the VM), a real microphone (the VM has
none), a real webcam, removing the webcam (the camera indicator should go off), denying camera
access, X11 sessions, desktops other than GNOME.

Mix limiter, same VM: a 440 Hz tone at 0.7 on the desktop (a null sink) and a 660 Hz tone at 0.7 on
a virtual microphone (a second null sink's monitor), so the mix reaches 1.4. Distortion is the
energy away from the two tones in seconds 1–5 of the file's audio:

| Step | Result |
|---|---|
| Automated tests and clippy | 43 passed on Linux, 40 on Windows; clippy clean on 1.95 and stable (both) |
| Before (`main`) | Both meters at −3.1 dB and no notice; distortion −15.3 dB, clipping harmonics at 220, 860, 1540 and 1740 Hz |
| After | *Mix at its limit* shown while recording; distortion −28.3 dB, no clipping harmonics: what is left sits next to the tones, the gain following peaks that change as the two captures drift in phase |
| Reference: each tone at 0.35 | No notice; distortion −34.6 dB (the floor of capture and AAC) |

2026-10-23, Flatpak, same VM: runtime `org.freedesktop.Platform` 26.08 (GStreamer 1.28.6, x264 from
its codecs-extra extension), built with `flatpak-builder` 1.4.8 and installed from the bundle:

| Step | Result |
|---|---|
| Build | 3 min; the app is 11.6 MB installed, the bundle 3.6 MB; `desktop-file-validate` and `appstreamcli validate` pass; permissions as listed in the manifest |
| Install and start | *Tinycorder* in the dock with its icon after the session reloads Flatpak's exports (only needed once, after installing Flatpak itself) |
| Sharing dialog | Shown the first time; the next starts restored the source without it |
| Recording | 8.7 s, 1024×768 H.264 High at 60 fps + AAC-LC, 0 decode errors, in `~/Vídeos` |
| Hotkeys | `Ctrl+Alt+R` started and stopped a recording with another window focused |
| Webcam | Overlay in the preview (camera access had already been granted to this app id, so no dialog) |
| Tray | Icon grey when idle and red while recording; its menu shows all actions |
| Browse | The folder picker (portal) opened; *Descargas* chosen; the next recording (4.6 s) landed in `~/Descargas`. The document portal maps the granted path to `/home/dark/Descargas` (checked from inside the sandbox) |
| Idle, preview and desktop audio | Native build: 24 % of one core, 38 MB anonymous memory. Flatpak: 33 %, 43 MB anonymous plus 84 MB of runtime libraries (file-backed, shared with other apps on the same runtime). Most of the CPU is Mesa drawing the window in software (no GPU in the VM) |
| Recording 1024×768 at 60 fps | Flatpak: 58 % of one core (x264 in software and the window), 186 MB PSS |
| Bugs found and fixed | The tray icon failed in the sandbox: `tray-icon` 0.26.0 asked for a D-Bus name Flatpak does not allow; 0.26.1 does not in a sandbox. *File › Show Recordings* and clicking the "saved" message did nothing on Linux (they ran Windows' `explorer`); they now go through the desktop's OpenURI portal. A folder chosen with *Browse* showed as `/run/user/1000/doc/…`; the setting and messages now show its real path |

Later, through the interface of the installed Flatpak, with *Descargas* chosen earlier:

| Step | Result |
|---|---|
| "Saved" message | Shows `/home/dark/Descargas/2026-10-23 16-35-32.mp4`, the real path |
| Clicking it | Files opens *Descargas* with the new recording selected |
| *File › Show Recordings* | Files opens *Descargas* |
| Recording Path setting | Shows the real path and cannot be typed into; *Browse* still changes it |
| Bug found and fixed | The setting showed `/home/dark/Descargas/`, with a trailing slash (test added; it fails without the fix) |

Not verified with the Flatpak: the camera permission dialog for a fresh install; a machine with a
GPU.

2026-10-23, idle CPU, with the preview of the screen and desktop audio on and nothing playing,
30 s per run after 12 s of start-up, `main` against the change that draws a silent, idle window
once a second and scales the preview faster:

| Machine | Before | After |
|---|---|---|
| Windows 11 laptop (the one above), 1080p display | 7.4 % of one core (two runs) | 3.9–4.3 % |
| Ubuntu VM without GPU (window drawn in software) | 37 % | 5.6 % |

Private memory did not change in the VM (55 MB) and rose 3–4 MB on Windows (99 to 102 MB). Most of
what is left is the preview: each picture is read back from the GPU (about 2.6 ms at 1080p) and
scaled down (5.4 ms before, 3.0 ms after, measured in a release build). A meter still reacts at
once when sound starts (checked with a tone after 10 s of silence) and falls back to −inf after.

2026-10-23, release preparation for 0.4.0 (`main` plus the version bump), Windows on the same
laptop, Linux in the same VM with the 0.4.0 Flatpak built from the release branch and installed from
its bundle:

| Step | Result |
|---|---|
| Automated tests and clippy | 43 passed on Windows, 49 on Linux (one timing test ignored on both); clippy clean on 1.95 and stable on both |
| Self-test 6 s 1080p60, 440 Hz tone playing (Windows) | Quick Sync; 352 frames, 0 lagged, 5.87 s, audio −14.1 dB, 0 decode errors |
| Self-test with pause, 720p and `replay` (Windows) | 1280×720, 3.88 s, 233 frames, 0 lagged; replay 3.85 s; audio −14.1 dB |
| Interface flow (Windows) | 5.48 s at 1080p60 with the tone at −14.1 dB; clicking the "saved" message opened Explorer with the file selected; *File › Show Recordings* opened *Videos* |
| Hotkeys (Windows) | `Ctrl+Alt+R`, `Ctrl+Alt+P` twice and `Ctrl+Alt+R` with VSCodium focused, 2 s apart: 4.67 s file, pause excluded |
| Replay buffer (Windows) | Started with the button; meter at −11 dB with the tone; saved replay 17.6 s, first frame a keyframe, audio −14.0 dB, 0 decode errors |
| Installer | Not run on the test machine: its installed 0.3.0 makes `installer/test.ps1` stop, and a local 0.4.0 MSI would stand in the way of the released one. The CI `installer` job (install, upgrade, uninstall) passed on `main` |
| Release workflow, run by hand on `main` (`c09b40a`) | `windows`, `flatpak` and `checksums` jobs passed; `sha256sum --check SHA256SUMS` passes for the zip, the MSI and the bundle; the CI-built bundle installs in the VM and has `LICENSE` and the Linux `THIRD-PARTY-LICENSES.html` (GStreamer included) |
| Flatpak version | `flatpak info` shows 0.4.0; `appstreamcli validate` passes |
| Self-test inside the Flatpak, 8 s with `replay`, tone playing | x264; 1280×720 at 60 fps, 479 frames, 0 lagged, audio −13.5 dB; replay 3.90 s; 0 decode errors |
| After `flatpak permission-reset` | The sharing dialog names the app ("Tinycorder quiere compartir su pantalla"). The camera, configured but no longer allowed, asked while that dialog had the focus and got "cancelled"; choosing it again showed *Camera* in the menu and *Allow Tinycorder to Use the Camera?*; *Deny* showed an error, and allowing it afterwards (as the privacy settings do) brought the overlay back |
| Bug found and fixed | That error read "Portal request was cancelled"; it now says to choose the camera again or allow it in the privacy settings (#26, test added) |
| Recording to the folder chosen earlier with *Browse* | 4.67 s, 1280×720, in `~/Descargas`, 0 decode errors |

Not repeated for 0.4.0: the Windows checks whose code did not change since 0.3.0 (the preview
scaling did change, but gives the same pixels and has a test); the mix limit on Windows (it needs
two sound inputs; checked in the VM); the tray menu on Windows (unchanged); the Flatpak on a machine
with a GPU.

2026-10-23, after 0.4.0's checks: dependency updates and no preview pictures while the window is not
shown. Idle CPU with the screen preview and desktop audio on, `main` against the change:

| Check | Result |
|---|---|
| Hotkeys with `global-hotkey` 0.9 (Windows) | `Ctrl+Alt+R`, `Ctrl+Alt+P` twice and `Ctrl+Alt+R` with VSCodium focused: 4.60 s file, pause excluded |
| Windows, minimized | 1.9–2.6 % of one core before, 1.1–1.6 % after (six runs) |
| Windows, shown | The same before and after (the screen was busy, so about 21 % in both) |
| Linux VM (Flatpak), minimized with Super+H | The preview stopped 3.3 s after minimizing and came back 0.4 s after the window was shown again. CPU 4.0 % minimized against 4.1 % before the change: on Linux the preview pictures cost little, and the window stops being drawn either way |
| Linux, frames reaching the capture | About 2 a second while idle, as GNOME sends a new one only when the screen changes; asking PipeWire for at most 5 a second gave 4.7 and more CPU, so it was not done |

2026-10-24, the update dialog for 0.4.1, on the Windows laptop with a build numbered 0.3.9 so that
the real check against GitHub found 0.4.0:

| Check | Result |
|---|---|
| Start-up | The dialog said "Ya está disponible tinycorder 0.4.0. Tienes la 0.3.9." and the status bar showed the link |
| *Descargar* | Opened the v0.4.0 release page in the browser and closed the dialog |
| *Cerrar* | Closed it; it came back at the next start |
| *No recordar esta versión* | Closed it and saved `"skipped_version": "0.4.0"`; at the next start no dialog, the status-bar link still there |
| English and Spanish, after the layout fix | Title, text and buttons line up in both (in English the buttons used to spill past the left edge) |

Not tested: opening Settings before GitHub answers (the dialog then waits for Settings to close).

2026-10-24, release preparation for 0.4.1 (`main` plus the version bump). Since 0.4.0 only the
update dialog and the version changed:

| Step | Result |
|---|---|
| Automated tests and clippy | 46 passed on Windows, 52 on Linux (one timing test ignored on both); clippy clean on 1.95 and stable on both |
| Self-test 6 s 1080p60 (Windows) | Quick Sync; 350 frames, 0 lagged, 5.85 s, first frame a keyframe, audio −35 dB (whatever was playing), 0 decode errors |
| Self-test with pause, 720p and `replay` (Windows) | 1280×720, 3.88 s, 233 frames, 0 lagged; replay 3.87 s; 0 decode errors |
| Self-test 6 s with `replay` (Linux VM, release build outside the Flatpak) | x264; 1280×720, 5.88 s, 353 frames, 0 lagged; replay 3.82 s; 0 decode errors |
| Finding, not new in 0.4.1 | In the VM, with nothing moving on the screen, the self-test failed with "no frames captured": GNOME sent no frame in 6 s. With the pointer moving it passed (the run above). The capture code is the same as in 0.4.0 |

Not repeated for 0.4.1: the interface flow, hotkeys, the replay buffer from the interface, the
installer on the test machine (the CI `installer` job covers it) and the Flatpak bundle itself
(the CI `flatpak` job builds it), as none of that changed.

2026-10-25, application audio and desktop audio together, on the Windows laptop: `ffplay` playing
a 1 kHz tone, captured as application audio, while PowerShell played a 440 Hz tone; 4.9 s
recordings from the interface with desktop audio on its default device, 0.4.1 against this change:

| Application channel | 0.4.1: 1 kHz / 440 Hz | Change: 1 kHz / 440 Hz |
|---|---|---|
| On | −30.8 / −31.2 dBFS (the application twice) | −33.7 / −31.1 dBFS |
| Muted | −33.7 / −31.1 dBFS (still heard, through desktop audio) | −88.3 / −31.1 dBFS (gone) |

The application's two copies in 0.4.1 arrive slightly apart, so a steady tone partly cancels
(+2.9 dB rather than +6 dB). With `ffplay` started after tinycorder, its channel muted, the change
recorded 1 kHz at −97.1 dBFS and 440 Hz at −31.1 dBFS: desktop audio switches when the recording
starts. Not tested: a chosen output device (left as before by design).

2026-10-25, recordings written in fragments, made regular when they stop. Windows on the laptop
(Media Foundation), Linux in the VM (GStreamer), self-tests:

| Check | Windows | Linux |
|---|---|---|
| Normal stop, 8 s with `replay` | 7.88 s, 473 frames; replay 3.87 s; one index at the end, old ones as padding | 7.97 s, 478 frames; replay 3.90 s; the same layout |
| Killed (`taskkill /F`, `kill -9`) partway | Plays: 5.72 s, 342 frames, 0 decode errors | Plays: 12.5 s, 733 frames, 0 decode errors, last fragment cut |
| Packets of a 30 s fragmented file and of its regular copy (`ffmpeg -f framemd5`) | 3194 and 3194, identical (data and times) | 850 and 850 (8 s), identical |
| Conversion time; size | 1.3 ms for 30 s; +7 KB (0.07 %) | — |
| Warnings from `ffprobe -v warning` on the regular files | None | None |

Windows' own media stack (`WMPlayer.OCX`) reads the regular files' durations; for a killed
recording it reports 0 s, as there is no total duration in a fragmented file. With mp4mux's own
`first-moov-then-finalise` mode, a recording killed partway did not open, so it is not used. Not
tested: a recording over 4 GiB end to end (the 64-bit offsets have a unit test), and opening the
files in video editors (none on the test machines).

2026-10-25, repairing a recording cut short, from the interface: a recording started with the
button, tinycorder killed after about 6–8 s, then started again:

| | Windows (`taskkill /F`) | Linux VM (`kill -9`) |
|---|---|---|
| Left by the kill | Fragmented, 19 fragments | Fragmented, 34 fragments, the last box cut |
| After starting again | Regular: 5.72 s, 342 frames, no `ffprobe` warnings | Regular: 8.34 s, 480 frames, 0 decode errors |
| Status bar | "Se recuperó la grabación interrumpida '…'" | The same |

Not tested: a power cut itself (the kill stands in for it; with a power cut the disk may also lose
what was not yet flushed).

2026-10-25, a window resized while recording, on the Windows laptop: an `ffplay` window with a
moving test pattern, recorded at its first size (946×532), then resized every 3 s with
`SetWindowPos`; one frame from each size, this change against 0.4.1:

| Window | Change | 0.4.1 |
|---|---|---|
| 1600×500 | The whole window, scaled down, bands above and below | Only its left part |
| 640×720 | The whole window, scaled down, bands at the sides | Its top part, black on the right |
| 480×270 | Centred at its own size | In the top-left corner |
| Back to 960×540 | As at the start | As at the start |

The recording kept 60 fps throughout (940 frames in 15.67 s), with no decode errors. Not
tested: a GPU whose video processor cannot scale (the code then falls back to cropping), and
dragging a window's edge, which resizes it on every frame.

2026-10-25, memory, Windows laptop, private memory of the process (Rust's own heap measured with
a counting allocator in a build made for it):

| State | Private memory | Rust heap |
|---|---|---|
| Idle, window shown | about 100 MB | 4.4 MB |
| Recording 1080p60 | about 260–275 MB | 4.4 MB |
| Replay buffer of 20 s | about 340 MB | up to 11 MB |

Nearly all of it is the GPU driver, OpenGL, Media Foundation and Windows capture, not tinycorder's
own data. Five 8 s recordings in a row, from the interface:

| | Before | After the fix |
|---|---|---|
| 8 s after each recording | 248, 363, 486, 608, 710 MB | 124, 110, 102, 108, 102 MB |
| Idle after the five, a minute later | 676 MB | 102 MB |

Bug found and fixed: each hardware encoder kept the recording's D3D device, with its textures,
until `ShutdownObject` (never called): about 120 MB per recording. The ignored test above grew
37 MB per round without the fix (147 MB over four) and fails; with `ShutdownObject` it passes.
Releasing the encoder's D3D manager alone did not help, so it is not done.

2026-10-25, release preparation for 0.5.0 (`main` plus the version bump). Since 0.4.1: recordings
written in fragments and repaired after a crash, a resized window scaled on Windows, the encoder
leak fixed and application audio no longer repeated; each was tested from the interface in its
own entry above.

| Step | Result |
|---|---|
| Automated tests and clippy | 54 passed on Windows (two ignored), 59 on Linux (one ignored); clippy clean on 1.95 and stable on both |
| Self-test 6 s 1080p60 (Windows) | Quick Sync; 352 frames, 0 lagged, 5.87 s, regular MP4, 0 decode errors, no `ffprobe` warnings |
| Self-test with pause, 720p and `replay` (Windows) | 1280×720, 3.88 s, 233 frames; replay 3.85 s; both regular MP4, 0 decode errors |
| Self-test killed after 6 s (Windows, `taskkill /F`) | Fragmented MP4 that plays: 5.72 s, 342 frames, 0 decode errors |
| Self-test 8 s with `replay` (Linux VM) | x264; 472 frames, 0 lagged, 7.87 s; replay 3.78 s; both regular MP4, 0 decode errors |
| Self-test killed partway (Linux VM, `kill -9`) | Fragmented MP4, last fragment cut, that plays: 12.5 s, 733 frames, 0 decode errors |

Not repeated for 0.5.0: the checks of 0.4.1 whose code did not change (hotkeys, the tray menu, the
webcam, the installer on the test machine and the Flatpak bundle itself; CI's `installer` and
`flatpak` jobs build and test them).

Not tested at all: NVIDIA (with this engine) and AMD encoders, Windows 10, multiple monitors,
HDR displays.

2026-10-27, Linux on a laptop with Intel UHD (Raptor Lake) and RTX 4060 GPUs: Pop!_OS 24.04 with
COSMIC on Wayland, NVIDIA driver 595.104.02, 1920×1080 at 144 Hz. The 0.5.0 Flatpak could not record:
the VA-API and NVENC encoders take only NV12, and tinycorder gave them I420.

| Step | Result |
|---|---|
| Each encoder in the Flatpak (GStreamer 1.28), 120 frames 1080p60 of a test pattern | `vah264enc`, `vah264lpenc` and `nvh264enc` fail to link with I420 and encode with NV12; `x264enc` encodes with both |
| Automated tests and clippy | 60 passed (one ignored) on 1.95 and stable; clippy clean on both for Linux; the new test fails with I420 (`vah264lpenc does not take I420`) |
| Self-test 10 s 1080p60, Flatpak built from the change | `vah264enc` (Intel); 581 frames, 0 lagged, 9.68 s, H.264 High + AAC-LC, 0 decode errors |

Not verified: recording with NVENC through tinycorder (VA-API comes first when both are present; only
the 120-frame test above used NVENC); AMD. The system's GStreamer 1.24 `nvh264enc` (Ubuntu 24.04)
fails with this driver ("Selected preset not supported") with either format.

2026-10-27, same laptop, an encoder that is installed but fails at its first picture:

| Step | Result |
|---|---|
| The system's GStreamer 1.24 without the VA-API encoders | `nvh264enc` fails ("Selected preset not supported"); `openh264enc` chosen in 0.63 s |
| Trying one 1080p picture with all encoders (system GStreamer) | `vah264lpenc` chosen in 62 ms the first time, 13–14 ms the next two |
| Automated tests and clippy | 61 passed (one ignored) on 1.95 and stable; clippy clean on both for Linux; the new test fails when the encoders are not tried |
| Self-test 10 s 1080p60, Flatpak built from the change | `vah264enc`; 562 frames, 0 lagged, 9.38 s, 0 decode errors |

2026-10-27, same laptop, COSMIC's screen-sharing portal crashing (xdg-desktop-portal-cosmic 1.11.0:
"create_frame sent before the previous frame was destroyed", then the process exits):

| Step | Result |
|---|---|
| What the app sees (`dbus-monitor`) | The stream ends and the portal's backend leaves the bus; no `Closed` signal reaches the session |
| Self-test 60 s 1080p60, Flatpak built from the change, mouse moving | The portal crashed at 46.05 s; capture back at 46.65 s from the remembered choice, without the dialog. 59.45 s file, 3567 frames, 0 lagged, 0 decode errors |
| A shared window closed, from the interface | "The source is no longer available…" and nothing else: capture not started again |
| Automated tests and clippy | 60 passed (one ignored) on 1.95 and stable; clippy clean on both for Linux |

Not verified: stopping sharing from the desktop (COSMIC has no control for it; GNOME has one),
GNOME and other desktops with this change.

2026-10-27, same laptop, a recording that cannot be written:

| Step | Result |
|---|---|
| Automated tests | 66 passed (one ignored) on 1.95 and stable. New: a file that cannot be created is tried once and fails the recording at once; a recording or replay whose writes fail is still finished; an MP4 written to `/dev/full` (every write fails, as on a full disk) reports it on a later write and finishes in under 5 s. Each fails on the old code |
| Self-test 8 s to `/dev/full`, Flatpak built from the change | "No space left on the resource" after 8.2 s; the first build of the change took 68 s, waiting for an end of stream that never came, which is fixed |
| Self-test 8 s 1080p60 to a normal file | `vah264enc`; 436 frames, 0 lagged, 7.27 s, 0 decode errors |

Not verified: the interface stopping the recording at once (no way to check the window from here);
an encoder failing mid-recording on Linux (seen only with the system's GStreamer 1.24
`vah264lpenc` on random noise, outside tinycorder); any of it on Windows.

2026-10-27, fixes from a full-code audit (#53–#60), on the same laptop; Flatpak built from `main`
with all of them:

| Step | Result |
|---|---|
| Automated tests and clippy | 80 passed (one ignored) on 1.95 and stable on Linux; clippy clean on both for Linux and, cross-checked from Linux, for Windows. New tests each fail on the old code where there was one: output names, typed paths, the instance lock, settings written whole, the MP4 sync order and an interrupted conversion, the Linux language, the Flatpak folder check, the Escape and tray rules in Settings, duplicate hotkeys, the camera mode, the self-test length, and a stall in the mixer (50 ms of delay stayed before; within 10 ms after) |
| Instance lock | With tinycorder open, `flock -n` on `instance.lock` from outside fails; after closing it succeeds |
| Mixer, 440 Hz tone on the desktop, self-test 15 s | 14.67 s, no gaps (`silencedetect` −40 dB, 5 ms), energy above 2 kHz at −83 dB against −31.5 dB for the tone |
| Camera overlay | Shows in the preview (with `on-disconnect=error`) |
| A typed folder outside the Flatpak (`~/Documentos/prueba`) | Recording refused with the message to choose the folder with *Browse* |
| Escape while waiting for a hotkey | Ends the wait; Settings stays open |
| A hotkey already set for another action | Taken from it: the other shows "(none)" |

Not verified: anything on Windows (no machine available), notably the audio capture rewrite
(#57), the encoder error handling (#52) and the webcam mode and format changes (#58); unplugging
a camera or an audio device; clearing hotkeys on a desktop; a real power cut during a conversion.

2026-10-28, recording on the GPU with VA-API, same laptop (Intel iHD 26.3.5 in the Flatpak runtime,
GStreamer 1.28; the system has GStreamer 1.24 and iHD 24.1). The build was run inside the Flatpak
runtime (`flatpak run --command=`) and natively:

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, runtime | `vah264enc`, frames on the GPU; 444 frames, 60 fps, BT.709 (limited range) signalled, 0 decode errors; colours right |
| Self-test with `preview shot 720`, runtime | 26 preview pictures of 640×360; a 1280×720 screenshot with the right colours |
| Self-test with `pause replay`, runtime | 5.50 s for 9 s with 3 s paused, 330 frames; replay 3.42 s; 0 decode errors in both |
| Self-test with `preview shot`, natively | `vah264lpenc`, frames on the GPU; 359 frames, 0 decode errors; preview and a 1920×1080 screenshot |
| CPU and memory, self-test 40 s 1080p60 measured for 20 s, 3 runs each, runtime | 11.6 / 11.2 % of a core (third run dropped: the portal crashed during it; the recording went on, 2370 frames, 0 lagged) and 140 MB, against 42.6 / 41.6 / 43.6 % and 165 MB for `main` |
| The preview made from the desktop's frame instead of the recording's | Intel's driver crashed (VEBOX) or the heap was corrupted within seconds, with one VA-API display or two: fixed by scaling the recording's surface |
| Automated tests and clippy | 84 passed (one ignored) on 1.95 and stable natively, and the three new ones also inside the runtime; clippy clean on both for Linux and Windows. The new GPU test fails on the code before the preroll fix (a pipeline whose two sinks waited on each other) |

Not verified: AMD; GNOME, KDE and other desktops (they may send other formats or layouts, which
fall back to frames in memory); a window capture changing size while recording (scaled to fit
with borders on the GPU, where frames in memory are cropped or padded); the interface (only the
self-test was run).

2026-10-29, the region and the webcam on the GPU, same laptop, the build run inside the Flatpak
runtime. COSMIC's portal crashed every 10–20 s that day (also with `main`), and Steam was open, so
CPU was measured in 5 s windows, dropping those with a crash, and compared only within the session:

| Step | Result |
|---|---|
| Self-test 6 s with `preview shot` and `region`, `webcam`, and both at 720p | 960×540, 1920×1080 and 960×540 files, 348–385 frames, 0 lagged, 0 decode errors; the region is the middle of the screen, the magenta stand-in webcam is in the bottom-right corner, with and without the region; the screenshots are the whole 1920×1080 screen, as the app crops and pastes on them |
| Preview pictures | 26 in 6 s (5 a second) once whole frames were kept 10 times a second; 19–21 with 5 |
| CPU, `preview region webcam` | 20.7 / 22.5 / 27.1 % of a core and 185 MB on the GPU, against 40.7 / 44.5 % and 152 MB with the same build taking frames in memory. Recording alone on the GPU 12.4–14.3 %; the same in memory, and `main`, 81–104 % that day |
| Per thread, recording on the GPU | The encoder's thread about 9 % of a core, converting 3 %, PipeWire 1.5 %; the preview adds about 2 % |
| Automated tests and clippy | 87 passed (one ignored) on 1.95 and stable natively, and the GPU ones also inside the runtime; clippy clean on both for Linux and Windows |

Not verified: a real webcam (only the stand-in picture of the self-test; the app gives the encoder
the same scaled pictures as before); the interface; AMD; other desktops. With a region, memory is
higher on the GPU (185 against 152 MB): whole frames are kept there for the preview, where in
memory only the region is.

2026-10-29, fixes from a review of the GPU path by five agents (four reviewers, one trying to refute
each finding; 7 findings, 3 confirmed), same laptop:

| Step | Result |
|---|---|
| Confirmed: an error in the crop, the webcam or the conversion of the first frame went unnoticed | The recording ran without video until stopped, with no fallback. Now the first surface is waited for (at most 3 s) before recording starts, and frames are taken in memory if it does not come |
| Confirmed: a window that shrank past the region recorded the whole window | Now nothing new is recorded while it is past it: the last picture stays (in memory the picture is black) |
| Confirmed: a webcam picture under 16 px a side (a small region) stopped the recording | A larger copy goes to the compositor, at the same place |
| Rejected | A capture that ends cleanly before its first frame (speculative); the capture's frame rate on desktops sending frames only on damage (older than these changes); black frames from linear DMA-BUFs of another GPU (speculative on this path) |
| Automated tests and clippy | 89 passed (one ignored) on 1.95 and stable natively, 3 runs; the GPU tests 5 runs in parallel inside the runtime; clippy clean on both for Linux and Windows. Two tests recording with the webcam at once had written to the same file, which made them fail or hang: each now has its own |
| Self-test 8 s, plain and with `region webcam preview shot pause replay` | 457 and 322 frames, 0 lagged, 0 decode errors |

Not verified: a driver on which the first frame really fails (the waiting was tested with pipelines
that refuse the frame or give nothing back).

2026-10-29, the figures for the README, same laptop, the Flatpak built from `main` (`a5c1179`),
little else running. Each program shown the whole screen (1920×1080) with its audio, then
recording it at 1080p60 with VA-API on the Intel GPU, 12 Mbit/s, a keyframe every 2 s, no
B-frames; CPU and memory of every process in the Flatpak's sandbox (`measure.py`), in 8–10 s
windows, dropping those with a crash of COSMIC's portal:

| | Idle (preview + audio) | Recording |
|---|---|---|
| tinycorder | 3.4–3.6 % of a core (0.21–0.22 % of 16 threads), 115 MB, 4 windows | 11.0–11.2 % (0.69–0.70 %), 214–227 MB, 7 windows (2 dropped) |

The recording tinycorder made from the interface: 2 min 41 s, 1920×1080, 60 fps, 9663 frames, 0
decode errors.

2026-10-29, pausing a recording without pausing the replay buffer (audit finding 12), same laptop,
the build run inside the Flatpak runtime:

| Step | Result |
|---|---|
| Self-test 9 s with `pause` (the middle 3 s), twice | 5.45 / 5.65 s files, 0 decode errors; every video frame 1/60 s after the one before, no gap at the pause; audio: one step of 384 or 1408 samples instead of 1024 where the file goes on (the audio and video cut points fall up to one audio packet apart). The first build left 50 ms of audio out before the pause (made before it but coming after it), now kept |
| Self-test 9 s with `pause replay` | File 5.45 s; replay 4.35 s; 0 decode errors |
| Automated tests and clippy | 90 passed (one ignored) on 1.95 and stable; clippy clean on both for Linux and Windows |

Not verified: Windows (the change is in the shared outputs, and the Windows encoder now keeps
encoding while paused, as on Linux); pausing from the interface (the self-test pauses the same way).

2026-10-29, release preparation for 0.6.0 (`main` plus the version bump), same laptop, the
Flatpak built from it (metainfo release 0.6.0):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | `vah264enc`, frames on the GPU; 448 frames, 0 lagged, 7.47 s, 0 decode errors |
| Self-test 8 s with `pause replay` | 5.00 s file, 3.60 s replay, 0 lagged, 0 decode errors |
| Self-test 8 s with `region webcam preview shot` | 960×540, 489 frames, 0 lagged, 0 decode errors; 38 preview pictures; a 1920×1080 screenshot |
| Automated tests and clippy | 90 passed (one ignored) on 1.95 and stable; clippy clean on both for Linux and Windows |
| Flathub's linter | The metainfo passes `flatpak-builder-lint appstream`; the Flathub manifest passes `manifest` and builds offline with `org.flatpak.Builder` |

Not verified for this release: any of the Windows changes since 0.5.0 on Windows (no machine
available; only CI and cross-compiled clippy), notably the audio capture rewrite, the encoder
error handling, the webcam mode changes and pausing without pausing the replay buffer.

2026-10-29, the 0.6.0 release build on a fresh Windows 11 (a VirtualBox virtual machine): it did
not start, "VCRUNTIME140.dll was not found". The build linked the Visual C++ runtime as a DLL,
which only other programs install. Now the runtime is linked into the exe (`crt-static`), and the
CI installer job and the release build check with `dumpbin /dependents` that the exe imports no
`vcruntime*`, `msvcp*` or `api-ms-win-crt-*` DLL; the check failed on the build before the fix,
listing VCRUNTIME140.dll and six `api-ms-win-crt-*` DLLs.

Same virtual machine (VirtualBox, VBoxSVGA with 3D acceleration, no hardware encoder), the build
with the runtime inside: it starts and captures. The self-test used the Windows software encoder
("H264 Encoder MFT") and encoded 2 frames in 6 s at 1920×968, 335 slots lagged; a recording from
the interface lost about 70 % of its frames and was green, with nothing in it. The conversion to
NV12 on the GPU (`VideoProcessorBlt`) had its error ignored, so frames it did not write went to
the encoder empty; now that error stops the recording and says so. Not yet known: whether
VirtualBox's driver reports the error or writes nothing without one.

2026-11-08, the new languages (#87), Windows 11 (the release build of that branch):

| Step | Result |
|---|---|
| Every language in Settings › General | The interface switches at once and looked right in each, Japanese and Chinese included (drawn with the Windows fonts) |
| Automated tests and clippy | 101 passed (two ignored) on Windows; clippy clean on 1.95 and stable; CI green on Windows and Linux |

Not verified for this release: the Japanese and Chinese font lookup on Linux (fontconfig inside
the Flatpak), and whether the translations read naturally (they are machine translations).

2026-11-22, release 0.8.0, Windows 11 (the release build of that branch), on a PC other than the
laptop above, encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080 at 60 fps, 369 frames, 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview` and `shot` | 1280×720 at 60 fps, 0 lagged; replay saved; 27 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Start of a recording | The hardware encoder takes 0.5–1.5 s to start on this PC: three 6 s self-tests gave 257, 323 and 325 frames, and 0.7.0 built and run the same way gave 258, 324 and 326 |
| Automated tests and clippy | 106 passed (two ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Not verified for this release: the interface by hand, and Linux outside CI (the Flatpak is built
and validated there).

2026-11-22, repairing damaged recordings more safely, Windows 11 (same PC as release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 115 passed (two ignored) on Windows; clippy clean on stable. Each new MP4 test fails on the code before the change, except the cut inside the last fragment's index, which it already handled and which checks that the new check for damage before the end does not refuse it |
| Self-test 6 s 1080p60, release build | 353 frames, 0 lagged; converted to a regular MP4 (index last, no fragment boxes left), 5 s in Explorer |

Not verified: a real power cut, or a recording damaged on disk; these were built in the tests.

2026-11-22, the encoder turning on the device lock itself, Windows 11 (same PC as release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 116 passed (two ignored) on Windows; clippy clean on stable. The new test fails without the change |
| Self-test 6 s 1080p60 with `replay preview shot`, release build | Quick Sync; 355 frames, 0 lagged; 18 preview pictures |

Not verified: the case the change is for, a screenshot copy that fails (it needs the GPU to run
out of memory).

2026-11-22, stopping a camera or a capture that does not answer, Windows 11 (same PC as release

2026-11-22, settings that survive hand edits and unplugged devices, Windows 11 (same PC as release

2026-11-22, guards against reading or writing outside a buffer, Windows 11 (same PC as release
0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 117 passed (two ignored) on Windows; clippy clean on stable. The new camera test fails without the change (removing the camera waited the full 10 s the test's camera was stuck) |

Not verified: a real camera driver that stops sending pictures; on Linux, stopping or recording
while the screen-sharing dialog is open (only built and tested in CI).

| Automated tests and clippy | 120 passed (two ignored) on Windows; clippy clean on stable. Each new test fails with its fix turned off |

Not verified: two Tinycorder windows saving at the same moment (each now writes its own temporary
file); plugging a device in while Tinycorder runs and pressing OK in Settings.

2026-11-22, opening links and folders, Windows 11 (same PC as release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 122 passed (two ignored) on Windows; clippy clean on stable |

Not verified: opening by hand a folder whose name has a comma, and the update link (no newer
release exists to offer).

| Automated tests and clippy | 124 passed (two ignored) on Windows; clippy clean on stable. The screenshot test fails on the old code (index out of range) |

Not verified: a real webcam with the new buffer check (the self-test's webcam is a made-up
picture); a packet of 4 GiB, which nothing produces.

2026-11-22, stopping the Windows encoder cleanly, Windows 11 (same PC as release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 124 passed (two ignored) on Windows; clippy clean on stable |
| Self-test 6 s 1080p60 with `webcam`, release build | 287 frames, 0 lagged; a regular MP4 (index last, no fragment boxes left) |
| Self-test 6 s 1080p60 with `pause replay`, release build | 351 frames, 0 lagged; replay saved; a regular MP4 |

Not verified: a hardware encoder that stops answering, and a thread that cannot be started;
neither can be caused on purpose here.

2026-11-23, a replay buffer that cannot grow without end, Windows 11 (same PC as release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 125 passed (two ignored) on Windows; clippy clean on stable. The new test fails when no keyframe is asked for |
| Self-test 8 s 1080p60 with `replay`, release build | 379 frames, 0 lagged; replay saved (4 s in Explorer) |

Not verified: an encoder that ignores the keyframe interval it is given (Quick Sync here keeps it).

2026-11-23, hotkeys with Settings open and a region that no longer fits, Windows 11 (same PC as
release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 127 passed (two ignored) on Windows; clippy clean on stable |
| Self-test 6 s 1080p60 with `region shot`, release build | 960×540 recorded, 366 frames, 0 lagged |

Not verified: by hand, the hotkeys while Settings is open during a recording, and a window made
smaller than its region.

2026-11-23, Linux: portals, frames in memory, the encoder's end and shortcuts; built and tested
in CI only (no Linux machine here):

| Step | Result |
|---|---|
| Automated tests and clippy | 127 passed (two ignored) on Windows, clippy clean on stable; Linux in CI |

Not verified: any of it by hand on a Linux desktop (a portal that does not answer, a desktop
sending padded or offset frames, an encoder that does not drain, two quick hotkey changes).

2026-11-23, the webcam anywhere and at any size, Windows 11 (same PC as release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 130 passed (two ignored) on Windows; clippy clean on stable |
| CPU and memory, self-test 20 s 1080p60 with `webcam`, 3 runs each, release builds | 3.51 s of CPU and 230 MB at the peak, against 3.71 s and 227 MB for `main`: no difference beyond run-to-run noise. The executable is 3 KB smaller |

Checked by hand afterwards with the release build and the built-in camera: the webcam dragged and
resized on the preview, the same place and size in a recording and a screenshot, and kept after
closing and opening Tinycorder.

2026-11-23, each source's options on a right click, Windows 11 (same PC as release 0.8.0):

| Step | Result |
|---|---|
| Automated tests and clippy | 131 passed (two ignored) on Windows; clippy clean on stable. The new test fails when the rows do not take clicks |

Checked by hand with the release build: each row's right-click options, *Remove Camera*, and no
menu while recording.

2026-11-23, release 0.9.0, Windows 11 (the release build of that branch), same PC as release 0.8.0,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080, 462 frames, 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 439 frames, 0 lagged; replay saved; 36 preview pictures, the last 640×360; a 1920×1080 screenshot |
| CPU and memory, self-test 20 s 1080p60, 3 runs each against 0.8.0 (measured on `main` before the webcam changes, then with `webcam`) | 4.33 s of CPU and 230 MB at the peak against 4.58 s and 228 MB for 0.8.0; with the webcam, no difference from before the webcam changes. The executable is 7,678,976 bytes (0.8.0: 7,674,880) |
| Automated tests and clippy | 131 passed (two ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Checked by hand with this release's changes: the webcam placed by dragging and kept after a
restart, and each source's right-click options. Not verified for this release: Linux outside CI
(the Flatpak is built and validated there).

2026-11-23, release 0.9.1, Windows 11 (the release build of that branch), same PC as release 0.9.0,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080, 6.3 s written (the encoder starts late on this PC, as with 0.9.0), 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 3.9 s (the paused third left out), 0 lagged; replay saved (1280×720); 29 preview pictures, the last 640×360; a 1920×1080 screenshot |
| CPU and memory, self-test 20 s 1080p60, 3 runs each alternating with the 0.9.0 release | 2.67–3.42 s of CPU and 221–222 MB at the peak, against 2.58–3.00 s and 222–223 MB for 0.9.0: the same within run-to-run noise (nothing new runs while recording). The executable is 7,706,624 bytes (0.9.0: 7,681,536) |
| Automated tests and clippy | 136 passed (three ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Checked by hand with this release's changes: *Update now* from a build labelled 0.8.99 installed
with its own MSI, which installed the 0.9.0 release's package and opened Tinycorder again with no
notice; the website opened with `?file=zip` and `?file=msi`. Not verified for this release: Linux
outside CI (nothing changes there; the Flatpak is built and validated in CI).

2026-11-28, release 0.9.2, Windows 11 (the release build of that branch), same PC as release 0.9.1,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080, 7 s written (the encoder starts late on this PC, as with 0.9.1), 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 4 s (the paused third left out), 0 lagged; replay saved; 19 preview pictures, the last 640×360; a 1920×1080 screenshot |
| CPU and memory, self-test 20 s 1080p60, 3 runs each alternating with the 0.9.1 release | 2.16–3.52 s of CPU and 223–224 MB at the peak, against 2.78–3.30 s and 223–224 MB for 0.9.1: the same within run-to-run noise (nothing new runs while recording). The executable is 7,731,200 bytes (0.9.1: 7,709,184), the Portuguese texts and the save window |
| Automated tests and clippy | 138 passed (three ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Checked by hand with this release's changes: *File › Export Settings* in a portable copy, saved as
`settings.json` next to `tinycorder.exe`; that copy then kept a changed setting after a restart, and
the settings in `%APPDATA%` were left as they were. Not verified for this release: the Portuguese
interface on screen, and Linux outside CI (the Flatpak is built and validated there).

2026-11-28, release 0.9.3, Windows 11 (the release build of that branch), same PC as release 0.9.2,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080, 7 s written (the encoder starts late on this PC, as with 0.9.2), 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 4 s (the paused third left out), 0 lagged; replay saved; 32 preview pictures, the last 640×360; a 1920×1080 screenshot |
| CPU and memory, self-test 20 s 1080p60, 3 runs each alternating with the 0.9.2 release | 3.00–4.23 s of CPU and 227–233 MB at the peak, against 4.23–4.91 s and 225–230 MB for 0.9.2: the same within run-to-run noise (nothing changes while recording). The executable is 7,731,712 bytes (0.9.2: 7,733,760) |
| Automated tests and clippy | 138 passed (three ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Checked by hand with this release's changes: *Download* in the new-version notice of a build
labelled 0.9.1 opened the website in the default browser (Firefox) instead of the Documents folder.
Not verified for this release: Linux outside CI (ashpd 0.14.3 changes nothing Tinycorder uses; the
Flatpak is built and validated in CI).

2026-12-04, release 0.9.4, Windows 11 (the release build of that branch), same PC as release 0.9.3,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080, 472 frames encoded, 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 0 lagged; replay saved; 31 preview pictures, the last 640×360; a 1920×1080 screenshot |
| CPU and memory, self-test 20 s 1080p60, 3 runs each alternating with the 0.9.3 release | 3.25–4.67 s of CPU and 221–225 MB at the peak, against 2.61–4.59 s and 221–223 MB for 0.9.3: the same within run-to-run noise (nothing changes while recording). The executable is 7,743,488 bytes (built from `main` before this release's changes: 7,731,712) |
| Automated tests and clippy | 139 passed (three ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Checked by hand with this release's changes: with *Show notifications* on, saved files showed a
Windows notification headed *Tinycorder* (on the build of #137). The tray icon was grey when idle, half transparent with only the replay buffer running, in
full colour while recording, and half transparent again once that recording stopped while the
replay buffer went on. Not verified for this release: notifications and the tray icon on Linux
outside CI (the Flatpak is built and validated there), and Windows 10.

2026-12-04, display capture through DXGI Desktop Duplication (#146: Minecraft Java in full screen
recorded as one frozen picture on Windows 10), on the Windows 11 laptop of the releases above. The
full-screen game was a small OpenGL program that goes full screen the way Minecraft 1.8.9 does
(`ChangeDisplaySettings` and a window covering the screen) and changes colour every frame:

| Check | Result |
|---|---|
| Self-test 5 s with that program in full screen | `main` (Windows Graphics Capture): 44 frames captured in 5 s, the picture frozen. This change: 294 frames (59 a second), 0 lagged |
| Self-test 6 s, desktop, `preview` and `shot` | 356 frames, 0 lagged; 29 preview pictures; the screenshot has the mouse pointer, drawn by Tinycorder as duplication leaves it out |
| *Hide from capture* | On: the Tinycorder window is not in a recording of the screen. Off: it is, with its own preview in it |
| CPU, self-test 8 s 1080p60 with `preview`, 3 runs each alternating with `main` | 1.56–1.72 s of CPU against 1.27–1.95 s: the same within run-to-run noise |
| CPU with the window open on the screen preview, 30 s, 3 runs each alternating with `main` | 0.20–0.23 % against 0.24–0.28 % of 16 threads (duplication is asked for at most 5 pictures a second for the preview); working set 151–158 MB against 153–159 MB |
| Window Capture following a new window | A window "FollowTest" closed and another with the same title opened half a second later (as a game switching to full screen does): the preview went on with the new window. Not by hand: the same search after a recording of such a window stops (`app::saved_message_survives_a_source_that_is_gone` covers the waiting and the message) |
| Executable | 7,777,280 bytes against 7,753,216 for `main` (+24 KB) |

Not verified: Windows 10 itself (the reporter's system), the real Minecraft, a rotated screen and a laptop running Tinycorder on
its second GPU (both fall back to Windows Graphics Capture, as before), and a window closed and
reopened by a real game.

2026-12-04, release 0.9.5, Windows 11 (the release build of that branch), same PC as release 0.9.4,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080 through Desktop Duplication, 472 frames encoded, 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 0 lagged; replay saved; 31 preview pictures, the last 640×360; a 1920×1080 screenshot |
| CPU and memory, self-test 20 s 1080p60 with a window changing colour every frame on screen, 4 runs each alternating with the 0.9.4 release | 1.92–2.47 s of CPU and 215–216 MB at the peak, against 2.00–2.48 s and 220–221 MB for 0.9.4: the same CPU and 5 MB less memory. In 5 s of that window, Desktop Duplication captured 292 frames and 0.9.4 (Windows Graphics Capture) 235. Runs with whatever else was on screen varied from 1.3 to 4.4 s for both builds, too much to compare. The executable is 7,768,064 bytes (0.9.4: 7,745,536) |
| Webcam moved while recording, self-test 20 s with `webcam`, 3 runs each alternating with `main` before that change (#142) | 3.83–5.12 s of CPU and 225–226 MB at the peak, against 2.72–4.94 s and 224 MB: the same within run-to-run noise |
| Automated tests and clippy | 142 passed (three ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Checked by hand with this release's changes: with the preview turned off (the build of #141), Tinycorder
used about half the CPU with its window open (0.2–0.3 % instead of 0.5 %, a video playing on
screen). A real webcam moved and resized on the preview while recording, and the recording
followed. The volume sliders showed 100 % in the middle, with a mark there; a click beside the
handle did not move it, not even for a moment, a drag from the handle did, and a double click
went back to 100 %. After turning the preview off and on with a new source, the new source was
shown (#153). Long window titles fit on one line in the *+* menu, and a muted meter is visible.
Display capture of a game in full screen: see the section above. Not verified for this release:
Linux outside CI (the Flatpak is built and validated there), and Windows 10.

2026-12-05, Window Capture of a game in full screen (#146: the reporter's Minecraft Java, still
recorded as one frozen picture with Window Capture on 0.9.5), on the Windows 11 laptop of the
releases above, with the OpenGL program of the 0.9.5 section (`ChangeDisplaySettings` and a window
covering the screen, a new colour every frame). Whether a picture moves was read back from the
recorded files (the colour in the middle of each frame, per second):

| Check | Result |
|---|---|
| Windows Graphics Capture of that window in full screen, on its own | 1 picture in 3 s in some runs (the picture frozen); in others, depending on which window had the focus, it moved |
| Self-test 8 s of that window in full screen (`window=fstest`), several runs | 463–473 frames, moving every second of the file: the screen is duplicated while the window fills it |
| The same with the window minimized for 3 s and restored | Moving, then the last picture of the window held while minimized (no frame of the desktop; a screenshot then showed the window's last picture), then moving again after the restore, in the same file |
| A window of Windows (`XamlExplorerHostIslandWindow`) shown over the full-screen window during a run | Back to the window's own capture at once, then to the duplicated screen once it was gone |
| A duplication of the screen while Windows Graphics Capture of that window runs | Taken away 132 times in 3 s and refused 78 times, against never without it: so the window's capture is stopped while the screen is duplicated, and started again on the same device |
| CPU and memory, self-test 8 s of a 640×480 window (not full screen), 3 runs each alternating with `main` | 0.86–1.13 s of CPU and 134–135 MB at the peak, against 1.22–1.30 s and 134–135 MB: the same or less; 377 frames each, moving. One more run of `main` captured 2 frames, frozen |
| CPU and memory, self-test 8 s of the window in full screen, 3 runs each alternating with `main`'s Display Capture of that screen | 1.34–1.45 s of CPU and 215–216 MB at the peak, against 1.34–1.64 s and 214 MB: the same; 472 frames each, moving |
| Executable | 7,791,616 bytes against 7,771,648 for `main` (+20 KB) |

Not verified: Windows 10 and the real Minecraft (the reporter's), and a laptop with two graphics
cards (the window is captured on the card of its screen, as Display Capture does, so that screen
can be duplicated).

2026-12-05, release 0.9.6, Windows 11 (the release build of that branch), same PC as release 0.9.5,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60 | Quick Sync; 1920×1080 through Desktop Duplication, 446 frames encoded, 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 0 lagged; replay saved; 29 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Window Capture of a window in full screen, self-test 8 s (`window=fstest`, the OpenGL program of the section above) | 444 frames encoded, 0 lagged, the picture moving every second of the file |
| CPU and memory, self-test 20 s 1080p60 with a window changing colour every frame on screen, 3 runs each alternating with 0.9.5 (built from its commit) | 2.59–2.84 s of CPU and 207–215 MB at the peak, against 2.42–3.06 s and 207–215 MB for 0.9.5: the same (Display Capture is unchanged). The executable is 7,791,616 bytes (0.9.5: 7,768,064) |
| Automated tests and clippy | 144 passed (three ignored) on Windows; clippy clean on stable; CI green on Windows and Linux |

Not verified for this release: Windows 10 and the real Minecraft (see the section above), and
Linux outside CI (unchanged in this release; the Flatpak is built and validated there).

2026-12-05, fewer wake-ups (desktop sound checked every 20 ms after 50 ms without a packet, the
window drawn 4 times a second while recording with silent meters), Windows 11 on the same PC as
release 0.9.6 (its screen on the Intel GPU, Quick Sync). Release builds of `main` and the change,
CPU of the tinycorder process only, from 8 s after start for 17 s, 3 runs each alternating, desktop
sound on and nothing playing:

| Scenario | `main`, % of one core | The change | Where |
|---|---|---|---|
| Window open, preview on, still screen | 4.50 / 4.69 / 3.87 (4.35) | 3.88 / 2.35 / 3.97 (3.40) | The desktop sound's thread: 1.11 → 0.12 |
| Window open, preview on, a square changing colour every frame on screen | 4.95 / 4.61 / 3.61 (4.39) | 4.61 / 3.25 / 2.53 (3.46) | The desktop sound's thread: 0.75 → 0.18 |
| Recording 1080p60 from the window (*Ctrl+Alt+R*), the same square on screen | 15.88 / 23.13 / 21.20 (20.07) | 18.59 / 16.87 / 17.04 (17.50) | The window's thread: 2.67 → 0.99 |

Private memory the same (98–100 MB with the window open, 276 MB recording). The executable is
7,792,128 bytes against 7,791,616 (+512 bytes). A tone started after 10 s of silence showed on the
meter in a screenshot taken 0.3 s later, and the recording timer kept counting. Three recordings of
about 13.5 s from the window with each build, the square on screen: 807–819 frames, 60.0 fps in
every file.

2026-12-05, the system clipboard in text fields (eframe's `clipboard` feature), Windows 11 on the
same PC, release builds:

| Check | Result |
|---|---|
| A path put on the clipboard by another program, then *Ctrl+A* and *Ctrl+V* in *Settings › Output › Recording Path* | Pasted with the change; with `main` nothing happened (the old path stayed selected) |
| *Ctrl+A* and *Ctrl+C* in that field, then the clipboard read by another program | The field's path |
| Executable | 7,857,152 bytes against 7,791,616 for `main` (+64 KB) |

Not verified: Linux outside CI (X11 and Wayland get their own clipboard crates, built in CI).

2026-12-05, the desktop sound checked every 10 ms instead of every 20 ms once nothing has played
for 50 ms, Windows 11 on the same PC, release builds. With 20 ms, the first packets of a sound that
starts after real silence (no program holding an audio stream open) could wait up to about 30 ms.
The mixer, which keeps only 10 ms beyond the least an input needed in the last second, then cut up
to 5 ms out of that sound about a second later: a click in the file. A simulation of the capture
loop (10 ms packets, the poll loop) and of the mixer (`mix_block`, a tick every 10 or 15.6 ms), over
400 sound onsets at random moments each:

| Poll in silence | Onsets with audio cut | Most cut |
|---|---|---|
| 5 ms (0.9.6) | 0 % | 0 ms |
| 20 ms | 9–14 % | 5.4 ms |
| 10 ms | 0 %, also with up to 3 ms of scheduling delay | 0 ms |

CPU cycles of each thread (`QueryThreadCycleTime`, exact, unlike the sampled thread times above)
with the window open, the preview on and nothing playing, from 8 s after start for 30 s, 3 runs each
alternating:

| Build | The desktop sound's thread, millions of cycles a second | About, % of one core at 2.4 GHz |
|---|---|---|
| 0.9.6, every 5 ms | 22.9 / 27.4 / 27.9 (26.1) | 1.1 % |
| `main`, every 20 ms | 5.6 / 6.2 / 5.8 (5.9) | 0.25 % |
| The change, every 10 ms | 13.8 / 13.5 / 14.4 (13.9) | 0.6 % |

Recording 1080p60 from the window (*Ctrl+Alt+R*) with a square changing colour every frame on
screen, 3 runs each alternating, CPU of the tinycorder process: 0.9.6 21.69 / 24.78 / 24.06 (23.51) %
of one core, the change 22.69 / 22.21 / 21.36 (22.09) %; the window's thread 2.35 / 2.52 / 2.61
against 0.99 / 0.72 / 0.45. Private memory the same (275–276 MB). The executable is the same size
as `main`'s. `cargo test` (145 passed) and clippy clean.

The same with real sound: a temporary build that logged each first packet after silence and each
cut, a self-test of 80 s while a 440 Hz tone of 4 s played 14 times with 1.2 s of silence between:

| Poll in silence | First packet after silence | Cuts |
|---|---|---|
| 20 ms | 10 ms of sound 6 times, 20 ms 7 times, 30 ms once | One of 4.7 ms, in the middle of a tone |
| 10 ms | 10 ms of sound all 14 times | None |

2026-12-05, tray-icon 0.28.0 (menu crate muda 0.22.2), Windows 11 on the same PC, a release build,
through the real tray icon (in the hidden icons):

| Check | Result |
|---|---|
| Right-click menu | 7 items in Spanish; *Pause* and *Save replay* greyed out while idle |
| *Start recording* from the menu | Recording starts; the icon's tooltip says it is recording; the menu offers *Stop recording* and *Pause* |
| *Stop recording* from the menu | The file is finished; a recording started and stopped from the menu had every frame (6 s at 60 fps) |
| *Take screenshot* from the menu | PNG saved in the output folder |
| Left click on the icon with the window minimized | The window comes back |
| *Exit* from the menu | Tinycorder exits |
| CPU cycles with the window open and the preview on, 20 s, 3 runs each against `main` | The same within run-to-run noise (the window's thread 13.5 million cycles a second in both) |
| Executable | 7,853,568 bytes against 7,855,616 (2 KB smaller) |

2026-12-05, eframe and egui 0.38.0, Windows 11 on the same PC, release builds of `main` and the
change:

| Check | Result |
|---|---|
| Main window and *Settings* (General, Output) in German, screenshots side by side | The same to the eye |
| The same in Japanese | The same layout; Japanese text now sits on the same line as Latin text next to it (with `main` it sat a few pixels higher, e.g. "画面キャプチャに Tinycorder を映さない") |
| A path put on the clipboard by another program, then *Ctrl+A* and *Ctrl+V* in *Settings › Output › Recording Path*; then *Ctrl+A* and *Ctrl+C* | Pasted; the clipboard then held the field's path |
| CPU of the tinycorder process, 3 runs each alternating, % of one core: window open, preview on, still screen | `main` 3.16 / 3.80 / 3.43 (3.46), the change 4.52 / 3.35 / 3.61 (3.83) |
| The same with a square changing colour every frame on screen | `main` 4.16 / 3.81 / 4.16 (4.04), the change 3.62 / 3.07 / 3.07 (3.25) |
| Recording 1080p60 from the window (*Ctrl+Alt+R*), the same square | `main` 21.58 / 15.15 / 20.88 (19.20), the change 14.83 / 19.19 / 20.27 (18.10) |
| CPU cycles, window open, preview on, 20 s, 3 runs each | `main` 94.7 million a second, the change 91.2: the same within run-to-run noise |
| Private memory | The same (98–100 MB with the window open, 275–276 MB recording) |
| Executable | 8,231,424 bytes against 7,855,616 (+367 KB, from egui's new text and font crates) |
| Automated tests and clippy | 145 passed; clippy clean |

Not verified: Linux outside CI.

2026-12-05, a recording starting late, Windows 11 on the same PC (Intel UHD, Quick Sync), release
builds of `main` and the change. Timing each step of starting the encoder showed that listing the
graphics card's hardware encoders (`MFTEnum2`) took 1.57 s for the first recording since the app
opened and 0.5 s for later ones; everything else took about 0.15 s. The recording's clock starts
once the encoder runs, so that time was missing from the start of the file.

| Check | Result |
|---|---|
| 3 recordings in one app run, each with *Ctrl+Alt+R* pressed 4 s apart, a still screen, file length | `main` 2.50 / 3.58 / 3.62 s; the change 4.05 / 4.08 / 4.05 s and 4.10 / 4.05 / 4.08 s |
| Frames in those files | Every frame, in both |
| Hardware encoder opened 5 times from the kept list (`hardware_encoders_give_their_memory_back`, `--ignored`) | Encodes each time; GPU memory goes back |
| `--selftest 3` | Quick Sync, no frame lost |
| Encoder libraries loaded at idle (after the early listing) | Not loaded: only `mfplat.dll` and `MFCORE.DLL`, as with `main`; Intel's load when a recording starts, as before |
| Private memory, working set, threads and CPU time 10 s after opening, 3 runs each | `main` 101.0–106.5 MB, 146–155 MB, 19–21, 0.44–0.55 s; the change 101.5–102.2 MB, 149–150 MB, 19, 0.47–0.61 s: the same |
| CPU cycles, window open, preview on, 20 s, 3 runs each | `main` 102.8 / 95.8 / 101.9 million a second, the change 105.0 / 90.1 / 102.0: the same |
| Executable | 8,231,424 bytes against 8,228,352 (+3 KB) |
| Automated tests and clippy | 145 passed; clippy clean |

Not verified: a laptop whose screen is on its second graphics card (the list is then made again
for that card at the first recording, as before).

2026-12-05, frames lost while the screen keeps changing, Windows 11 on the same laptop (Intel UHD
drives a 1920x1080 144 Hz screen, Quick Sync), recording 1080p60 from the window while typing and
scrolling in VSCodium for 30 s. Diagnostic builds (not committed) logged each wait of more than a
few milliseconds.

| Build | Frames encoded / lost | What the log showed |
|---|---|---|
| `main` | 1364 / 457 | Converting a frame waited 20-360 ms for the device's lock (`ID3D11Multithread`); the conversion itself took under 1 ms; pointer drawing, screen copy, preview and screenshot copy held it under 12 ms |
| `main`, encoder timed | 1372 / 464 | The hardware encoder's `ProcessInput` took as long as those waits, at the same moments |
| The encoder on a device of its own (frames shared, no copies) | 1355 / 479 | The encoder no longer waited, but the frame producer still did: the encoder had been waiting for the same lock |
| `AcquireNextFrame` without waiting, with the encoder on its own device | 1904 / 0 | No waits |
| `AcquireNextFrame` without waiting only | 1854 / 0 | No waits; the file has no gaps (30.90 s) |

The encoder's own device was left out: it is not needed, and it cost as much CPU. After a review,
the change also keeps looking for the picture on steady steps (a step from the last look drifted
a little each time), and sleeps at most 100 ms at a time, so stopping the 5 fps preview to start a
recording takes no longer than before.

| Check | Result |
|---|---|
| Recording 1080p60 from the window, a square changing colour every 16 ms, 20 s, 3 runs each alternating: frames lost | `main` 6.18 / 6.17 / 7.00 s of 23.1 s (28 %), without waiting 0 / 0 / 0, this change 0 / 0 / 0 |
| The same: CPU cycles | `main` 527.9 / 566.5 / 597.4 million a second (563.9), without waiting 624.7 / 614.2 / 688.8 (642.6), this change 617.2 / 591.5 / 559.0 (589.2): 4.5 % more, mostly in the encoder's threads, now encoding every frame. Per frame encoded, 9.8 million against 13.0 for `main` (a quarter less). In the three batches the build without waiting was 11-20 % above `main` (the tweaks should not lower it), so the rise is about 5-15 %, and per frame a fifth to a quarter less |
| CPU cycles, window open, preview on, 20 s | Earlier runs: `main` 102.2 / 92.8 / 86.4 (93.8), without waiting 72.9 / 70.0 / 82.6 (75.2); this batch: without waiting 69.6 / 70.4 / 74.6 (71.5), this change 71.9 / 70.6 / 70.6 (71.0). The screen capture thread 28-50 against 20-27 |
| Executable | The same size (8,231,424 bytes) |
| Automated tests and clippy | 145 passed (including the screen duplication test); clippy clean |

Not verified: other graphics cards (the wait depends on the driver); a screen at 60 Hz.

2026-12-05, release 0.9.7, Windows 11 (the release build of that branch), same PC as release 0.9.6,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 3 runs | Quick Sync; 378, 443 and 444 frames encoded, 0 lagged (0.9.6 in the same batch: 378 and 444; the first run of a batch starts later) |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 360 frames, 0 lagged; replay saved; 26 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Recording 1080p60 from the window, a square changing colour every 16 ms, 20 s, 3 runs each alternating with 0.9.6 (built from its commit) | Frames lost: 0.9.6 3.02 / 0.33 / 2.67 s of 21.5 s, 0.9.7 none in 23.05 s (the file also starts 1.5 s earlier). CPU 628.6 million cycles a second on average for 0.9.6, 588.8 for 0.9.7. Private memory 275–277 MB for both |
| CPU cycles, window open, preview on, 20 s, 3 runs each | 0.9.6 131.0 / 135.9 / 119.6 million a second (128.8), 0.9.7 105.7 / 92.9 / 96.6 (98.4) |
| Memory with the window open, before and after one recording | 0.9.6 102.3 and 97.5 MB private, 0.9.7 101.1 and 97.4 MB |
| Executable | 8,231,424 bytes (0.9.6: 7,791,616) |
| Automated tests and clippy | 145 passed (three ignored) on Windows; clippy clean; CI green on Windows and Linux |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, and Linux
outside CI (the clipboard and the egui update; the Flatpak is built and validated there).

2026-12-06, Preview FPS setting (Settings › Video), Windows 11, the same PC (Intel UHD drives the
screen, RTX 4060), release builds, a window moving a square every 16 ms on screen:

| Check | Result |
|---|---|
| Self-test 10 s 1080p60 with `preview=5`, `10`, `15` and `30`, 3 runs each | Quick Sync; 0 lagged in all 12; preview pictures 49, 95–97, 141–143 and 262–269 (before a frame half a capture frame early counted: 39–40, 74–84, 100–105 and 178–181) |
| Window open, preview on, not recording, 15 s, at 5 fps, 4 runs each alternating with `main` | CPU in % of one core: `main` 7.2 / 5.8 / 7.1 / 7.8 (7.0), this change 9.2 / 8.2 / 7.1 / 10.6 (8.8): it makes 5 pictures a second where `main` skipped some |
| The same at 10, 15 and 30 fps, 3 runs each | 10 fps 15.2 / 10.1 / 13.7 (13.0), 15 fps 16.5 / 16.2 / 15.5 (16.0), 30 fps 24.7 / 20.9 / 22.3 (22.6). Private memory 99.9–102.6 MB at every rate, as `main` |
| Executable | 8,262,656 bytes (`main`: 8,260,096) |
| Automated tests and clippy | 170 passed (three ignored) on Windows, with `main` merged in; clippy clean |

Not verified: Linux outside CI; a recording from the window at 30 preview fps (the self-test
records with the same capture thread making the preview pictures).

2026-12-06, release 0.9.8, Windows 11 (the release build of that branch), same PC as release 0.9.7,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 3 runs | Quick Sync; 378, 443 and 444 frames encoded, 0 lagged (the first run of a batch starts later, as for 0.9.7) |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 359 frames, 0 lagged; replay saved; 30 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Window open, preview on (5 fps), then recording 1080p60 from the window with a square changing colour every 16 ms, 15 s each, 3 runs each alternating with the published 0.9.7 portable copy | Idle: 0.9.7 11.9 / 12.3 / 12.7 % of one core, 0.9.8 10.5 / 11.6 / 12.4 %; 99 MB private for both. Recording: 0.9.7 19.9 / 19.0 / 23.1 %, 0.9.8 25.1 / 19.8 / 19.0 %; 271 MB private for both. The same within the noise (both idle figures include meters moving with sound and an editor redrawing on screen) |
| Window open, preview on, every other window minimized so nothing on screen moves, 15 s, 3 runs each alternating | 0.9.7 11.6 / 11.7 / 11.8 % of one core, 0.9.8 11.9 / 12.9 / 13.8 %, both with the microphone's meter moving with the room's sound; 0.9.8 with the microphone off: 5.2 / 5.7 % (about 0.3 % of 16 threads, as in the README). 98–99 MB private for both |
| Flatpak (CI) | 13,967,360 bytes installed (13.3 MB, as in the README and the website) |
| Hand test by the owner | Push-to-talk on Right Alt with an administrator window in front, typing AltGr characters, and a recording heard only while the key was held; Preview FPS; *File › Check for updates…* |
| Executable | 8,262,656 bytes (0.9.7 as published: 8,233,472) |
| Automated tests and clippy | 170 passed (three ignored) on Windows; clippy clean; CI green on Windows and Linux |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, and Linux
outside CI (push-to-talk with a desktop's portal; the Flatpak is built and validated there).

2026-12-06, the Windows preview on its own clock (#205), measured by the contributor on Windows 11:
an optimized diagnostic build recorded a moving test window at 60 fps
with audio off. Each pair alternated the existing scheduler and a scheduler that advances
the next preview deadline from the previous deadline. The capture source and recording
settings were held constant.

| Preview setting | Pairs | UI texture updates/s before | UI texture updates/s after |
| --- | ---: | ---: | ---: |
| 5 fps | 2 | 4.79–4.90 | 5.00 |
| 15 fps | 3 | 13.43–13.91 | 14.98–15.01 |
| 30 fps | 3 | 24.46–24.56 | 29.06–29.30 |

The input to the preview averaged 36.6–38.4 frames/s across the runs. The preview still
depends on when that input arrives. Its longest observed gaps were 105 ms before and
109 ms after at 15 fps, and 76 ms before and 78 ms after at 30 fps. These are UI texture
updates. Physical screen presentation was outside this measurement.

All 16 recordings decoded at 1002×564 with frame timestamps 16.667 ms apart to three
decimal places, and none had a black interval at the detection threshold. A general
freeze detector flagged three clips. Tracking the moving circle in those decoded clips
found a longest stationary span of 50 ms in each.

2026-12-06, file pickers owned by the Tinycorder window (#204), checked by the contributor on Windows
11. Open **Settings → Output → Browse** and **File → Export Settings**. Switch away and back while
each dialog is open. The dialog should stay above Tinycorder whenever Tinycorder is active. Close the
picker once with Cancel and once by selecting a local folder with spaces or accented characters.
Check that focus returns to Tinycorder and that only the selection updates the draft.

An optimized diagnostic build alternated the owner handle off and on for four folder-picker runs per
mode. With no owner, the main window stayed enabled while the picker blocked its UI. With the owner
set, the picker belonged to Tinycorder and Windows disabled the main window until dismissal.
Cancelling to the first app redraw took 350–380 ms without the owner and 112–119 ms with it. Time to
first visibility overlapped (262–313 ms and 278–296 ms, respectively). The export dialog also took
ownership and re-enabled the app on Cancel. The owned picker returned a selection from a test folder
containing spaces and an accent.

2026-12-06, a still preview shown again (#206), checked by the contributor on Windows 11 with a
15 fps preview and a test window that turns from blue to green and then stays still while the
preview is off. In three alternating pairs during 60 fps recordings, the old code still showed
blue two seconds after the preview was turned on again; with the change it turned green every
time, and also when not recording. The six recordings decoded at 1002×564 with frame
timestamps 16.667 ms apart and the same blue-to-green change.

2026-12-07, a game behind an anti-cheat in the application audio list, Windows 11, the owner's PC,
with Steam and *Rob Run* (started through Steam's `start_protected_game.exe`) open:

| Check | Result |
|---|---|
| Audio applications before the change | brave.exe, steamwebhelper.exe, VSCodium.exe: *Rob Run* missing (reading its modules is refused) |
| Audio applications after it | brave.exe, ROB RUN.exe, steamwebhelper.exe, VSCodium.exe |
| Window Capture list | "ROB RUN — ROB RUN.exe" instead of "ROB RUN — " |
| 3 s of process loopback from `ROB RUN.exe` while it played music, and from `steamwebhelper.exe` | Peak 0.0375 (the game's sound), against 0.0000 (silence, what the owner got by picking Steam) |
| Automated tests and clippy | 175 passed (three ignored) on Windows; clippy clean |

2026-12-07, the window opening where it was, Windows 11, the same PC (one 1920×1080 screen at
100 %), release builds, a portable copy with its own `settings.json`, the window moved and sized
from outside and closed with a close message as the title bar's button does:

| Check | Result |
|---|---|
| Moved to (300, 150) at 1000×700, closed, opened again | At (300, 150), 1000×700; saved `{"position":[300,150],"size":[984.0,661.0],"maximized":false}` |
| Maximized, closed, opened again | Maximized; restored down it goes back to (300, 150), 1000×700 |
| Minimized, closed, opened again | Shown normally at the place it had before being minimized |
| Saved place moved by hand to (5000, 5000), off every screen | Opens where Windows puts a new window, (182, 182), and that place is saved |
| Executable | 8,282,112 bytes (`main`: 8,269,824). eframe's own `persistence` feature would have added 600,576 bytes and three crates |
| Automated tests and clippy | 177 passed (three ignored) on Windows; clippy clean |

Not verified: two screens with different scales (the window is moved in desktop pixels while
hidden, as eframe does, and winit keeps its size in points when it lands on another scale), and
Linux outside CI.

2026-12-07, push-to-talk on any Ctrl, Alt, Shift or Caps Lock alone, Windows 11, the owner's PC
with a Spanish keyboard layout (AltGr), release build. The real key listener watched Left Ctrl,
Caps Lock, Left Shift and Right Alt at once, and keys were sent by scan code with `SendInput`.
The AltGr checks were run with no keyboard hook, and again while another thread of the test had
a low-level keyboard hook (`WH_KEYBOARD_LL`, as Discord or AutoHotkey install) that answered at
once, then one that took 60 ms per key:

| Check | Result |
|---|---|
| AltGr pressed and let go | Right Alt down and up; no Left Ctrl (Windows sent its extra Ctrl with Right Alt's code). Same with both hooks |
| Left Ctrl pressed | Passed on after 36 ms with no hook, 48 ms with the quick hook, 101 ms with the 60 ms hook (the AltGr wait) |
| A left Ctrl and a right Alt sent together with the same time, as AltGr comes from some keyboards | No hook and quick hook: only Right Alt. 60 ms hook: Left Ctrl passed on, then taken back when the right Alt came |
| Left Ctrl held, Right Alt 40 ms later, Left Ctrl let go, Right Alt 5 ms after it | Left Ctrl down and up, Right Alt down and up, with and without the hooks |
| Left Ctrl, then Right Alt 80 ms later, let go in reverse | Both keys down and up, with and without the hooks |
| Pause (E1 1D 45), Right Ctrl, Right Shift | Nothing |
| Left Ctrl then Pause at once | Left Ctrl down and up |
| Left Shift held, its press repeated | One press, then one release |
| Caps Lock pressed twice | Two presses and releases; capitals off before and after |
| Executable | 8,283,136 bytes (`main`: 8,282,112) |
| Automated tests and clippy | 180 passed (three ignored) on Windows; clippy clean |

Not verified: a physical AltGr key (the owner's hand test), and a key let go on another desktop
(UAC) with each new key.

2026-12-07, a second combination for every hotkey, Windows 11, the owner's PC, release build:

| Check | Result |
|---|---|
| Real registration of Start / Stop Recording on F13 and F14, and push-to-talk on F15 and Right Shift alone, keys sent with `SendInput` | All four registered; F13 and F14 each toggled the recording, F15 and Right Shift each turned push-to-talk on and off as its first and second combination |
| Settings › Hotkeys in English with two combinations for Start / Stop Recording and push-to-talk, and in French while a second one for Pause waits for a key | + beside the actions with one combination, the second rows under the first, the fields lined up, and the dialog as wide as on its other pages |
| Executable | 8,307,200 bytes (`main`: 8,283,136) |
| Automated tests and clippy | 183 passed (three ignored) on Windows; clippy clean |

Not verified: the Linux desktop portal with two shortcuts for one action (outside CI).

2026-12-07, the notice of a hotkey that starts or stops a recording, Windows 11, the owner's PC
(1920×1080), release build, a portable copy with *Show notifications* on, Start / Stop Recording on
F13 and Take Screenshot on F14, keys sent with `keybd_event`:

| Check | Result |
|---|---|
| F13 pressed with another window in front | Recording started; 0.6 s later a window of class `TinycorderFlash` was shown with display affinity 17 (`WDA_EXCLUDEFROMCAPTURE`); 2.4 s later it was gone |
| A screen copy (GDI) and the app's own screenshot through Display Capture, 0.6 s after F13 | No trace of the notice: none of its red dot's pixels at the top centre |
| The same with a test build that leaves the notice capturable | The notice in both, at the top centre: a rounded dark box with a red dot and "Recording started" (51 red pixels) |
| With a recording running and Start / Stop Replay Buffer on F15, F15 pressed twice in a row, five times | 0.4 s later each time exactly one `TinycorderFlash` window, the newer notice; gone 2.6 s later |
| Executable | 8,327,168 bytes (`main`: 8,320,000) |
| Automated tests and clippy | 185 passed (four ignored) on Windows; clippy clean |

Not verified: a second screen, other display scales, and a game in exclusive full screen (where
nothing can be drawn over it, as for any notification).

2026-12-07, the preview's size, Windows 11, the owner's PC (1920×1080 screen, scale 1), release
build with the preview's sizes written to a file, a portable copy with Display Capture and the
preview at 30 a second, 8 s each:

| Check | Result |
|---|---|
| Before (main) | Every other picture 873×491 and 871×489, drawn 872.78 and 871.22 points wide in a 1168×490 area: never pixel for pixel |
| After | Every picture 871×489, drawn at 871×489 points on whole pixels (155, 37) |

2026-12-07, the notice's dot, Windows 11, the owner's PC (1920×1080, scale 1), release build, a
test build that leaves the notice capturable, Start / Stop Recording on F13:

| Check | Result |
|---|---|
| Before (`main`), the dot enlarged 16 times | Drawn with GDI's `Ellipse`: a jagged edge, with corners that stick out |
| After, the dot enlarged 16 times | A round dot, 10 pixels across, the same on all four sides, with a smoothed edge; its corners are exactly the box's colour, so no square shows around it |
| Executable | 8,328,704 bytes (`main`: 8,327,168) |
| Automated tests and clippy | 186 passed (four ignored) on Windows; clippy clean |

Not verified: other display scales on a real screen (the test covers 15 and 20 pixels).

2026-12-07, release 0.9.9, Windows 11 (the release build of that branch), same PC as release 0.9.8,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 3 runs | Quick Sync; 471, 471 and 472 frames encoded, 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 397 frames, 0 lagged; replay saved; 33 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Window open, preview on (5 fps), then recording 1080p60 from the window with a square moving and changing colour every 16 ms, 15 s each, 3 runs each alternating with the published 0.9.8 portable copy | Idle: 0.9.8 9.6 / 7.8 / 11.5 % of one core, 0.9.9 7.9 / 11.2 / 11.4 %; 98–99 MB private for both. Recording: 0.9.8 21.3 / 20.3 / 18.0 %, 0.9.9 21.7 / 20.7 / 24.2 %; 271 MB private for both. The same within the noise |
| The same with Preview FPS at 30 | Idle: 0.9.8 22.7 / 23.7 / 25.6 %, 0.9.9 25.3 / 27.9 / 28.9 %; 102–104 MB private for both. Recording: 0.9.8 28.4 / 30.4 / 32.7 %, 0.9.9 35.8 / 36.9 / 31.8 %; 275 MB private for both. 0.9.9 keeps the rate it is set to (29 pictures a second instead of about 24, as measured for the Preview FPS fix in this release), and each picture costs about the same in both: about 0.7 % of a core above the 5 fps figure |
| Hand test by the owner | The two combinations of a hotkey, keys alone for push-to-talk, the notice of a hotkey, the window's place, the new look and icon; the preview and the notice's dot again after their fixes |
| Flatpak in CI, `flatpak info --show-size` | 14,023,168 bytes installed, 13.4 MB (0.9.8: 13,967,360) |
| Executable | 8,329,216 bytes (0.9.8 as published: 8,265,216) |
| Automated tests and clippy | 187 passed (four ignored) on Windows; clippy clean |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, a second
screen or other display scales, Linux outside CI (two shortcuts for one action through a desktop's
portal, the preview at 30 a second; the Flatpak is built and validated there), and *Update now*
from 0.9.8 to 0.9.9 (only possible once 0.9.9 is published).

2026-12-11, the camera's picture in the preview at the preview's rate, Windows 11, the same PC,
release builds, a portable copy with Display Capture, the Integrated Camera (bottom right, 30 %)
and the preview at 5 fps, window open, not recording. In this dark room the camera sends about
10 pictures a second, not 30:

| Check | Result |
|---|---|
| Pictures put on screen, from a build that logs them, 15 s | Preview at 5 fps: `main` 9.98 camera pictures a second (each one the camera sends) and 15.1 window passes a second; this change 5.00 a second, 198–203 ms apart, and 10.1 passes. With music playing (the meters draw the window 15 times a second): 5.00 a second, 190–210 ms apart. Preview at 30 fps: 9.99 a second for both, all the camera sends |
| Desktop audio and microphone off, so the meters do not draw the window, 30 s, 4 runs each alternating with `main` | CPU in % of one core: `main` 14.5 / 12.4 / 14.3 / 13.6 (13.7), this change 9.7 / 10.5 / 11.5 / 10.1 (10.5). Private memory 116–123 MB for both |
| Music playing through desktop audio, 30 s, 3 runs each | `main` 15.9 / 16.1 / 16.7 % (16.2), this change 14.2 / 14.1 / 14.3 % (14.2) |
| The camera in the preview, enlarged | The same picture and colours as `main` |
| Executable | 8,344,064 bytes (`main`: 8,342,016) |
| Automated tests and clippy | 196 passed (four ignored) on Windows; clippy clean |

Not verified: a camera that sends 30 pictures a second (in good light; it saves more there, as
`main` puts every one on screen), Linux and macOS (the same shared code).

2026-12-11, a preview picture that repeats the last one is not shown again, Windows 11, the same
PC, release builds, a portable copy with Display Capture, desktop audio and microphone off (so the
meters do not draw the window), window open and kept on top of a still grey window that covers the
rest of the screen:

| Check | Result |
|---|---|
| Pictures and window passes a second, from a build that logs them, preview at 5 fps | `main`: 5 desktop frames a second, all 5 the same as the picture before, and 5 window passes a second. With Tinycorder under the grey window too: 0 frames and 1 pass a second. So each pass of our own window (hidden from capture) made the desktop present a frame, which made the next picture and the next pass |
| CPU, 15 s, 3 runs each alternating with `main`, preview at 5 fps | In % of one core: `main` 3.02 / 3.96 / 3.96 (3.65), this change 0.10 / 0.62 / 0.73 (0.48) |
| The same at 30 fps | `main` 23.65 / 23.23 / 22.40 (23.1), this change 2.71 / 1.67 / 3.33 (2.57) |
| The preview with the grey window changing between red and blue every 2 s, Tinycorder not hidden from capture, 4 screenshots 1 s apart | The preview follows each change |
| Self-test 6 s with `preview`, 2 runs each alternating with `main` | 258 and 324 frames encoded, 22 and 27 preview pictures, 0 lagged (`main` 325 and 325, 27 and 28, 0 lagged); the counts follow what moved on the screen |
| Unit test | A picture the same as the last one, at the same size, is not stored again and asks for no pass; a changed pixel or another size is a new picture |
| Executable | 8,346,112 bytes (`main`: 8,345,600) |
| Automated tests and clippy | 198 passed (four ignored) on Windows; clippy clean |

The window also forgets the number of the picture it shows when a recording starts: the recording's
capture counts its pictures from 0 again, and with pictures no longer counted on a still screen,
the preview's last one could have the same number as the recording's first, which would not have
been shown until the screen changed.

Not verified: Linux and macOS (the same shared code; on Linux the window is not hidden from
capture, so it shows itself and keeps changing while in view), and a second screen.
2026-12-11, a faster webcam scaling, Windows 11, the same PC, release builds. While recording,
every webcam picture is scaled to the webcam's place in the recording; the self-test's `webcam`
mode now does the same with a 1280×720 picture 30 times a second (it used to place one ready-made
picture once, so earlier webcam figures leave this cost out):

| Check | Result |
|---|---|
| `camera::resize_speed`, 1280×720 scaled to the default place at 1080p (576×324), at 4K (1152×648), and to 1920×1080 | 1.05, 4.7 and 12.9 ms a picture, against 3.4, 14.3 and 39.5 ms before |
| Self-test 20 s 1080p60 with `webcam`, a still grey window over the screen, 3 runs each alternating with the same self-test and the old scaling | CPU seconds: old 4.88 / 5.33 / 5.17 (5.13), this change 3.33 / 4.67 / 3.31 (3.77), about 6 % of one core less; 1099, 1099, 1099 and 1099, 1077, 1099 frames encoded, 0 lagged |
| The pictures | The same bytes as before (unit test), so recordings and screenshots with the webcam are unchanged |
| Executable | 8,347,648 bytes (old scaling: 8,348,160) |
| Automated tests and clippy | 198 passed (five ignored) on Windows; clippy clean |

Not verified: a real webcam (the scaling does not depend on what it sends), Linux (the same shared
code, also used there to fit a small webcam to the compositor's minimum size).
2026-12-11, the Linux webcam picture copied row by row. Linux cannot be run on this PC, so the
packing (plain Rust) was timed on Windows in a temporary test, and correctness is left to the
existing Linux tests in CI:

| Check | Result |
|---|---|
| A 1280×720 picture, rows 5120 and 5184 bytes apart, 50 runs each, release build | Byte by byte (before): 3.07 ms a picture both ways; row by row: 0.72 and 0.73 ms. The same bytes |
| `linux::camera::row_padding_is_dropped` (CI) | Padded rows are packed, short buffers are rejected, as before |

The same change was tried for the Windows copy and left out: there the compiler already turns the
byte-by-byte copy into fast code (0.68 ms a picture), and copying rows then setting the fourth bytes
took 0.85 ms. Keeping last picture's buffer to copy into would bring it to 0.22 ms, but keeps
another picture (3.7 MB at 1280×720) in memory all the time.

Not verified: a run on Linux (its allocator grows a buffer differently, so the saving there may be
smaller).
2026-12-11, the window woken for the recording timer's next second, Windows 11, the same PC,
release builds with the change that shows a preview picture only when it differs (without it, the
preview's own passes hide this one), a portable copy with Display Capture, desktop audio and
microphone off, preview at 5 fps, window open on top of a still grey window, recording 1080p60
started and stopped with the hotkey:

| Check | Result |
|---|---|
| Window passes and the timer, from a build that logs each pass, 18 s of recording | 1.22 passes a second (before: at least 4, one every 250 ms). Seconds 0 to 18 all shown, none skipped; each first shown 16–33 ms after it began |
| CPU cycles of the process while recording, 15 s, 3 runs each alternating | Millions a second: before 442.5 / 390.0 / 504.2 (445.6), this change 452.0 / 322.3 / 361.0 (378.4). The runs vary more than the passes saved; the change is in the passes above |
| Executable | 8,346,112 bytes, the same |
| Automated tests and clippy | 197 passed (four ignored) on Windows; clippy clean |

A failed recording (a full disk, an encoder error) is now noticed up to about 1 s after it happens
instead of 250 ms, unless something else wakes the window first; hotkeys and the tray wake it at
once, as before.

Not verified: Linux (the same shared code).
2026-12-11, the preview picture handed to egui as premultiplied, Windows 11, the same PC, release
builds:

| Check | Result |
|---|---|
| An 871×489 opaque picture made into an egui image, 100 runs, release build | 0.39 ms with `from_rgba_unmultiplied` (a look at each pixel's alpha), 0.26 ms with `from_rgba_premultiplied`; the same pixels |
| Preview at 30 fps, window on top of a window changing colour every 15 ms, process CPU cycles 15 s, 3 runs each alternating with `main` | Millions a second: `main` 625.1 / 644.6 / 670.9 (646.9), this change 604.9 / 655.9 / 652.3 (637.7), within the noise; about 4 ms of CPU a second less at 30 fps by the timing above |
| Automated tests and clippy | 197 passed (four ignored) on Windows; clippy clean |

Replacing the texture's pixels (`set_partial`) instead of making it again for each picture was also
tried, and left out: no difference in these runs.
2026-12-11, a frame due on an unchanged canvas reuses the last conversion, Windows 11, the same PC,
release builds, self-tests of 1080p60 with Quick Sync. CPU cycles of each thread from
`QueryThreadCycleTime`, over 13 s of each run, 3 runs each alternating with `main`:

| Check | Result |
|---|---|
| Screen covered by a still grey window, 20 s, millions of cycles a second | `video-frames` (the frame producer): `main` 117.9 / 106.8 / 111.5, this change 4.7 / 6.0 / 5.9. `video-encoder`: `main` 137.1 / 122.3 / 128.4, this change 153.2 / 173.8 / 165.0. The whole process: `main` 454.3 / 391.2 / 402.0 (415.8), this change 330.3 / 369.8 / 366.6 (355.6), about 15 % less. 1097–1098 frames encoded, 0 lagged, in all |
| A window changing colour every 15 ms over the screen, 20 s | `video-frames`: `main` 114.5 / 118.0 / 108.8, this change 89.7 / 87.3 / 100.1 (it now sleeps straight to the next frame). The whole process: `main` 521.6 / 505.1 / 475.8 (500.8), this change 496.7 / 476.9 / 546.7 (506.8), the same within the noise. 1095–1098 frames encoded, 0 lagged |
| A window switching between red and blue every 2 s, 12 s self-test, every frame of the file decoded with Media Foundation and its centre read, 3 runs of this change and 3 of `main` | The colour changes every 2.0 s in the file, as on the screen, with no frame left over from the other colour and no gap over 20 ms between frames, the same as `main`; 616–619 frames each |
| Unit test | See `a_slot_queued_again_for_an_unchanged_canvas_is_not_overwritten` above |
| Executable | 8,346,112 bytes (`main`: 8,345,600) |
| Automated tests and clippy | 198 passed (four ignored) on Windows; clippy clean |

The encoder's thread used somewhat more cycles on the still screen with this change; the process as
a whole used less. Not verified: NVIDIA and AMD encoders (they get the same surface for several
frames in a row, as Quick Sync did here, and only read it) and the software encoder outside its
unit test.
2026-12-11, the microphone read when Windows signals a packet, Windows 11, the same PC, release
builds, a portable copy with the laptop's microphone on (desktop audio off), Display Capture,
preview at 5 fps, window open:

| Check | Result |
|---|---|
| CPU cycles of each thread (`QueryThreadCycleTime`), 20 s, 3 runs each alternating with `main` | `audio-Microphone`, millions a second: `main` 21.8 / 21.0 / 16.9 (19.9), this change 10.4 / 11.2 / 10.0 (10.5). The whole process: `main` 135.0 / 131.4 / 119.2, this change 112.7 / 114.5 / 110.3 |
| Packets handed to the mixer, from builds that log the longest wait between two in each second, 20 s, 2 runs each alternating | Both 100–101 a second. Longest wait in a second, median and worst: `main` 13.4 and 14.1 ms, 15.3 and 15.6 ms; this change 10.4 and 11.1 ms, 10.4 and 10.7 ms. The mixer keeps a 10 ms cushion, so packets that come more evenly are less likely to have sound cut |
| Recording 10 s with the hotkey, microphone on | 13.8 s file, 1920×1080, stereo audio at about 190 kbit/s |
| Automated tests and clippy | 197 passed (four ignored) on Windows; clippy clean |

Desktop sound is still looked for (every 5 ms, every 10 ms in silence): a loopback stream sends
nothing while nothing plays. Not verified: other microphones and USB audio interfaces (a driver that
never signals is still read every 10 ms).

2026-12-11, the webcam converted by Media Foundation's advanced converter, Windows 11, the same PC,
release builds, a portable copy with the laptop's webcam (1280×720 NV12 at 30 fps; it says BT.601,
full range 0-255, BT.709 primaries) at the bottom right, Display Capture, preview at 5 fps, window
open and covered by a still window, not recording:

| Check | Result |
|---|---|
| CPU of the process (`QueryProcessCycleTime`), 15 s, 3 runs each alternating with `main` | Millions of cycles a second: `main` 584.5 / 568.0 / 570.0, this change 357.5 / 327.2 / 337.7. One core: `main` 19.0 / 19.8 / 18.8 %, this change 11.0 / 10.8 / 11.4 % |
| Private memory at the end of the same runs | `main` 123.5 / 118.8 / 114.8 MB, this change 126.7 / 129.8 / 130.0 MB |
| Colours of one flat NV12 picture, described as this webcam describes it, through both converters | The simple converter always takes BT.601 with 16-235. The advanced one takes its formula from the primaries (BT.709 here) and honours full range: (100, 90, 200) came out as RGB (213, 73, 30) instead of (211, 54, 20). Told BT.601, SMPTE 170M primaries and 16-235, it gives the simple one's colours within 2 levels (now a unit test) |
| Mean colour of the webcam's pictures (frames 30-39), a room lit by a white screen, alternating | Simple converter B G R 56.8 64.4 56.2; advanced with the change 59.1 65.0 56.2 and 56.7 65.1 59.8; advanced without it 63.1 70.8 63.3 and 71.2 71.4 57.8 (the camera's own exposure moves a few levels between runs) |
| A picture from each converter through the camera's capture code, looked at | Upright and alike in colour and brightness |
| The camera's mode | Still its native NV12 1280×720 at 30 fps. Changing the camera's own media type instead made it pick MJPG, so the change is made on the converter |
| Automated tests and clippy | 201 passed (five ignored) on Windows; clippy clean |

Not verified: cameras that send YUY2 or MJPG at the mode chosen, or RGB (left as it was), and a
camera changing its picture size mid-stream (the colours are set again then; if that fails the
pictures still come, only a little lighter).

2026-12-11, the webcam's picture put on screen with the screen's, Windows 11, the same PC, release
builds before the advanced converter (above), a portable copy with the laptop's webcam at the bottom
right, Display Capture, preview at 5 fps, window open and covered, not recording. Moving screen: a
window changing colour every 15 ms; still screen: the same window in one colour:

| Check | Result |
|---|---|
| Passes of the window a second, from builds that count them, 15 s | Moving screen: `main` 10 (2 runs), this change 5 (3 runs). Still screen: 5 in both (the webcam's own clock) |
| An earlier try (a camera picture with the screen's only if the last went half an interval before) | Some runs stayed at 10: when the webcam's own clock came due just before each screen picture, the two never met. Now every new screen picture takes the webcam's |
| CPU of the process, moving screen, 15 s, 3 runs each alternating with `main` | Millions of cycles a second: `main` 333.4 / 358.0 / 345.6, this change 297.9 / 308.5 / 307.0. One core: `main` 11.6 / 11.9 / 13.2 %, this change 9.8 / 10.1 / 10.2 % |
| Private memory at the end of the same runs | `main` 119-122 MB, this change 122-127 MB (the camera's pictures vary; nothing more is kept) |
| Automated tests and clippy | 202 passed (five ignored) on Windows; clippy clean |

The webcam sent fewer pictures in the dark room than in the lit one above, so these runs used less
CPU than those. Not verified: Linux, which uses the same code in the window.

2026-12-11, no preview pictures while another window hides the whole window, Windows 11, the same
PC, release builds, a portable copy with no webcam and no audio, Display Capture, preview at 5 fps.
The screen was covered by a topmost window changing colour every 15 ms, the Tinycorder window under it
(covered), then put above it (shown), then put back under it:

| Check | Result |
|---|---|
| CPU of the process (`QueryProcessCycleTime`), 12 s per phase, millions of cycles a second | Covered: `main` 126.3 / 130.4, this change 36.5 / 37.5. Shown: `main` 131.0 / 131.4, this change 142.3 / 134.5. Covered again: `main` 127.9 / 130.8, this change 35.4 / 38.1 |
| Passes of the window a second, from builds that count them | Covered: `main` 5, this change 1 (the CPU figure). Shown: 5 in both, from the first second after it was put above. A first version went on at 2 a second once covered again: the window's refresh of a stale preview made a picture at each pass. It no longer refreshes while covered |
| Recording 10 s with the hotkey while covered | 13.3 s file, 1920×1080 |
| Unit test with real windows | Covered by one window over all of it or over exactly it; not by one over part of it, two over half each, a layered window, a tool window, a window of the same program, a window under it, or when closed |
| Automated tests and clippy | 203 passed (five ignored) on Windows; clippy clean |

Not covered on purpose (the preview keeps going): windows that can be seen through (layered,
click-through, drawn by composition as many Store apps and the Alt+Tab view), tool windows, windows
cut to a shape, and several windows that cover it only together. A still screen made no picture
while covered, so the one shown when the window comes back may be up to a second old (the window's
next pass refreshes it). Not verified: games in exclusive full screen over the window, and other
setups of several screens.
2026-12-11, Linux, the frame with the webcam on top made again only when the screen or the webcam
changed (CPU path): tested by CI only, no Linux PC at hand.

| Check | Result |
|---|---|
| Unit test `a_composed_picture_is_made_again_only_when_the_screen_or_the_webcam_changed` | The same frame while neither changes; made again for a new webcam picture, a new screen picture or the webcam moved, with the right pixels; in the last one's memory once nothing else holds it |
| CI on Ubuntu (Rust 1.95 and stable) | Tests and clippy pass |

Not verified: a real recording with a webcam on Linux, and its CPU use.
2026-12-11, Linux, the webcam's pictures converted only as often as the preview can use them when
not recording: tested by CI only, no Linux PC at hand.

| Check | Result |
|---|---|
| Unit test `the_gate_lets_through_pictures_at_least_its_gap_apart` | A camera at 30 fps: all 30 a second with no gap, 10 with a 100 ms gap (preview at 5 fps), all 30 again once recording |
| Unit test `the_best_mode_of_a_camera_is_asked_for` | Of a webcam's modes, the largest up to 1280 wide at 25 fps or more, as JPEG only if it can be decoded and is better; modes on the GPU or of no stated size are left out |
| Unit test `nvenc_takes_rgb_only_where_the_colours_come_out_right` | NVENC gets NV12 before GStreamer 1.26, which marked a video made from RGB as RGB |
| Unit test `without_a_recording_camera_pictures_are_needed_twice_per_preview_picture` | Half the preview's interval apart, none apart while recording or before the window says |
| Windows tests and clippy | 204 passed (five ignored); clippy clean. Windows does not use the gap |
| CI on Ubuntu (Rust 1.95 and stable) | Tests and clippy pass |

Not verified: a real webcam on Linux, and its CPU use.

2026-12-12, the webcam's last picture buffer reused for the next one on Windows, Windows 11, the
same PC, release builds with the advanced converter (above), a portable copy with the laptop's
webcam (1280×720) at the bottom right, Display Capture, preview at 5 fps, window open above a
window changing colour every 15 ms, not recording, 20 s, 3 runs each alternating with `main`:

| Check | Result |
|---|---|
| CPU cycles of the `camera` thread, millions a second | `main` 90.8 / 94.8 / 96.4, this change 39.7 / 39.6 / 40.2, 58 % less. The whole process: `main` 281.0 / 305.5 / 311.4, this change 232.2 / 256.0 / 243.9 |
| Private memory at the end | `main` 137.4 / 134.0 / 133.5 MB, this change 136.7 / 136.9 / 137.1 MB |
| Unit test `a_replaced_picture_gives_its_pixels_back_once_nothing_holds_them` | A replaced picture's pixels come back only when nothing else holds them |
| Automated tests and clippy | 214 passed (five ignored) on Windows; clippy clean |

A first measurement on 2026-12-11, with the simple converter, gave 6 % less in the camera thread
and about 7 MB more memory: with the advanced converter, a new buffer for each picture was most of
the thread's work.

2026-12-12, release 0.9.10, Windows 11 (the release build of that branch), same PC as release 0.9.9,
encoding on its Intel GPU (Quick Sync):

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 3 runs | Quick Sync; 471, 470 and 471 frames encoded, 0 lagged |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 356 frames, 0 lagged; replay saved; 21 preview pictures, the last 640×360 (the count follows what moved on the screen); a 1920×1080 screenshot |
| Window open, preview on (5 fps), desktop audio and microphone off, 15 s each, 3 runs each alternating with the published 0.9.9 portable copy; CPU cycles of the process, millions a second | On a still screen: 0.9.9 145.0 / 152.1 / 149.9, 0.9.10 44.3 / 45.6 / 43.5, 70 % less; 93–95 MB private for 0.9.9, 88 MB for 0.9.10. Above a window changing colour every 15 ms: 0.9.9 130.9 / 129.4 / 125.6, 0.9.10 130.6 / 132.0 / 125.7, the same; 99 MB private for 0.9.9, 95 MB for 0.9.10 |
| The same, recording 1080p60 above that window | 0.9.9 526.4 / 494.9 / 538.6, 0.9.10 485.3 / 473.5 / 524.1, the same within the noise; 190–194 MB private for 0.9.9, 192–199 MB for 0.9.10. Each run left an MP4 of 3.7 to 4.1 MB |
| The same with *Enable Preview* unticked | Still screen: 0.9.9 28.3 / 28.9 / 28.0, 0.9.10 30.9 / 27.7 / 25.9. Changing window: 0.9.9 28.5 / 27.6 / 32.6, 0.9.10 27.5 / 28.9 / 29.8. 76–77 MB private for both: with desktop audio off and something moving on the screen, about a fifth of the CPU with the preview on |
| 0.9.10 on a still screen with desktop audio on, preview on, 3 runs | 201.8 / 194.6 / 140.5 million cycles a second (0.3 to 0.4 % of 16 threads, as the README's ~0.3 %), 93–94 MB private (README ~100 MB) |
| 0.9.10 above the changing window with desktop audio on, preview on and off alternating, 3 runs each | On: 205.1 / 200.0 / 162.5, 98–100 MB private. Off: 123.0 / 123.8 / 133.0, 82 MB private. With the default desktop audio, unticking *Enable Preview* saves about a third of the CPU (README) |
| Flatpak in CI, `flatpak info --show-size` | 14,063,104 bytes installed, 13.4 MB (0.9.9: 14,023,168) |
| Executable | 8,355,328 bytes (0.9.9 as published: 8,331,264) |
| Automated tests and clippy | 214 passed (five ignored) on Windows; clippy clean |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, a second
screen or other display scales, Linux outside CI (the webcam changes on Linux; the Flatpak is
built and validated there), a hand test of this build by the owner, and *Update now* from 0.9.9
to 0.9.10 (only possible once 0.9.10 is published).

2026-12-12, the preview picture made small on the graphics card (Windows), Windows 11, the same PC
(Intel Core i7-13620H, the screen on its Intel GPU), release builds of `main` and of the change,
portable copies, Display Capture of the 1920×1080 screen, preview at 5 fps, window open, 15 s,
3 runs each alternating with `main`; CPU cycles a second (millions):

| Check | Result |
|---|---|
| Above a window changing colour every 15 ms, sound off | Process: `main` 120.7 / 135.2 / 142.4, this change 98.5 / 91.7 / 93.8 (about 31 % less). Capture thread: `main` 72.3 / 85.3 / 89.7, this change 30.1 / 26.2 / 27.0. The window's thread rises from about 19 to about 30; most of that seems to be the CPU running slower with less to do (the same work, at a lower clock, counts more cycles), but it stayed so with the CPU's minimum state at 100 %, so part of it is not explained. Private memory 95.7–96.3 MB against 93.2–94.9 MB |
| Still screen, microphone on (its room noise keeps the meters moving, so the window draws 15 times a second, which makes the screen report changes) | Process: `main` 205.7 / 212.6 / 173.0, this change 169.5 / 154.2 / 146.7. Capture thread: `main` 79.4 / 81.9 / 70.3, this change 25.1 / 26.4 / 24.7. Private memory 93.6–93.9 MB against 91.9–92.0 MB |
| Recording 1080p60 above the changing window, 2 runs each | Process: `main` 479.6 / 576.5, this change 456.7 / 546.0. Capture thread: `main` 131.5 / 159.6, this change 84.2 / 105.5. Private memory 197.9 / 201.3 MB against 194.0 / 197.1 MB. Each run left an MP4 of 4.2 to 4.3 MB |
| Window Capture of a 1000×700 window changing colour every 15 ms, 2 runs each | Process: `main` 103.2 / 102.6, this change 83.9 / 78.4. Private memory 86.1–86.4 MB against 90.9–91.1 MB: the picture is not much bigger than the preview, so little memory is saved on the copy read back, and the graphics driver keeps about 2–3 MB once it has prepared a shader (the same with the compiler not loaded at all) |
| Time for one preview picture (temporary timing in a test build) | About 7 ms of which 5 ms averaging on the CPU, against about 2.8 ms, most of it waiting for the graphics card |
| The preview of a page of text of 9 to 36 pt and fine lines, screenshots of the window | The text area of the preview is the same, pixel for pixel, as with `main` |
| Unit test `the_built_in_shaders_are_the_source_compiled` | The shader bytes built into the program are what Windows' compiler (d3dcompiler_47.dll) makes of the shader's source; a first version compiled them when needed, which left about 5 MB of memory behind |
| Executable | 8,361,984 bytes against 8,355,328 (+6.5 KB) |
| Automated tests and clippy | 215 passed (five ignored) on Windows; clippy clean |

Not verified: other graphics cards (the unit test also ran on the real Intel one); a graphics card
that cannot run the shader, where the CPU makes the picture as before.

2026-12-12, the meters resting while out of sight or showing nothing, Windows 11, the same PC,
release builds of `main` (before the preview change above) and of the change, portable copies,
Display Capture, preview at 5 fps, the laptop's microphone on in a quiet room (its noise sits
around −60 dB, the meters' floor), desktop audio off, 15 s, 3 runs each alternating with `main`;
CPU cycles a second (millions):

| Check | Result |
|---|---|
| Window covered by another window, still screen | Process: `main` 192.3 / 185.7 / 183.4, this change 36.6 / 28.1 / 32.0. The window's thread: `main` 92–99, this change 3–5. Private memory 82.8–83.2 MB against 77.2–78.2 MB |
| Window in view, still screen, microphone with push-to-talk waiting (its meter shows nothing) | Process: `main` 201.8 / 180.5 / 193.4, this change 42.3 / 55.8 / 50.8 |
| Window in view, still screen, microphone without push-to-talk | Process: `main` 284.4 / 270.0 / 259.5, this change 216.8 / 225.5 / 206.1; the window's thread 95–104 against 67–77 (no second pass for each wake) |
| Recording 1080p60 above a window changing colour every 15 ms, Tinycorder covered, microphone without push-to-talk, 2 runs | Process: `main` 600.1 / 648.2, this change 530.3 / 552.7; the window's thread 72–79 against 4–5. MP4s of 4.6 to 4.8 MB |
| Covered 12 s, shown 12 s, covered again 12 s | 33.8, 238.1 and 37.1: the meters start again when the window shows |
| Screenshots with a quiet tone playing and the microphone on | The desktop meter shows the tone at about −34 dB and the microphone's its noise and peak mark, as before |
| Automated tests and clippy | 217 passed (five ignored) on Windows; clippy clean |

Not verified: speaking with push-to-talk held (no one to speak here at night); Linux, where
`covered` is always false, so only the wake changes apply.

2026-12-12, the preview's CPU scaling without divisions (Linux, and Windows where the graphics card
cannot make the picture), Windows 11, the same PC, release build, `preview_downscale_speed`
(1920×1080 to 868×488, 50 pictures a run), 3 runs each:

| Check | Result |
|---|---|
| Time a picture | Before 2.56 / 2.54 / 2.50 ms, this change 1.88 / 1.87 / 1.93 ms (25 % less) |
| Time a picture again later, `main` and this change alternating, 4 rounds (the PC was slower then) | `main` 2.84 / 2.81 / 2.66 / 2.76 ms, this change 2.14 / 2.05 / 2.05 / 2.14 ms (24 % less) |
| Unit tests `preview_downscale_averages_every_pixel`, `preview_downscale_matches_the_straightforward_average`, `preview_downscale_divides_exactly_up_to_the_largest_blocks` | The same pixels, to the byte, in debug (with the bounds checked) and release builds; with the shorter multiplication first tried (2^36), the last test fails for 1185 of the row counts it checks |
| Automated tests and clippy | 218 passed (five ignored) on Windows; clippy clean |

Not verified: the Linux app itself (no Linux PC here); CI runs the tests there.

2026-12-12, screenshots kept from the duplication's own picture instead of a copy of every frame,
Windows 11, the same laptop (1920×1080 screen, Intel UHD), release builds of `main` and of the
change, portable copies, Display Capture, preview at 5 fps, no audio, alternating; private memory:

| Check | Result |
|---|---|
| Idle, 15 s after start, 3 runs each | `main` 92.8 / 93.4 / 93.6 MB, this change 84.8 / 84.9 / 85.1 MB |
| Recording 1080p60 for 20 s, 3 runs each | `main` 261.3 / 261.7 / 262.1 MB, this change 253.7 / 253.7 / 253.2 MB |
| Idle with the preview off | `main` 76.9 MB, this change 64.6 MB |
| CPU recording a moving screen, 15 s, 3 runs each (millions of cycles a second) | `main` 501 / 435 / 477, this change 493 / 467 / 483: the same within the noise |
| Five hotkey screenshots of a white screen, the pointer moved between them | 1920×1080 each, with the pointer drawn where it was (the same dark pixels as `main`) and nothing else |
| Size of `tinycorder.exe` | 512 bytes more |
| Automated tests and clippy | 220 passed (five ignored) on Windows; clippy clean |

Not verified: a 4K screen (the copy saved there is 33 MB), and a graphics card with its own
memory, where the saving is in its memory rather than the computer's.

2026-12-12, NV12 frames for the encoder made as they are first needed, and the first free one
reused, Windows 11, the same laptop (1920×1080 screen, Intel UHD with Quick Sync), release builds
of `main` and of the change, portable copies, Display Capture, preview at 5 fps, alternating:

| Check | Result |
|---|---|
| Whether the encoder still holds a frame when its slot is reused: a temporary build counting the references to the slot's texture, recording a moving screen for 30 s | Quick Sync: right after a frame is handed over its texture always has 2 references more (2209 of 2209 frames), so holding is seen; when a slot is reused it never has (0 of 1799 reuses, with `main`'s order and with the first free slot). The Windows software encoder holds none, even right after (it copies the frame). With the first free slot, 5 of the 12 slots were used |
| Private memory recording 1080p60 for 20 s, no audio, 3 runs each | `main` 261.0 / 261.2 / 262.2 MB, this change 237.0 / 236.5 / 236.3 MB |
| The same with the microphone and desktop audio | `main` 273.4 MB, this change 247.6 MB |
| CPU recording a moving screen, 15 s, 3 runs each (millions of cycles a second) | `main` 450 / 453 / 499, this change 454 / 462 / 487: the same within the noise |
| Size of `tinycorder.exe` | 1 KB more |
| Automated tests and clippy | 220 passed (five ignored) on Windows; clippy clean |

Not verified: NVIDIA and AMD hardware encoders (here the screen is on the Intel card, so its
encoder is used). The protection of the last four frames the encoder took is unchanged; before,
slots were also reused only after all twelve had been, which these encoders did not need.

2026-12-12, egui's textures (its font atlas) at most 4096 pixels wide, Windows 11, the same laptop
(Intel UHD, which allows 16384), release builds of `main` and of the change, portable copies,
Display Capture, preview at 5 fps, English, alternating:

| Check | Result |
|---|---|
| Private memory idle, 15 s after start, 3 runs each | `main` 93.6 / 93.2 / 93.5 MB, this change 92.3 / 92.0 / 92.3 MB; the memory our code allocates 4.2 against 2.7 MB |
| Japanese, 2 runs each (a temporary build with the same limit) | `main` 106.6 / 106.8 MB, the limit 105.8 / 105.4 MB |
| Screenshot of the whole window, `main` against this change | The same pixels except the CPU figure in the status bar (0.2 % against 0.0 %) |
| Size of `tinycorder.exe` | The same |
| Automated tests and clippy | 220 passed (five ignored) on Windows; clippy clean |

The preview is no longer asked wider than 4096 pixels (only reached with the window maximized on
a screen wider than 4K).

2026-12-12, the Chinese or Japanese system font mapped into memory instead of read into it, on
Windows, the same laptop, release builds of `main` and of the change, portable copies, Display
Capture, preview at 5 fps, alternating, 2 runs each; private memory idle, 15 s after start:

| Check | Result |
|---|---|
| Japanese (Yu Gothic) | `main` 106.2 / 106.5 MB, this change 93.6 / 93.5 MB |
| Simplified Chinese (Microsoft YaHei) | `main` 112.3 / 112.1 MB, this change 93.2 / 93.2 MB |
| Traditional Chinese (Microsoft JhengHei) | `main` 113.5 / 113.6 MB, this change 93.3 / 93.6 MB |
| English (no extra font), 1 run each | `main` 93.4 MB, this change 93.7 MB |
| Screenshot of the whole window in Japanese, `main` against this change | The same pixels except the CPU figure in the status bar |
| Size of `tinycorder.exe` | The same |
| Automated tests and clippy | 220 passed (five ignored) on Windows; clippy clean |

Not changed: Linux and macOS still read the font file into memory.

2026-12-12, MP4 files on Windows written by our own writer (the one macOS uses) instead of Media
Foundation's, Windows 11, the same laptop (1920×1080 screen, Intel UHD with Quick Sync), release
builds of `main` and of the change, portable copies, Display Capture, preview at 5 fps, a moving
screen where noted:

| Check | Result |
|---|---|
| Private memory with a 2-minute replay buffer and a moving screen, four replays saved 10 s apart (the first after 130 s) | `main` 276.5 MB before the first save, then 361.1 / 372.1 / 371.4 / 371.7 MB after each, up to 381 to 392 MB while saving; this change 276.1 MB, then 277.0 / 278.4 / 278.6 / 279.2 MB, at most 279.2 MB while saving. Both back to 64 to 66 MB once the replay buffer is turned off |
| Where `main`'s memory goes: a temporary build saving the replay's bytes to a file without Media Foundation, and Media Foundation's writer alone in a test, with no encoder running | Without Media Foundation nothing is kept (276.0 to 279.3 MB over four saves); the writer alone keeps 4 to 11 MB, with the software or the Quick Sync encoder's stream. The memory is kept only while the encoder runs meanwhile, in blocks of 8 MB |
| Private memory recording 1080p60 for 20 s, no audio, 3 runs each, alternating | `main` 270.8 / 270.6 / 270.5 MB, this change 268.9 / 267.4 / 268.8 MB; files 7.6 to 7.9 MB both |
| CPU recording a moving screen, 15 s, 3 runs each (millions of cycles a second) | `main` 473 / 504 / 472, this change 507 / 475 / 464: the same within the noise |
| A recording of 12 s and a replay of 20 s with desktop audio (a tone playing) and a moving screen, Quick Sync, decoded by Media Foundation | Recording: 723 frames over 12.03 s and 11.95 s of sound; replay: 1247 frames over 20.77 s and 20.69 s of sound; no errors, no frame out of order. Explorer shows their length and size |
| Tinycorder killed 9 s into a recording, then started again | The file was repaired at the start into a regular MP4 (no fragments left), which decodes to 510 frames over 8.48 s and 8.43 s of sound |
| `--selftest 6 test.mp4 replay` | 257 frames encoded, 257 in `test.mp4` and 256 in `test-replay.mp4`, each with its sound, decoded without errors |
| Size of `tinycorder.exe` | 22 KB more |
| Automated tests and clippy | 229 passed (five ignored) on Windows; clippy clean |

Not verified: NVIDIA and AMD hardware encoders (their output goes through the same conversion,
and the encoder is now also asked for no B-frames, which low latency already meant), and players
other than Windows' own (Media Foundation and Explorer).

2026-12-12, the canvas converted to NV12 by two pixel shaders instead of the video processor when
the recording is the screen's size, Windows 11, the same laptop (Intel UHD, Quick Sync), release
builds of `main` (before the MP4 writer above) and of the change, portable copies, Display
Capture 1920×1080 at 60 fps, High quality, preview at 5 fps, alternating:

| Check | Result |
|---|---|
| Private memory after 20 s recording with the hotkey, 5 runs of `main`, 5 of this change | `main` 242.2 / 247.1 / 244.3 / 244.8 / 248.1 MB, this change 210.3 / 208.3 / 212.6 / 208.3 / 212.6 MB |
| Private memory after 30 s with the 2-minute replay buffer on, 4 runs each | `main` 255.2 / 255.8 / 255.0 / 258.5 MB, this change 219.5 / 220.1 / 222.9 / 219.5 MB |
| GPU engines of the process (`GPU Engine` running time), 15 s recording a window changing colour every 30 ms, 3 runs each | `main` 3D 4.1 / 3.7 / 4.2 % and video processing 5.1 / 5.0 / 5.9 %; this change 3D 5.7 / 5.7 / 5.6 % and no video processing. The encoder's engine 20–25 % in both |
| CPU of the process, the same runs, millions of cycles a second | `main` 500.2 / 423.8 / 432.2, this change 432.9 / 429.1 / 457.3, the same within the noise |
| A still screen of text, stripes and red and blue blocks recorded 6 s by each, frame 120 of each file decoded with Media Foundation and compared | Luma the same in every pixel; chroma at most 3 apart (mean 0.006); zoomed crops of the text and of a red edge look the same |
| A 6 s recording and a 20 s replay saved with this change, every frame decoded with Media Foundation | 592 and 1194 frames, 1920×1080, none out of order, no errors |
| Unit tests | The shaders' output read back equals a Rust reference to the byte on the software device (WARP) and on the graphics card; against the video processor, on random pixels, every value at most 1 apart; the built-in shader bytes are checked against the source compiled again |
| Size of `tinycorder.exe` | 8,390,656 bytes (`main`: 8,381,952) |
| Automated tests and clippy | 237 passed (five ignored) on Windows; clippy clean |

Chroma is taken as Intel's video processor takes it (the left column of each pair, the two rows
averaged), so that the picture stays the same; averaging three columns was
tried and left out, as it darkened the 2 pixels next to a sharp colour edge. Not verified: NVIDIA
and AMD cards (their video processor may have taken chroma differently; the shaders are the same
on any card, checked by reading back a small picture once when a recording starts), and recordings
scaled to another size, which still use the video processor.

2026-12-14, release 0.9.11, Windows 11 (the release build of that branch), same PC as release 0.9.10,
encoding on its Intel GPU (Quick Sync), portable copies of 0.9.11 and of the published 0.9.10,
alternating:

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 4 runs each alternating with 0.9.10 | Quick Sync, 0 lagged in every run; 0.9.10 377, 443, 442 and 443 frames encoded, 0.9.11 444, 444, 445 and 444. An earlier series of 0.9.11 alone gave 378, 443 and 444: the first run of a series gives fewer frames with either version. Both encode fewer than on 2026-12-12 (471), the same for both |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 329 frames, 0 lagged; replay saved; 28 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Window open, preview on (5 fps), desktop audio and microphone off, 15 s each, 3 runs each; CPU cycles of the process, millions a second | On a still screen: 0.9.10 43.6 / 42.4 / 42.7, 0.9.11 31.3 / 31.6 / 35.0, about a quarter less; 88–89 MB private for 0.9.10, 77 MB for 0.9.11. Above a window changing colour every 15 ms: 0.9.10 119.0 / 106.4 / 124.4, 0.9.11 79.4 / 86.2 / 91.0, about a quarter less; 96 MB private for 0.9.10, 84 MB for 0.9.11 |
| The same, recording 1080p60 above that window | 0.9.10 691.2 / 583.4 / 593.2, 0.9.11 529.5 / 524.9 / 600.7, about a tenth less but within the noise. Private memory read about 3 s after the recording stopped (the script read it late, found later that day): 173–178 MB for 0.9.10, 108–111 MB for 0.9.11; while recording it is about 250 MB and 180 MB (measured again below). Each run left an MP4 of 3.9 to 4.0 MB |
| The same with *Enable Preview* unticked | Still screen: 0.9.10 26.3 / 28.2 / 28.2, 0.9.11 27.3 / 24.1 / 28.6. Changing window: 0.9.10 29.7 / 26.5 / 29.0, 0.9.11 28.5 / 27.9 / 26.3, the same. 77 MB private for 0.9.10, 64 MB for 0.9.11 |
| Still screen with desktop audio on, preview on, 3 runs each | 0.9.10 60.0 / 52.1 / 58.1, 0.9.11 48.7 / 55.0 / 42.6; 89 MB private for 0.9.10, 78 MB for 0.9.11 (README ~80 MB). Both used less CPU than 0.9.10 did on 2026-12-12 (140 to 202), with no sound playing this time; the README's ~0.3 % is kept |
| Recording 1080p60 with desktop audio on above the changing window, 3 runs each | 0.9.10 614.9 / 729.7 / 772.6, 0.9.11 614.0 / 650.4 / 548.3 (1.1 to 1.4 % of 16 threads by process time; README ~1.5 %); private memory read after the recording stopped, as above: 176–179 MB for 0.9.10, 108–109 MB for 0.9.11. Each run left an MP4 of 4.3 to 4.5 MB |
| Flatpak in CI, `flatpak info --show-size` | 14,090,752 bytes installed, 13.4 MB (0.9.10: 14,063,104) |
| Executable | 8,416,256 bytes (0.9.10 as published: 8,357,376) |
| Automated tests and clippy | 239 passed (five ignored) on Windows; clippy clean |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, a second
screen or other display scales, Linux outside CI (the Flatpak is built and validated there),
macOS outside CI (the install script is run twice in CI on a macOS runner; the app itself was
tested by a contributor on macOS 27), a hand test of this build by the owner, and *Update now* from
0.9.10 to 0.9.11 (only possible once 0.9.11 is published).

2026-12-14, the published Tinycorder 0.9.11 portable zip with default settings on Windows 11, the
same laptop, for the README and the website: private memory at the end and CPU time over 15 s, 3 runs
each, in % of one core.

| Check | Tinycorder 0.9.11 |
|---|---|
| Idle with the preview, still screen | 1.35 / 1.56 / 3.23 %, 78 MB |
| Idle with the preview, a window changing colour every 15 ms | 3.02 / 2.81 / 3.65 %, 89 MB |
| Recording 1080p60 above the changing window | 19.58 / 19.48 / 17.60 %, 198 MB; MP4 5.4–5.5 MB |
| Download | MSI 3,502,080 bytes |
| On disk | 8,738,126 bytes (what the MSI installs: the exe and two licence files) |

Tinycorder's memory while recording, sampled every 2 s from 2 s to 28 s into a recording: 191, then
180 MB to the end without its window set on top; 197–198 MB with it set on top above the changing window
(the preview drawn). The published 0.9.10 and 0.9.11 portable copies, the same settings, recording
above the changing window, 2 runs each alternating, without the window set on top: 0.9.10 249.9 /
250.7 MB, 0.9.11 178.4 / 178.7 MB. The 0.9.11 release rows above read it after the recording
stopped.

2026-12-18, 120 fps, Windows 11, the same laptop (screen 1920×1080 at 144 Hz on the Intel UHD
Graphics), release builds, 8 s self-tests with `fps=120` and `fps=60` alternating, 2 runs each,
Quick Sync. With the encoder's low latency mode on, as at 60, Quick Sync took only about 68 frames a
second: 223 of 503 frames were dropped as lagged, all of them in the queue waiting for the encoder,
and the file came out at 67.6 fps on average. Asking the encoder for speed over quality changed
little (69.3 fps); with low latency off, no frame was dropped. Low latency is now off above 60 fps
only:

| Check | 120 fps | 60 fps |
|---|---|---|
| Still screen: frames in the file, lagged | 884 in 7.37 s, 120.0 fps; 0 lagged | 440 in 7.33 s, 60.0 fps; 0 lagged |
| A window changing colour every 30 ms over the screen | 881 in 7.34 s, 120.0 fps; 0 lagged; MP4 832 KB | 441 in 7.35 s, 60.0 fps; 0 lagged; MP4 771 KB |
| CPU time of the whole self-test (start-up included), still / changing | 1.20, 2.11 s / 1.69, 2.11 s | 1.14, 1.36 s / 1.22, 1.61 s |
| Peak memory | 153–157 MB | 137–141 MB |
| Slices in the 120 fps file | I and P only (a keyframe every 2 s), no B slices, no reordering | |
| Executable | 8,409,088 bytes (`main`: 8,408,064) | |
| Automated tests and clippy | 243 passed (five ignored) on Windows; clippy clean | |

Not verified: NVIDIA and AMD encoders at 120 fps (the screen is on the Intel GPU, so its encoder is
the one used here), a screen faster than 60 Hz on Linux or macOS, and a 4K or 3440×1440 recording
at 120 fps, which is recorded at 60 by `config::fitting_fps`.

2026-12-19, release 0.9.12, Windows 11 (the release build of that branch), same PC as release 0.9.11,
encoding on its Intel GPU (Quick Sync), portable copies of 0.9.12 and of the published 0.9.11,
alternating, nothing else running (the Linux virtual machine shut down first), with #313
merged:

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 3 runs each alternating with 0.9.11 | Quick Sync, 0 lagged in every run; 0.9.11 464, 442 and 442 frames encoded, 0.9.12 443, 443 and 440. A series before #313 was merged gave 0.9.11 376, 443, 442 and 0.9.12 443, 442, 442 (the first run of a series gives fewer frames with either version) |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam`, 5 runs of 0.9.12 and 2 of 0.9.11 | 1280×720, 262 to 330 frames, 0 lagged; replay saved; a 1920×1080 screenshot; 22 to 28 preview pictures, the last 640×360, the same as 0.9.11 (28), except once 1 picture in the first run of a series. `preview` alone, 3 runs: 0.9.12 21 and 27, 0.9.11 27 |
| Window open, preview on (5 fps), desktop audio and microphone off, 15 s each, 3 runs each; CPU cycles of the process, millions a second | On a still screen: 0.9.11 29.9 / 50.4 / 55.5, 0.9.12 31.5 / 53.8 / 52.8, the same; 77–84 MB private for both. Above a window changing colour every 15 ms: 0.9.11 93.6 / 87.6 / 85.8, 0.9.12 95.0 / 87.5 / 93.1, the same; 84 MB private for both |
| The same, recording 1080p60 above that window | 0.9.11 521.4 / 518.2 / 496.1, 0.9.12 504.1 / 507.7 / 499.6, the same; private memory read about 3 s after the recording stopped, as for 0.9.11: 131–137 MB for both. Each run left an MP4 of 3.9 to 4.0 MB |
| Still screen with desktop audio on, preview on, 3 runs each | 0.9.11 72.9 / 71.4 / 72.0, 0.9.12 68.3 / 66.8 / 66.8, the same; 85 MB private for both (README ~80 MB) |
| Recording 1080p60 with desktop audio on above the changing window, 3 runs each | 0.9.11 516.6 / 525.5 / 531.6, 0.9.12 540.7 / 538.1 / 538.4, the same within the noise (1.0 to 1.3 % of 16 threads by process time; README ~1.5 %); 132–136 MB private for 0.9.11, 133–134 MB for 0.9.12, read after the recording stopped. Each run left an MP4 of 4.4 MB |
| Flatpak in CI, `flatpak info --show-size` | 13,388,800 bytes installed, 12.8 MB (0.9.11: 14,090,752; ashpd went back to 0.13 and zbus 5) |
| Flatpak of this branch (built before #313, which changes only Windows) in the Linux Mint 22.3 Cinnamon virtual machine (xdg-dbus-proxy 0.1.5) | Installs and starts; no "D-Bus handshake failed" or "Invalid message header" in its output; desktop audio in the mixer; the status bar says the desktop does not offer screen sharing to apps |
| Executable | 8,433,152 bytes (0.9.11 as published: 8,418,304) |
| Automated tests and clippy | 247 passed (five ignored) on Windows; clippy clean |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, a second
screen or other display scales, Linux outside CI and the Mint virtual machine (the Flatpak is built
and validated in CI; the D-Bus fix was tested in the virtual machine, not by the reporter), macOS
outside CI, a hand test of this build by the owner, and *Update now* from 0.9.11 to 0.9.12 (only
possible once 0.9.12 is published).

2026-12-19, release 0.9.13, Windows 11 (the release build of that branch), same PC as release 0.9.12,
encoding on its Intel GPU (Quick Sync), portable copies of 0.9.13 and of the published 0.9.12,
alternating, nothing else running:

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 3 runs each alternating with 0.9.12 | Quick Sync, 0 lagged in every run; 0.9.12 375, 440 and 441 frames encoded, 0.9.13 440, 441 and 440 (the first run of a series gives fewer frames, as before) |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 327 frames, 0 lagged; replay saved; 27 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Window open, preview on (5 fps), desktop audio and microphone off, 15 s each, 3 runs each; CPU cycles of the process, millions a second | On a still screen: 0.9.12 77.6 / 43.0 / 42.6, 0.9.13 76.7 / 42.6 / 45.1, the same; 82–87 MB private for both. Above a window changing colour every 15 ms: 0.9.12 66.4 / 70.0 / 67.5, 0.9.13 68.0 / 70.2 / 69.1, the same; 88–89 MB private for both |
| The same, recording 1080p60 above that window | 0.9.12 439.1 / 419.6 / 412.2, 0.9.13 415.7 / 412.4 / 422.3, the same; private memory read about 3 s after the recording stopped: 131–132 MB for 0.9.12, 130–135 MB for 0.9.13. Each run left an MP4 of 4.0 to 4.1 MB, 18.8 s |
| Still screen with desktop audio on, preview on, 3 runs each | 0.9.12 52.0 / 50.2 / 50.0, 0.9.13 51.9 / 51.6 / 51.5, the same; 87–90 MB private for both (README ~80 MB) |
| Recording 1080p60 with desktop audio on above the changing window, 3 runs each | 0.9.12 437.7 / 445.7 / 465.9, 0.9.13 461.8 / 441.9 / 461.0, the same by cycles; by process time, which Windows counts in 15.6 ms steps, 0.8 to 0.9 % of 16 threads for 0.9.12 and 1.1 to 1.2 % for 0.9.13 (README ~1.5 %); 132–136 MB private for both, read after the recording stopped. Each run left an MP4 of 4.5 MB with 190 kb/s stereo audio |
| Executable | 8,478,208 bytes (0.9.12 as published: 8,435,200) |
| Automated tests and clippy | 253 passed (five ignored) on Windows; clippy clean |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, a second
screen or other display scales, Linux outside CI and the Mint virtual machine (X11 capture was
tested there with the Flatpak of its pull request), macOS outside CI, a hand test of this build by
the owner, and *Update now* from 0.9.12 to 0.9.13 (only possible once 0.9.13 is published).

2026-12-22, Window Capture's pictures a second, Windows 11 (build 26300), the same laptop (screen
1920×1080 at 144 Hz on the Intel UHD Graphics), release builds, 4 s self-tests with `window=` of a
1280×720 window that draws a new picture at every refresh (144.4 a second), `main` and the change in
turn:

| Recorded at | `main`: captured / encoded, a second | With the change |
|---|---|---|
| 60 fps | 110 / 136 frames: 48.5 different ones a second | 244 / 202: 72 a second, one for every frame recorded |
| 120 fps | 245 / 405: 72 a second | 477 / 396: 144 a second |
| 30 fps | 99 / 102: 29 a second | 123 / 101: 36 a second |
| CPU time of the whole self-test, at 60 / 120 / 30 fps | 0.45 / 0.75 / 0.45 s | 0.69 / 0.78 / 0.67 s |

Not verified: other refresh rates on a real screen (75, 165, 240 Hz; computed only).

2026-12-22, the slots of the frames handed to the encoder, Windows 11 (build 26300), the same
laptop, a temporary build that counts the references to a slot's texture when it is used again,
over a window that draws at every refresh: 5 s self-tests at 60 and at 120 fps (low latency off),
Quick Sync: 0 of 189 and 0 of 424 slots were still held by the encoder, so 4 frames kept out of
reuse are enough at 120 fps too. Not verified: with a game loading the graphics card, and NVIDIA
and AMD encoders.

2026-12-22, the smallest sizes H.264 encoders take, Windows 11 (build 26300), the same laptop, at
60 fps: Windows' software encoder refuses any side of 32 pixels or less and takes 34; Quick Sync
(Intel UHD Graphics) refuses 16×16, 300×16 and 16×300, and takes 300×30, 32×32 and larger. The
widest Quick Sync takes is 4096 pixels: a 5120×1440 or 5120×2880 recording is encoded by the
software encoder, at 64 and 35 fps at most on this i7-13620H (debug build).

2026-12-23, release 1.0.0, Windows 11 (the release build of that branch), same PC as release 0.9.13,
encoding on its Intel GPU (Quick Sync), portable copies of 1.0.0 and of the published 0.9.13,
alternating:

| Step | Result |
|---|---|
| Self-test 8 s 1080p60, 3 runs each alternating with 0.9.13 | Quick Sync, 0 lagged in every run; 0.9.13 374, 441 and 441 frames encoded, 1.0.0 440, 442 and 442 (the first run of a series gives fewer frames, as before) |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 331 frames, 0 lagged; replay saved; 10 preview pictures of a still screen, the last 640×360; a 1920×1080 screenshot |
| Still screen, preview on (5 fps), desktop audio and microphone off, 12 s each, 3 runs each; CPU cycles of the process, millions a second | 0.9.13 28.8 / 30.3 / 30.9, 1.0.0 29.1 / 34.4 / 29.5, the same; 76–77 MB private for both |
| The same with desktop audio on | 0.9.13 41.7 / 45.3 / 43.2, 1.0.0 44.0 / 43.9 / 44.3, the same; 78 MB private for both (README ~80 MB) |
| Recording 1080p60 above a window changing colour every 15 ms, 3 runs each | 0.9.13 543.7 / 517.1 / 506.5, 1.0.0 530.1 / 498.2 / 491.2, the same; private memory about 3 s after the recording stopped: 132–136 MB for 0.9.13, 134–137 MB for 1.0.0. Each run left an MP4 of 3.1 to 3.3 MB, 15.8 to 15.9 s |
| The same with desktop audio on | 0.9.13 516.4 / 522.3 / 525.1, 1.0.0 551.8 / 531.3 / 520.8, 2.6 % more on average, less than runs of one version differ; by process time 1.0 to 1.1 % of 16 threads for 0.9.13 and 0.9 to 1.7 % for 1.0.0 (README ~1.5 %); 132–134 MB private for 0.9.13, 131–139 MB for 1.0.0. Each run left an MP4 of 3.6 to 3.7 MB with 190 kb/s stereo audio |
| Executable | 8,604,160 bytes (0.9.13 as published: 8,480,256) |
| Automated tests and clippy | 296 passed (six ignored) on Windows; clippy clean |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, a second
screen or other display scales, Linux outside CI and the Mint virtual machine (X11 capture was
tested there with the Flatpak of a pull request shortly before), macOS outside CI, a hand test of
this build by the owner, and *Update now* from 0.9.13 to 1.0.0 (only possible once 1.0.0 is
published).

2026-12-23, release 1.1.0, Windows 11 (the release build of that branch), same PC as release 1.0.0,
encoding on its Intel GPU (Quick Sync), portable copies of 1.1.0 and of the published 1.0.0,
alternating:

| Step | Result |
|---|---|
| Self-test 6 s 1080p60, 2 runs each alternating with 1.0.0 | Quick Sync, 0 lagged in every run; 1.0.0 256 and 320 frames encoded, 1.1.0 323 and 323 (the first run of a series gives fewer frames, as before) |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 327 frames, 0 lagged; replay saved; 27 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Still screen, preview on (5 fps), desktop audio on, 8 s each, 2 runs each; CPU cycles of the process, millions a second | 1.0.0 42.9 / 44.3, 1.1.0 43.7 / 43.2, the same; 79–80 MB private for 1.0.0, 83–84 MB for 1.1.0 (README ~80 MB) |
| Recording 1080p60 with desktop audio above a window changing colour every 15 ms, 8 s each, 2 runs each | 1.0.0 605.6 / 542.1, 1.1.0 619.2 / 547.7, 1.7 % more on average, less than runs of one version differ; private memory 132 MB for 1.0.0, 131–136 MB for 1.1.0 |
| Everything changed since 1.0.0 read again, and the arithmetic of the vertical region tried with 300,000 random sources, clicks and drags | One fault, fixed before this release: the size Settings says did not count the separate audio tracks. No vertical region left its source or its shape, except in sources less than 100 pixels high |
| Executable | 8,670,720 bytes (1.0.0 as published: 8,606,208) |
| Automated tests and clippy | 305 passed (six ignored) on Windows; clippy clean for the three systems |

Not verified for this release: Windows 10, a 60 Hz screen and other graphics cards, a second
screen or other display scales, Linux and macOS outside CI, screenshots copied to the clipboard on
X11 and macOS, and *Update now* from 1.0.0 to 1.1.0 (only possible once 1.1.0 is published).

2026-12-24, release 1.2.0, Windows 11 (the release build of that branch), same PC as release 1.1.0,
encoding on its Intel GPU (Quick Sync), portable copies of 1.2.0 and of the published 1.1.0,
alternating:

| Step | Result |
|---|---|
| Self-test 6 s 1080p60, 2 runs each alternating with 1.1.0 | Quick Sync, 0 lagged in every run; 1.1.0 255 and 320 frames encoded, 1.2.0 324 and 324 (the first run of a series gives fewer frames, as before) |
| Self-test 6 s with pause, 720p, `replay`, `preview`, `shot` and `webcam` | 1280×720, 330 frames, 0 lagged; replay saved; 28 preview pictures, the last 640×360; a 1920×1080 screenshot |
| Still screen, preview on (5 fps), desktop audio on, 8 s each, 2 runs each; CPU cycles of the process, millions a second | 1.1.0 41.4 / 41.8, 1.2.0 41.1 / 42.4, the same; 83 MB private for 1.1.0, 83–85 MB for 1.2.0 (README ~80 MB) |
| Recording 1080p60 with desktop audio above a window changing colour every 15 ms, 8 s each, 2 runs each | 1.1.0 517.6 / 496.7, 1.2.0 497.4 / 488.2, the same; private memory 137 MB for 1.1.0, 140 MB for 1.2.0. Each run left an MP4 of 2.6 to 2.7 MB with 190 kb/s stereo audio |
| Everything changed since 1.1.0 read again | One fault, in the new way of feeding Quick Sync and fixed before this release: at a few fps a saved replay lost its end |
| Executable | 8,677,888 bytes (1.1.0 as published: 8,672,256) |
| Automated tests and clippy | 307 passed (seven ignored) on Windows; clippy clean for the three systems |

Not verified for this release: Windows 10 (the Window Capture fix was only tried with refusals made up
in a test), older Intel graphics cards and other makers', a real game, a 60 Hz screen, a second
screen or other display scales, Linux and macOS outside CI, and `flatpak update` from the published
repository (it was tried from a local one; the real one exists once 1.2.0 is published).

2026-12-24, the pointer while a window is dragged, Windows 11, 1920×1080 at 144 Hz, Intel UHD
Graphics (Quick Sync). A window with a full title bar was dragged by a program, with the mouse
button held and up to 15 pixels every 12 ms, while the screen was captured. During a drag Windows
draws the pointer into the duplicated picture and says that there is no separate one:

| Step | Result |
|---|---|
| Before, *Capture Cursor* on, picture taken during the drag | Two pointers a few pixels apart: the one Windows drew and the one Tinycorder drew |
| Now, *Capture Cursor* off, 9 pictures during the drag and one after it | No pointer in any, and the window whole in all of them. The first of them came about 50 ms after the button was pressed |
| Every picture of 12 drags at 120 fps, *Capture Cursor* off, looked at for the pointer's dark pixels | None of 793 had it, before, during or after a drag |
| The same in 75 drags, *Capture Cursor* on | One pointer in 5,847 of 5,851, and none in 4 just after the button was released, where nothing tells whether Windows had drawn it. Since then it is drawn there too, over itself or at most a movement of the mouse away: seen in the automated test, not measured again |
| Self-test 7 s at 60 fps with the window dragged in circles for 5 s | 340 pictures captured with the pointer off, 341 with it on; 0 lagged |
| The same at 120 fps | 657 with it off, 0 lagged; 659 with it on before this change |
| Copying the pointer's surroundings again with GDI instead | Not used: about one picture in five had that part of the window some pixels away from the rest. A GDI copy of the whole screen took 18 ms |

Not verified: Windows 10 (where Windows shows its yellow border around the screen during the drag),
HDR, a second screen and other graphics cards.

2026-12-24, release 1.3.0, Windows 11 (the release build of that branch), same PC as release 1.2.0,
encoding on its Intel GPU (Quick Sync), against the published 1.2.0:

| Step | Result |
|---|---|
| Self-test 6 s 1080p60, 2 runs each alternating with 1.2.0 | Quick Sync, 0 lagged in every run; 1.2.0 257 and 322 frames encoded, 1.3.0 322 and 319 (the first run of a series gives fewer frames, as before) |
| Self-test 6 s with pause, 720p, `replay`, `preview` and `shot` | 327 frames, 0 lagged; replay saved; 27 preview pictures, the last 640×360; a screenshot |
| Everything changed since 1.2.0 read again | Two faults, both of the new name and fixed before this release: the macOS install script looked for the source under a folder name it does not have, and the settings of Obs Lite were not brought if another program held their file at the first start |
| Executable | 8,112,128 bytes (1.2.0 as published: 8,679,936) |
| Automated tests and clippy | 312 passed (seven ignored) on Windows; clippy clean for the three systems |

Not verified for this release: Windows 10, other graphics cards, a second screen or other display
scales, Linux and macOS outside CI, *Update now* from 1.2.0 and `flatpak update` from the published
repository (both only possible once 1.3.0 is published; the installer and a test repository were
checked, see above).
