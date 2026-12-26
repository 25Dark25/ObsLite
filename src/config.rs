//! Persistent user settings stored as JSON in %APPDATA%\tinycorder\settings.json, or in a
//! settings.json next to the executable when there is one (a portable copy).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::camera::CameraConfig;
use crate::i18n::{Language, tr};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Quality {
    /// Shown as Low. An older version reads it as the default, Medium.
    Smaller,
    Low,
    /// Added after the first three: an older Tinycorder reads it as the default, Medium.
    LowMedium,
    Medium,
    MediumHigh,
    High,
}

impl Quality {
    pub const ALL: [Self; 6] = [Self::Smaller, Self::Low, Self::LowMedium, Self::Medium, Self::MediumHigh, Self::High];

    pub fn label(self) -> &'static str {
        match self {
            Self::Smaller => tr!("Baja", "Low"),
            Self::Low => tr!("Estándar", "Standard"),
            Self::LowMedium => tr!("Buena", "Good"),
            Self::Medium => tr!("Alta", "High"),
            Self::MediumHigh => tr!("Muy alta", "Very High"),
            Self::High => tr!("Indistinguible", "Indistinguishable"),
        }
    }

    /// Bitrate scaled from a 1080p60 reference by pixel rate.
    pub fn bitrate(self, width: u32, height: u32, fps: u32) -> u32 {
        let reference = match self {
            Self::Smaller => 3_000_000.0,
            Self::Low => 6_000_000.0,
            Self::LowMedium => 9_000_000.0,
            Self::Medium => 12_000_000.0,
            Self::MediumHigh => 18_000_000.0,
            Self::High => 24_000_000.0,
        };
        let pixel_rate = width as f64 * height as f64 * fps as f64 / (1920.0 * 1080.0 * 60.0);
        (reference * pixel_rate).clamp(1_500_000.0, 80_000_000.0) as u32
    }
}

/// The widest a stretched frame goes, in pixels: a wider frame fails to start recording.
/// 3840x2160 at 60 fps is 1,944,000 macroblocks a second, within the 2,073,600 of H.264
/// level 5.2.
const MAX_FRAME_WIDTH: u32 = 3840;

/// The most macroblocks H.264 level 5.1/5.2 allows in a frame.
const MAX_MACROBLOCKS: u32 = 36864;

/// The most macroblocks a second H.264 level 5.2 allows.
const MAX_MACROBLOCKS_PER_SECOND: u64 = 2_073_600;

/// The frame rate an `output`-sized recording gets: the one asked for, or 60 when more than
/// 60 would go over what H.264 level 5.2 takes (4K at 120). Hardware encoders can refuse a
/// larger level, and the software one is then used. Up to 60 nothing changes.
pub fn fitting_fps(fps: u32, (width, height): (u32, u32)) -> u32 {
    let per_frame = u64::from(width.div_ceil(16)) * u64::from(height.div_ceil(16));
    if fps <= 60 || per_frame * u64::from(fps) <= MAX_MACROBLOCKS_PER_SECOND { fps } else { 60 }
}

/// The tallest a 16:9 frame goes while staying within that: 3840x2160 is 32400
/// macroblocks, and the Microsoft software encoder and some AMD encoders stop at
/// 4096x2304, so 3840x2160 stays under both.
const MAX_16_BY_9_HEIGHT: u32 = 2160;

// The frame is within the macroblock budget, and 16:9 at its height is exactly its
// width, which is what canvas_size relies on.
const _: () = assert!((MAX_FRAME_WIDTH / 16) * (MAX_16_BY_9_HEIGHT / 16) <= MAX_MACROBLOCKS);
const _: () = assert!(MAX_16_BY_9_HEIGHT * 16 / 9 == MAX_FRAME_WIDTH);

/// The width of the 16:9 frame at `height`, even.
fn sixteen_nine_width_uncapped(height: u32) -> u32 {
    ((height as u64 * 16 / 9 + 1) as u32) & !1
}

/// The width of the 16:9 frame at `height`, even, and no wider than H.264 takes.
fn sixteen_nine_width(height: u32) -> u32 {
    sixteen_nine_width_uncapped(height).min(MAX_FRAME_WIDTH)
}

/// The frame a source is recorded on: its own size, or, with Stretch to 16:9 on, the 16:9
/// frame at the source height, so any source narrower than 16:9 fills the frame, whatever
/// its resolution. A source already 16:9 or wider is recorded as it is. Even sides, as
/// H.264 needs. A tall source would make the 16:9 frame exceed the macroblock budget, so
/// it is scaled down proportionally to the tallest 16:9 frame that fits, 3840x2160.
pub fn canvas_size(stretch: bool, source: (u32, u32)) -> (u32, u32) {
    let height = (source.1 & !1).max(2);
    if !stretch {
        return ((source.0 & !1).max(2), height);
    }
    let source_w = (source.0 & !1).max(2);
    // The 16:9 width at the source height, before the 3840 cap: a source wider than
    // 3840 but narrower than 16:9 (a 4096x2560 display) is still stretched.
    if sixteen_nine_width_uncapped(height) <= source_w {
        // Already 16:9 or wider: the frame is the source itself.
        return (source_w, height);
    }
    // The frame is the 16:9 widening. A tall source would make it exceed the macroblock
    // budget, so scale it down proportionally: the height to the tallest that fits, the
    // width following at 16:9.
    let height = height.min(MAX_16_BY_9_HEIGHT);
    (sixteen_nine_width(height), height)
}

/// Output height; the capture is only ever scaled down.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Resolution {
    Native,
    P1440,
    P1080,
    P720,
}

impl Resolution {
    pub const ALL: [Self; 4] = [Self::Native, Self::P1440, Self::P1080, Self::P720];

    pub fn label(self) -> &'static str {
        match self {
            Self::Native => tr!("Nativa", "Native"),
            Self::P1440 => "1440p",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
        }
    }

    /// Output size for a capture of `(w, h)`, keeping the aspect ratio and even dimensions.
    pub fn apply(self, (w, h): (u32, u32)) -> (u32, u32) {
        let target = match self {
            Self::Native => return (w & !1, h & !1),
            Self::P1440 => 1440,
            Self::P1080 => 1080,
            Self::P720 => 720,
        };
        if h <= target {
            return (w & !1, h & !1);
        }
        let scaled_w = (w as u64 * target as u64 / h as u64) as u32 & !1;
        // A narrow region would be left too narrow to encode: it keeps its size.
        if scaled_w < MIN_SIDE { (w & !1, h & !1) } else { (scaled_w, target) }
    }
}

/// A recording tinycorder may have stopped writing partway.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Unfinished {
    pub path: PathBuf,
    /// Its repair was started and did not end: tinycorder was killed meanwhile, or the file crashes it.
    #[serde(default)]
    pub tried: bool,
}

const MAX_UNFINISHED: usize = 20;

/// The narrowest and lowest picture recorded: Windows' own H.264 encoder takes none with a side of
/// 32 pixels or less, and Quick Sync none of 16. A region a little smaller is made this wide or high.
const MIN_SIDE: u32 = 34;

/// Part of the source to record, in source pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Region {
    /// Smaller regions are almost certainly a mis-click.
    const MIN: u32 = 16;

    /// The region clipped to a source of `(w, h)`, with the even dimensions H.264 needs;
    /// `None` if little or nothing of it is left.
    pub fn fit(self, (w, h): (u32, u32)) -> Option<Self> {
        let side = |at: u32, length: u32, whole: u32| {
            let length = length.min(whole.checked_sub(at)?) & !1;
            match length {
                0..Self::MIN => None,
                Self::MIN..MIN_SIDE if whole < MIN_SIDE => None,
                Self::MIN..MIN_SIDE => Some((at.min(whole - MIN_SIDE), MIN_SIDE)),
                _ => Some((at, length)),
            }
        };
        let ((x, width), (y, height)) = (side(self.x, self.width, w)?, side(self.y, self.height, h)?);
        Some(Self { x, y, width, height })
    }
}

/// Global hotkeys as text ("Ctrl+Alt+R"); `None` means unassigned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub record: Option<String>,
    pub pause: Option<String>,
    pub screenshot: Option<String>,
    pub mute_mic: Option<String>,
    /// Held down, the microphone is heard; while one is set, it is silent otherwise.
    pub push_to_talk: Option<String>,
    pub replay: Option<String>,
    pub save_replay: Option<String>,
    /// A second combination for any action ("+" in Settings). Left out of the file while there
    /// is none; versions before it ignore it. One that cannot be read (a hand edit, another
    /// version's shape) loses only the second combinations, not the first ones with it.
    #[serde(skip_serializing_if = "SecondHotkeys::is_empty", deserialize_with = "second_or_none")]
    pub second: SecondHotkeys,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            record: Some("Ctrl+Alt+R".into()),
            pause: Some("Ctrl+Alt+P".into()),
            screenshot: None,
            mute_mic: None,
            push_to_talk: None,
            replay: None,
            save_replay: None,
            second: SecondHotkeys::default(),
        }
    }
}

/// Each action's second combination; none by default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecondHotkeys {
    pub record: Option<String>,
    pub pause: Option<String>,
    pub screenshot: Option<String>,
    pub mute_mic: Option<String>,
    pub push_to_talk: Option<String>,
    pub replay: Option<String>,
    pub save_replay: Option<String>,
}

impl SecondHotkeys {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// How many actions have hotkeys.
pub const HOTKEY_ACTIONS: usize = 7;

/// Whether a second combination takes the place of a first one that was cleared. Not on Linux:
/// the desktop keeps each shortcut's key under its id, the second one's under its own, so moved
/// up it would be offered under the first one's id, which still has the key that was cleared.
pub const SECONDS_MOVE_UP: bool = !cfg!(target_os = "linux");

/// `second` as read, or none if it cannot be read.
fn second_or_none<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<SecondHotkeys, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl Hotkeys {
    /// Each action's first and second combination, in the order Settings lists them: Start / Stop
    /// Recording, Pause / Resume, the replay buffer, Save Replay, Screenshot, Mute and
    /// push-to-talk.
    pub fn slots(&self) -> [[&Option<String>; 2]; HOTKEY_ACTIONS] {
        let s = &self.second;
        [
            [&self.record, &s.record],
            [&self.pause, &s.pause],
            [&self.replay, &s.replay],
            [&self.save_replay, &s.save_replay],
            [&self.screenshot, &s.screenshot],
            [&self.mute_mic, &s.mute_mic],
            [&self.push_to_talk, &s.push_to_talk],
        ]
    }

    /// Moves each second combination whose first is unset into its place, so that an action
    /// never has only a second one: Settings does so as the first is cleared, but not while the
    /// second waits for a key, and a hand edit can do it too. Not on Linux (`SECONDS_MOVE_UP`).
    pub fn move_seconds_up(&mut self) {
        if !SECONDS_MOVE_UP {
            return;
        }
        for [first, second] in self.slots_mut() {
            if first.is_none() {
                *first = second.take();
            }
        }
    }

    pub fn slots_mut(&mut self) -> [[&mut Option<String>; 2]; HOTKEY_ACTIONS] {
        let s = &mut self.second;
        [
            [&mut self.record, &mut s.record],
            [&mut self.pause, &mut s.pause],
            [&mut self.replay, &mut s.replay],
            [&mut self.save_replay, &mut s.save_replay],
            [&mut self.screenshot, &mut s.screenshot],
            [&mut self.mute_mic, &mut s.mute_mic],
            [&mut self.push_to_talk, &mut s.push_to_talk],
        ]
    }
}

/// The volume sliders' top: 1 is 100 % (0 dB) and the gain is the square, so 2 is +12 dB.
pub const MAX_VOLUME: f32 = 2.0;

/// Where the main window was and how big when Tinycorder last closed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// Top-left corner of the window's frame on the desktop, in pixels. Only Windows places a
    /// window itself; on Linux the desktop does.
    pub position: Option<[i32; 2]>,
    /// The size inside the frame, in points, when neither maximized nor minimized.
    pub size: [f32; 2],
    pub maximized: bool,
}

/// The settings, saved as `settings.json`. Files written by older versions must keep loading,
/// so a key or an enum value is never renamed or removed (`#[serde(alias)]` if one must change),
/// and a field added to a saved struct without a default of its own (`Region`, `WindowPlace`,
/// `camera::Place`, `camera::SavedCamera`) is an `Option` or `#[serde(default)]`: otherwise
/// an older file loses the whole value.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `None` follows the Windows display language.
    pub language: Option<Language>,
    /// Keep the tinycorder window out of every capture, including its own preview.
    pub hide_from_capture: bool,
    /// Minimizing hides the window; the tray icon brings it back.
    pub minimize_to_tray: bool,
    /// Closing the window hides it to the tray instead of quitting; Exit in the tray's menu quits.
    pub close_to_tray: bool,
    /// A desktop notification when a recording, a replay or a screenshot has been saved, or failed.
    pub notifications: bool,
    /// A screenshot also goes to the clipboard (see `capture::can_copy_pictures`).
    pub copy_screenshots: bool,
    /// Show the capture in the preview; off, no preview pictures are made, as when minimized.
    pub preview: bool,
    /// Preview pictures a second: more is smoother and uses more CPU. Recordings are not affected.
    pub preview_fps: u32,
    /// Ask GitHub for a newer release at start-up.
    pub check_updates: bool,
    /// Release whose start-up dialog the user asked not to see again.
    pub skipped_version: Option<String>,
    pub output_dir: PathBuf,
    pub fps: u32,
    pub resolution: Resolution,
    /// Stretch a source narrower than 16:9 to the 16:9 frame at its height, so it fills the
    /// frame instead of leaving black bars at its sides. One global value: it stays on when
    /// the source changes.
    pub stretch_16_9: bool,
    pub quality: Quality,
    pub cursor: bool,
    pub system_audio: bool,
    pub system_volume: f32,
    pub system_muted: bool,
    pub mic: bool,
    pub mic_volume: f32,
    pub mic_muted: bool,
    /// RNNoise noise suppression on the microphone.
    pub mic_denoise: bool,
    /// Executable whose audio is captured on its own (Application Audio Capture).
    pub app_audio: Option<String>,
    pub app_volume: f32,
    pub app_muted: bool,
    /// Besides the mix, each audio source on its own track, for editing.
    pub separate_audio_tracks: bool,
    /// WASAPI endpoint IDs; `None` follows the Windows default device.
    pub system_device: Option<String>,
    pub mic_device: Option<String>,
    pub source_label: Option<String>,
    /// Record only this part of the source.
    pub region: Option<Region>,
    /// The region of `source_label` while that source is not there: another one is selected, which
    /// it does not belong to, but it is wanted again with its own.
    pub absent_region: Option<Region>,
    /// Webcam overlaid on the recording.
    pub camera: Option<CameraConfig>,
    pub hotkeys: Hotkeys,
    /// Seconds the replay buffer keeps.
    pub replay_seconds: u32,
    /// Saved when Tinycorder closes, so the window opens again where it was.
    pub window: Option<WindowPlace>,
    /// The recordings started and not known to be finished, the newest last: repaired at start-up in
    /// case tinycorder stopped while writing them.
    pub unfinished: Vec<Unfinished>,
    /// The one that Tinycorder up to 0.9.13 kept.
    #[serde(skip_serializing)]
    last_recording: Option<PathBuf>,
    /// `unfinished` as this tinycorder last read or wrote it (see `save_to`).
    #[serde(skip)]
    unfinished_on_disk: Vec<Unfinished>,
    /// Why the settings file could not be read or kept aside at start (locked by another
    /// program, access denied): these are the defaults, and saving them would replace it.
    #[serde(skip)]
    unreadable: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: None,
            hide_from_capture: true,
            minimize_to_tray: false,
            close_to_tray: false,
            notifications: false,
            copy_screenshots: true,
            preview: true,
            preview_fps: 5,
            check_updates: true,
            skipped_version: None,
            output_dir: dirs::video_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")),
            fps: 60,
            resolution: Resolution::Native,
            stretch_16_9: false,
            quality: Quality::Medium,
            cursor: true,
            system_audio: true,
            system_volume: 1.0,
            system_muted: false,
            mic: false,
            mic_volume: 1.0,
            mic_muted: false,
            mic_denoise: false,
            app_audio: None,
            app_volume: 1.0,
            app_muted: false,
            separate_audio_tracks: false,
            system_device: None,
            mic_device: None,
            source_label: None,
            region: None,
            absent_region: None,
            camera: None,
            hotkeys: Hotkeys::default(),
            replay_seconds: 20,
            window: None,
            unfinished: Vec::new(),
            last_recording: None,
            unfinished_on_disk: Vec::new(),
            unreadable: None,
        }
    }
}

/// Where the settings are, decided once at start: a `settings.json` next to tinycorder makes it
/// portable, its settings kept with it; otherwise the user's config folder.
pub fn path() -> Option<&'static Path> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        // Tests never touch the user's settings.
        if cfg!(test) {
            return Some(std::env::temp_dir().join(format!("tinycorder-test-{}", std::process::id())).join("settings.json"));
        }
        std::env::current_exe().ok().and_then(|exe| portable(&exe)).or_else(usual_path)
    })
    .as_deref()
}

/// The settings file in the user's config folder.
fn usual_path() -> Option<PathBuf> {
    let config = dirs::config_dir()?;
    let path = config.join("tinycorder").join("settings.json");
    bring_settings(&config.join(FORMER_NAME).join("settings.json"), &path);
    Some(path)
}

/// What the application was called up to 1.2.0: its settings folder had this name.
const FORMER_NAME: &str = "obs-lite";

/// Copies the settings at `former` to `path` the first time, when there are none there yet.
fn bring_settings(former: &Path, path: &Path) {
    if path.exists() {
        return;
    }
    // Held for a moment by another program (see `Config::load`), they would never be brought: the
    // defaults are saved as the new ones.
    for _ in 0..10 {
        match fs::read(former) {
            Ok(settings) if write_replacing(path, &settings).is_ok() => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            _ => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

/// The `settings.json` next to the executable `exe`, if there is one.
fn portable(exe: &Path) -> Option<PathBuf> {
    let path = exe.with_file_name("settings.json");
    path.is_file().then_some(path)
}

/// Where *Export Settings* first opens: the folder of a portable copy, where a `settings.json`
/// makes it keep its settings there. `None` for an installed copy and on Linux (the Flatpak's
/// folder is read-only), which leave it to the system.
pub fn export_folder() -> Option<PathBuf> {
    if cfg!(windows) && !crate::update::installed() {
        std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
    } else {
        None
    }
}

impl Config {
    /// Whether the camera is recorded by itself, in place of a screen or window. On Windows only
    /// so far.
    pub fn camera_only(&self) -> bool {
        cfg!(windows) && self.camera.as_ref().is_some_and(|c| c.only)
    }

    /// The region that is recorded: it is one of the screen or window, not of a camera recorded by
    /// itself.
    pub fn recorded_region(&self) -> Option<Region> {
        self.region.filter(|_| !self.camera_only())
    }

    /// Whether a source narrower than 16:9 is stretched; a camera recorded by itself is not.
    pub fn stretches(&self) -> bool {
        self.stretch_16_9 && !self.camera_only()
    }

    pub fn load() -> Self {
        let Some(path) = path() else { return Self::default() };
        let mut config = Self::load_from(path);
        // A sync tool or an antivirus may hold the file for a moment, at logon for example.
        for _ in 0..2 {
            if config.unreadable.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            config = Self::load_from(path);
        }
        config
    }

    /// Why the settings file could not be read or kept aside at start: the defaults are in
    /// use and are not saved over it.
    pub fn unreadable(&self) -> Option<&str> {
        self.unreadable.as_deref()
    }

    /// Writes the settings in use to `target`, for a backup or another copy of Tinycorder (as the
    /// `settings.json` next to a portable `tinycorder.exe`). A recording to repair stays with this
    /// copy, unless `target` is its own settings file.
    pub fn export_to(&mut self, target: &Path) -> std::io::Result<()> {
        self.export_with_settings(target, path())
    }

    fn export_with_settings(&mut self, target: &Path, settings: Option<&Path>) -> std::io::Result<()> {
        // A path alias (or a different spelling on Windows) may still reach the settings
        // in use. Exporting a recovery-free copy over that file would lose the repair path.
        if let Some(settings) = settings
            && (settings == target || matches!((fs::canonicalize(settings), fs::canonicalize(target)), (Ok(a), Ok(b)) if a == b))
        {
            return self.save_to(settings);
        }
        let json = serde_json::to_string_pretty(&Self { unfinished: Vec::new(), ..self.clone() }).map_err(std::io::Error::other)?;
        write_replacing(target, json.as_bytes())
    }

    fn load_from(path: &Path) -> Self {
        let read = fs::read(path).map(|bytes| String::from_utf8(bytes).ok().and_then(|s| Self::parse(&s)));
        let mut config = match read {
            Ok(Some(config)) => config.within_range(),
            // Not a settings file any more (a hand edit gone wrong, another encoding): kept aside
            // rather than replaced by the defaults at the next save.
            Ok(None) => match fs::rename(path, path.with_extension("json.bad")) {
                Ok(()) => Self::default(),
                // Without the backup, saving defaults would destroy the only copy.
                Err(e) => Self { unreadable: Some(e.to_string()), ..Self::default() },
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => Self { unreadable: Some(e.to_string()), ..Self::default() },
        };
        config.unfinished_on_disk = config.unfinished.clone();
        config
    }

    /// Settings edited by hand brought within limits: a replay buffer of a day would fill
    /// the memory, and a relative folder would put recordings wherever tinycorder was started from.
    fn within_range(mut self) -> Self {
        self.hotkeys.move_seconds_up();
        self.replay_seconds = self.replay_seconds.clamp(5, 600);
        self.fps = self.fps.clamp(1, 240);
        self.preview_fps = self.preview_fps.clamp(1, 30);
        for volume in [&mut self.system_volume, &mut self.mic_volume, &mut self.app_volume] {
            *volume = volume.clamp(0.0, MAX_VOLUME);
        }
        if !self.output_dir.is_absolute() {
            self.output_dir = Self::default().output_dir;
        }
        self
    }

    /// Editors such as Windows PowerShell save UTF-8 with a BOM, which serde_json rejects; and a
    /// setting that cannot be read (a value from a newer version, a hand edit of the wrong type)
    /// only loses itself. Otherwise the app would start with defaults and overwrite the file on
    /// exit, the recording to repair included.
    fn parse(json: &str) -> Option<Self> {
        let serde_json::Value::Object(fields) = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()? else { return None };
        let reads = |key: &String, value: &serde_json::Value| {
            let alone = serde_json::Map::from_iter([(key.clone(), value.clone())]);
            serde_json::from_value::<Self>(serde_json::Value::Object(alone)).is_ok()
        };
        let readable = fields.into_iter().filter(|(key, value)| reads(key, value));
        let mut config: Self = serde_json::from_value(serde_json::Value::Object(readable.collect())).ok()?;
        if let Some(path) = config.last_recording.take() {
            config.recording_started(path);
        }
        Some(config)
    }

    /// `path` is being recorded: repaired at the next start unless it is finished.
    pub fn recording_started(&mut self, path: PathBuf) {
        self.recording_finished(&path);
        self.unfinished.push(Unfinished { path, tried: false });
        // On drives that never come back, say.
        let excess = self.unfinished.len().saturating_sub(MAX_UNFINISHED);
        self.unfinished.drain(..excess);
    }

    /// `path` is a whole recording, or none to repair.
    pub fn recording_finished(&mut self, path: &Path) {
        self.unfinished.retain(|u| u.path != path);
    }

    /// Writes the settings; on failure the old file stays whole and a background save can retry.
    pub fn save(&mut self) -> std::io::Result<()> {
        let path = path().ok_or_else(|| std::io::Error::other("settings path unavailable"))?;
        self.save_to(path)
    }

    /// Another tinycorder may run with the same settings and have started or finished recordings
    /// since this one read them: only what this one changed in `unfinished` is changed there.
    fn save_to(&mut self, path: &Path) -> std::io::Result<()> {
        if let Some(e) = &self.unreadable {
            return Err(std::io::Error::other(e.clone()));
        }
        // Not readable or kept aside now: saving would lose its unknown recording to repair.
        let on_disk = Self::load_from(path);
        if let Some(e) = on_disk.unreadable {
            return Err(std::io::Error::other(e));
        }
        let find = |list: &[Unfinished], path: &Path| list.iter().find(|u| u.path == path).cloned();
        let mut unfinished = on_disk.unfinished;
        // Finished here.
        unfinished.retain(|u| find(&self.unfinished, &u.path).is_some() || find(&self.unfinished_on_disk, &u.path).is_none());
        // Started or tried here.
        for ours in self.unfinished.iter().filter(|u| find(&self.unfinished_on_disk, &u.path).as_ref() != Some(*u)) {
            match unfinished.iter_mut().find(|u| u.path == ours.path) {
                Some(theirs) => *theirs = ours.clone(),
                None => unfinished.push(ours.clone()),
            }
        }
        let ours = std::mem::replace(&mut self.unfinished, unfinished);
        let written = serde_json::to_string_pretty(self).map_err(std::io::Error::other).and_then(|json| write_replacing(path, json.as_bytes()));
        match written {
            Ok(()) => self.unfinished_on_disk = self.unfinished.clone(),
            // As it was, for the retry.
            Err(_) => self.unfinished = ours,
        }
        written
    }
}

/// Writes `path` through a new file next to it, so a crash or a full disk midway leaves the old
/// contents rather than a cut-short file (which would load as the defaults).
fn write_replacing(path: &Path, data: &[u8]) -> std::io::Result<()> {
    // Through a link (settings kept with dotfiles, say), the file it points to is the one
    // replaced: renaming over the link would leave a plain file in its place.
    let linked = fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
    let target = linked.then(|| fs::canonicalize(path).ok()).flatten();
    let path = target.as_deref().unwrap_or(path);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let new = new_file(path);
    let written = File::create(&new).and_then(|mut f| f.write_all(data).and_then(|()| crate::mp4::Storage::sync(&mut f)));
    match written.and_then(|()| fs::rename(&new, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&new);
            Err(e)
        }
    }
}

/// The new file `write_replacing` writes first: one per process, as another tinycorder saving at the
/// same moment would otherwise write into the same one and leave a mix of both.
fn new_file(path: &Path) -> PathBuf {
    path.with_extension(format!("{}.new", std::process::id()))
}

/// Whether no other tinycorder runs with these settings: the first holds a lock on a file next to
/// them until it exits. Only that one repairs a recording cut short, which another may still be
/// writing.
pub fn first_instance() -> bool {
    static LOCK: OnceLock<Option<File>> = OnceLock::new();
    let lock = LOCK.get_or_init(|| path().and_then(|p| try_lock(&p.with_file_name("instance.lock"))));
    lock.is_some()
}

/// The file at `path`, locked for as long as it is open; `None` if another process holds it.
fn try_lock(path: &Path) -> Option<File> {
    fs::create_dir_all(path.parent()?).ok()?;
    let file = File::options().create(true).truncate(false).write(true).open(path).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_of_the_former_name_are_brought_once() {
        let dir = std::env::temp_dir().join(format!("tinycorder-former-{}", std::process::id()));
        let (former, path) = (dir.join("former").join("settings.json"), dir.join("new").join("settings.json"));
        bring_settings(&former, &path);
        assert!(!path.exists() && !dir.exists(), "nothing to bring, nothing made");

        fs::create_dir_all(former.parent().unwrap()).unwrap();
        fs::write(&former, r#"{"fps": 30}"#).unwrap();
        bring_settings(&former, &path);
        assert_eq!(Config::load_from(&path).fps, 30);
        assert!(former.exists(), "the former ones stay, for a former version");

        // Another program holds them for a moment.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            fs::remove_file(&path).unwrap();
            let held = File::options().read(true).share_mode(0).open(&former).unwrap();
            let release = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(250));
                drop(held);
            });
            bring_settings(&former, &path);
            release.join().unwrap();
            assert_eq!(Config::load_from(&path).fps, 30, "lost for good");
        }

        fs::write(&path, r#"{"fps": 120}"#).unwrap();
        bring_settings(&former, &path);
        assert_eq!(Config::load_from(&path).fps, 120, "settings in use are not replaced");
        fs::remove_dir_all(&dir).unwrap();
    }

    fn cut(path: &str) -> Vec<Unfinished> {
        vec![Unfinished { path: path.into(), tried: false }]
    }

    #[test]
    fn another_instance_does_not_lose_the_recording_to_repair() {
        let dir = std::env::temp_dir().join(format!("tinycorder-two-{}", std::process::id()));
        let file = dir.join("settings.json");
        Config::default().save_to(&file).unwrap();
        let (mut first, mut second) = (Config::load_from(&file), Config::load_from(&file));
        // The second instance records; the first one is then closed, saving its settings.
        second.unfinished = cut("rec.mp4");
        second.save_to(&file).unwrap();
        first.mic_volume = 0.5;
        first.save_to(&file).unwrap();
        let saved = Config::load_from(&file);
        std::fs::remove_dir_all(&dir).unwrap();
        // If the second one now stops partway, its recording must still be repaired.
        assert_eq!(saved.unfinished, cut("rec.mp4"));
        assert_eq!(saved.mic_volume, 0.5);
    }

    #[test]
    fn the_recordings_to_repair_of_two_instances_and_a_repair_are_saved() {
        let dir = std::env::temp_dir().join(format!("tinycorder-repair-{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut config = Config { unfinished: cut("cut.mp4"), ..Config::default() };
        config.save_to(&file).unwrap();
        // The first tinycorder repairs the recording cut short; another one records meanwhile.
        let (mut first, mut second) = (Config::load_from(&file), Config::load_from(&file));
        first.unfinished = Vec::new();
        second.unfinished = cut("new.mp4");
        second.save_to(&file).unwrap();
        first.save_to(&file).unwrap();
        assert_eq!(Config::load_from(&file).unfinished, cut("new.mp4"), "the repair cleared the new one");
        // With nobody else, the repair is saved.
        let mut alone = Config::load_from(&file);
        alone.unfinished = Vec::new();
        alone.save_to(&file).unwrap();
        assert_eq!(Config::load_from(&file).unfinished, []);
        first.recording_started("mine.mp4".into());
        first.save_to(&file).unwrap();
        // Two recording at once, and then a crash: both are repaired.
        second.recording_started("other.mp4".into());
        second.save_to(&file).unwrap();
        assert_eq!(Config::load_from(&file).unfinished, [cut("mine.mp4"), cut("other.mp4")].concat());
        second.recording_finished(Path::new("other.mp4"));
        second.save_to(&file).unwrap();
        let saved = Config::load_from(&file).unfinished;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(saved, cut("mine.mp4"));
    }

    #[test]
    fn only_one_process_holds_the_instance_lock() {
        let path = std::env::temp_dir().join(format!("tinycorder-lock-{}", std::process::id()));
        let held = try_lock(&path).expect("free at first");
        // A second open file is what a second process would have.
        assert!(try_lock(&path).is_none());
        drop(held);
        assert!(try_lock(&path).is_some(), "released when the holder exits");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn settings_are_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("tinycorder-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        write_replacing(&path, b"old").unwrap();
        write_replacing(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temporary file left");
        // The new contents cannot be written (a folder is in the way): the old ones stay.
        fs::create_dir(new_file(&path)).unwrap();
        assert!(write_replacing(&path, b"lost").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_save_does_not_forget_the_recording_before_a_retry() {
        let dir = std::env::temp_dir().join(format!("tinycorder-retry-save-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut config = Config::default();
        config.save_to(&path).unwrap();
        config.unfinished = cut("rec.mp4");
        // A directory in the way makes creating the temporary settings file fail.
        fs::create_dir(new_file(&path)).unwrap();
        assert!(config.save_to(&path).is_err());
        assert_eq!(Config::load_from(&path).unfinished, []);
        fs::remove_dir(new_file(&path)).unwrap();
        config.save_to(&path).unwrap();
        let saved = Config::load_from(&path).unfinished;
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(saved, cut("rec.mp4"));
    }

    #[test]
    fn a_failed_save_does_not_replace_a_newer_recording_from_another_instance() {
        let dir = std::env::temp_dir().join(format!("tinycorder-retry-other-{}", std::process::id()));
        let path = dir.join("settings.json");
        let (mut first, mut second) = (Config::default(), Config::default());
        second.unfinished = cut("one.mp4");
        second.save_to(&path).unwrap();
        fs::create_dir(new_file(&path)).unwrap();
        assert!(first.save_to(&path).is_err());
        fs::remove_dir(new_file(&path)).unwrap();
        second.unfinished = cut("two.mp4");
        second.save_to(&path).unwrap();
        first.save_to(&path).unwrap();
        let saved = Config::load_from(&path).unfinished;
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(saved, cut("two.mp4"));
    }

    #[test]
    fn a_failed_save_retries_clearing_a_repaired_recording() {
        let dir = std::env::temp_dir().join(format!("tinycorder-retry-clear-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut config = Config { unfinished: cut("repaired.mp4"), ..Config::default() };
        config.save_to(&path).unwrap();
        config.unfinished = Vec::new();
        fs::create_dir(new_file(&path)).unwrap();
        assert!(config.save_to(&path).is_err());
        assert_eq!(Config::load_from(&path).unfinished, cut("repaired.mp4"));
        fs::remove_dir(new_file(&path)).unwrap();
        config.save_to(&path).unwrap();
        let saved = Config::load_from(&path).unfinished;
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(saved, [], "the repaired recording was restored instead of cleared on retry");
    }

    #[test]
    fn smaller_quality_is_saved_and_reduces_the_1080p_bitrate() {
        let config = Config { quality: Quality::Smaller, ..Config::default() };
        let saved = serde_json::to_string(&config).unwrap();
        let loaded = Config::parse(&saved).unwrap().within_range();
        assert_eq!(loaded.quality, Quality::Smaller);
        assert_eq!(loaded.quality.bitrate(1920, 1080, 60), 3_000_000);
        assert_eq!(Quality::Low.bitrate(1920, 1080, 60), 6_000_000);
        assert_eq!(loaded.quality.bitrate(1280, 720, 30), 1_500_000);
        assert_eq!(Config::default().quality, Quality::Medium);
    }

    #[test]
    fn bitrate_scales_with_pixel_rate() {
        assert_eq!(Quality::Medium.bitrate(1920, 1080, 60), 12_000_000);
        assert_eq!(Quality::Medium.bitrate(1920, 1080, 30), 6_000_000);
        assert_eq!(Quality::High.bitrate(3840, 2160, 60), 80_000_000); // clamped
        assert_eq!(Quality::Low.bitrate(640, 360, 30), 1_500_000); // clamped
        let rates: Vec<u32> = Quality::ALL.iter().map(|q| q.bitrate(1920, 1080, 60)).collect();
        assert_eq!(rates, [3_000_000, 6_000_000, 9_000_000, 12_000_000, 18_000_000, 24_000_000], "the presets are not in order of size");
        assert_eq!(Quality::Medium.bitrate(1920, 1080, 120), 24_000_000);
    }

    #[test]
    fn fps_over_60_drops_to_60_where_h264_cannot_take_it() {
        assert_eq!(fitting_fps(120, (1920, 1080)), 120);
        assert_eq!(fitting_fps(120, (2560, 1440)), 120);
        assert_eq!(fitting_fps(120, (3440, 1440)), 60, "19,350 macroblocks a frame");
        assert_eq!(fitting_fps(120, (3840, 2160)), 60);
        // Up to 60 nothing changes, even where 60 is already over (a 3840x2400 display).
        assert_eq!(fitting_fps(60, (3840, 2400)), 60);
        assert_eq!(fitting_fps(30, (5120, 2880)), 30);
    }

    #[test]
    fn a_quality_this_version_does_not_know_falls_back_to_medium() {
        // What an older Tinycorder does with LowMedium or MediumHigh, seen from here.
        let c = Config::parse(r#"{"fps": 30, "quality": "Lowest"}"#).expect("one unknown value drops the settings");
        assert_eq!((c.fps, c.quality), (30, Quality::Medium));
        let c = Config::parse(r#"{"quality": "MediumHigh"}"#).unwrap();
        assert_eq!(c.quality, Quality::MediumHigh);
    }

    #[test]
    fn resolution_scales_down_only_and_keeps_aspect() {
        assert_eq!(Resolution::P1080.apply((3840, 2160)), (1920, 1080));
        assert_eq!(Resolution::P720.apply((2560, 1440)), (1280, 720));
        assert_eq!(Resolution::P1080.apply((1280, 720)), (1280, 720));
        assert_eq!(Resolution::P720.apply((3440, 1440)), (1720, 720));
        assert_eq!(Resolution::Native.apply((1001, 777)), (1000, 776));
        // A narrow region is not made narrower than H.264 encoders take.
        assert_eq!(Resolution::P720.apply((68, 1440)), (34, 720));
        assert_eq!(Resolution::P720.apply((40, 1440)), (40, 1440));
    }

    #[test]
    fn stretch_to_16_by_9_widens_only_narrower_sources() {
        let stretch = |s| canvas_size(true, s);
        // Any source narrower than 16:9 fills the 16:9 frame at its height.
        assert_eq!(stretch((1350, 1080)), (1920, 1080));
        assert_eq!(stretch((1024, 768)), (1366, 768));
        assert_eq!(stretch((1600, 1200)), (2134, 1200), "a 4:3 source");
        assert_eq!(stretch((800, 600)), (1066, 600));
        assert_eq!(stretch((1001, 777)), (1380, 776), "odd sides are made even");
        // Already 16:9, or wider: the frame is the source itself.
        assert_eq!(stretch((1920, 1080)), (1920, 1080));
        assert_eq!(stretch((3440, 1440)), (3440, 1440), "an ultrawide source already fills the frame");
        // A portrait monitor: the 16:9 frame at its height would be wider than H.264 takes,
        // so the width stops at 3840, and taller than the cap allows, so the
        // frame is scaled down to 3840x2160, the tallest 16:9 frame that fits.
        assert_eq!(stretch((1440, 2560)), (3840, 2160));
        // Taller than the cap (a 2306-high source) scales down to the same frame.
        assert_eq!(stretch((1440, 2306)), (3840, 2160), "taller than the cap scales down");
        assert_eq!(stretch((1440, 2160)), (3840, 2160), "exactly at the cap stays");
        // A source already 16:9 or wider keeps its own size, even if tall.
        assert_eq!(stretch((5000, 2560)), (5000, 2560));
        assert_eq!(stretch((5120, 2880)), (5120, 2880), "a 16:9 5K display is not squashed");
        assert_eq!(stretch((3840, 2160)), (3840, 2160));
        // Wider than the cap but narrower than 16:9: still stretched, to the cap.
        assert_eq!(stretch((4096, 2560)), (3840, 2160));
        // Off, the frame is the source, never widened or stretched.
        assert_eq!(canvas_size(false, (1350, 1080)), (1350, 1080));
        assert_eq!(canvas_size(false, (1001, 777)), (1000, 776));
    }

    #[test]
    fn region_is_clipped_to_the_source_with_even_sides() {
        let r = Region { x: 100, y: 50, width: 301, height: 2000 };
        assert_eq!(r.fit((1920, 1080)), Some(Region { x: 100, y: 50, width: 300, height: 1030 }));
        assert_eq!(r.fit((300, 1080)), Some(Region { x: 100, y: 50, width: 200, height: 1030 }));
        assert_eq!(r.fit((100, 1080)), None); // starts outside a source that shrank
        assert_eq!(Region { x: 0, y: 0, width: 10, height: 500 }.fit((1920, 1080)), None);
        // Lower than H.264 encoders take: made high enough, inside the source.
        let low = |y, height| Region { x: 0, y, width: 300, height };
        assert_eq!(low(500, 20).fit((1920, 1080)), Some(low(500, 34)));
        assert_eq!(low(1060, 20).fit((1920, 1080)), Some(low(1046, 34)));
        assert_eq!(low(500, 34).fit((1920, 1080)), Some(low(500, 34)));
        assert_eq!(low(0, 20).fit((1920, 30)), None, "no room for it");
        assert_eq!(low(0, 15).fit((1920, 1080)), None);
    }

    #[test]
    fn an_unreadable_settings_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("tinycorder-bad-{}", std::process::id()));
        let path = dir.join("settings.json");
        // A hand edit that left a missing quote.
        write_replacing(&path, br#"{"fps": 30, "output_dir": "D:\Videos}"#).unwrap();
        let loaded = Config::load_from(&path);
        let kept = fs::read(dir.join("settings.json.bad"));
        let replaced = path.exists();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(loaded.fps, Config::default().fps);
        assert_eq!(kept.unwrap(), br#"{"fps": 30, "output_dir": "D:\Videos}"#, "the user's file would be overwritten with the defaults");
        assert!(!replaced);
    }

    #[test]
    fn a_failed_backup_does_not_replace_damaged_settings_with_defaults() {
        let dir = std::env::temp_dir().join(format!("tinycorder-backup-blocked-{}", std::process::id()));
        let path = dir.join("settings.json");
        let backup = path.with_extension("json.bad");
        let damaged = br#"{"fps": 30, "output_dir": "unfinished"#;
        write_replacing(&path, damaged).unwrap();
        // A directory at the backup path makes the rename fail on both platforms.
        fs::create_dir(&backup).unwrap();
        let mut loaded = Config::load_from(&path);
        let warned = loaded.unreadable().is_some();
        let blocked = loaded.save_to(&path);
        let before = fs::read(&path).unwrap();
        fs::remove_dir(&backup).unwrap();
        // Even after the obstruction goes away, this run has defaults, not the user's settings.
        let after_unblock = loaded.save_to(&path);
        let after = fs::read(&path).unwrap();
        let mut restarted = Config::load_from(&path);
        let kept = fs::read(&backup);
        let saved = restarted.save_to(&path);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(before, damaged, "saving lost the damaged file without keeping a backup");
        assert!(warned, "the failure to preserve the settings was hidden");
        assert!(blocked.is_err() && after_unblock.is_err());
        assert_eq!(after, damaged, "defaults overwrote the only copy of the damaged settings");
        assert_eq!(kept.unwrap(), damaged);
        assert!(restarted.unreadable().is_none() && saved.is_ok(), "the next start can keep the backup and save");
    }

    #[test]
    fn a_save_waits_until_damaged_settings_can_be_kept_aside() {
        let dir = std::env::temp_dir().join(format!("tinycorder-backup-retry-{}", std::process::id()));
        let path = dir.join("settings.json");
        let backup = path.with_extension("json.bad");
        write_replacing(&path, br#"{"fps": 30}"#).unwrap();
        let mut loaded = Config::load_from(&path);
        // A hand edit breaks the file after start-up, and its backup cannot be made.
        let damaged = br#"{"fps": 30,"#;
        fs::write(&path, damaged).unwrap();
        fs::create_dir(&backup).unwrap();
        let blocked = loaded.save_to(&path);
        let before = fs::read(&path).unwrap();
        fs::remove_dir(&backup).unwrap();
        let retried = loaded.save_to(&path);
        let kept = fs::read(&backup);
        let saved = Config::load_from(&path);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(before, damaged, "saving lost the damaged file without keeping a backup");
        assert!(blocked.is_err());
        assert!(retried.is_ok());
        assert_eq!(kept.unwrap(), damaged);
        assert_eq!(saved.fps, 30, "the retry saves the settings in use");
    }

    /// While it lives, its file cannot be read: another program holds it, letting others only
    /// replace it (Windows), or it has no read permission (Unix). root reads it anyway.
    struct Unreadable {
        #[cfg(windows)]
        _held: File,
        #[cfg(unix)]
        path: PathBuf,
    }

    impl Unreadable {
        fn new(path: &Path) -> Self {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_SHARE_DELETE: u32 = 4;
                Self { _held: File::options().read(true).share_mode(FILE_SHARE_DELETE).open(path).unwrap() }
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
                Self { path: path.to_path_buf() }
            }
        }
    }

    impl Drop for Unreadable {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o644));
            }
        }
    }

    #[test]
    fn a_settings_file_that_cannot_be_opened_is_not_replaced_by_the_defaults() {
        let dir = std::env::temp_dir().join(format!("tinycorder-locked-{}", std::process::id()));
        let path = dir.join("settings.json");
        write_replacing(&path, br#"{"fps": 30}"#).unwrap();
        let held = Unreadable::new(&path);
        let mut loaded = Config::load_from(&path);
        // Once the other program lets go, the save at exit must not write the defaults over it.
        drop(held);
        let saved = loaded.save_to(&path);
        let on_disk = fs::read(&path);
        fs::remove_dir_all(&dir).unwrap();
        if loaded.unreadable.is_none() && loaded.fps == 30 {
            return; // root
        }
        assert_eq!(loaded.fps, Config::default().fps);
        assert!(saved.is_err());
        assert_eq!(on_disk.unwrap(), br#"{"fps": 30}"#, "the user's settings were replaced by the defaults");
    }

    #[test]
    fn a_save_while_the_file_cannot_be_read_keeps_the_recording_to_repair() {
        let dir = std::env::temp_dir().join(format!("tinycorder-held-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut config = Config { unfinished: cut("cut.mp4"), ..Config::default() };
        config.save_to(&path).unwrap();
        // A volume changed while another program holds the file: its recording is unknown.
        config.fps = 30;
        let held = Unreadable::new(&path);
        let readable = fs::read(&path).is_ok();
        let saved = config.save_to(&path);
        drop(held);
        let on_disk = Config::load_from(&path);
        let retried = config.save_to(&path);
        let after_retry = Config::load_from(&path);
        fs::remove_dir_all(&dir).unwrap();
        if readable {
            return; // root
        }
        assert!(saved.is_err());
        assert_eq!(on_disk.unfinished, cut("cut.mp4"), "the recording to repair was saved away");
        assert!(retried.is_ok());
        assert_eq!((after_retry.fps, after_retry.unfinished), (30, cut("cut.mp4")));
    }

    #[test]
    fn exported_settings_next_to_the_executable_make_it_portable() {
        let dir = std::env::temp_dir().join(format!("tinycorder-portable-{}", std::process::id()));
        let exe = dir.join("tinycorder.exe");
        fs::create_dir_all(&dir).unwrap();
        let without = portable(&exe);
        // Exported there: the same settings, without the recording this copy has to repair.
        let mut config = Config { fps: 30, unfinished: cut("cut.mp4"), ..Config::default() };
        let exported = config.export_to(&dir.join("settings.json"));
        let found = portable(&exe);
        let loaded = found.as_deref().map(Config::load_from);
        fs::remove_dir_all(&dir).unwrap();
        assert!(exported.is_ok());
        assert_eq!(without, None);
        assert_eq!(found, Some(dir.join("settings.json")));
        let loaded = loaded.unwrap();
        assert_eq!((loaded.fps, loaded.unfinished), (30, Vec::new()));
        assert_eq!(config.unfinished, cut("cut.mp4"), "taken from the copy in use");
    }

    #[test]
    fn exporting_to_a_folder_that_cannot_be_written_says_so() {
        let dir = std::env::temp_dir().join(format!("tinycorder-export-{}", std::process::id()));
        // A folder where the file should go: it cannot be replaced by a file.
        fs::create_dir_all(dir.join("settings.json")).unwrap();
        let exported = Config::default().export_to(&dir.join("settings.json"));
        fs::remove_dir_all(&dir).unwrap();
        assert!(exported.is_err());
    }

    #[test]
    fn exporting_over_the_settings_in_use_reports_failure_and_keeps_recovery_state() {
        let dir = std::env::temp_dir().join(format!("tinycorder-export-own-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut config = Config { fps: 30, unfinished: cut("cut.mp4"), ..Config::default() };
        config.save_to(&path).unwrap();
        let before = fs::read(&path).unwrap();
        config.fps = 60;
        fs::create_dir(new_file(&path)).unwrap();
        let failed = config.export_with_settings(&path, Some(&path));
        let unchanged = fs::read(&path).unwrap();
        fs::remove_dir(new_file(&path)).unwrap();
        let retried = config.export_with_settings(&path, Some(&path));
        let saved = Config::load_from(&path);
        fs::remove_dir_all(&dir).unwrap();
        assert!(failed.is_err(), "the status bar would report a successful export");
        assert_eq!(unchanged, before, "failed export replaced the settings");
        retried.unwrap();
        assert_eq!(saved.fps, 60);
        assert_eq!(saved.unfinished, cut("cut.mp4"));
    }

    #[test]
    fn exporting_through_a_path_alias_preserves_the_recording_to_repair() {
        let dir = std::env::temp_dir().join(format!("tinycorder-export-alias-{}", std::process::id()));
        fs::create_dir_all(dir.join("nested")).unwrap();
        let path = dir.join("settings.json");
        let mut aliases = vec![dir.join("nested").join("..").join("settings.json")];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&dir, dir.join("alias")).unwrap();
            aliases.push(dir.join("alias").join("settings.json"));
            std::os::unix::fs::symlink(&path, dir.join("file-alias.json")).unwrap();
            aliases.push(dir.join("file-alias.json"));
        }
        #[cfg(windows)]
        aliases.push(dir.join("SETTINGS.JSON"));
        for target in aliases {
            let mut config = Config { fps: 30, unfinished: cut("cut.mp4"), ..Config::default() };
            config.save_to(&path).unwrap();
            let mut other = Config::load_from(&path);
            other.unfinished = cut("newer.mp4");
            other.save_to(&path).unwrap();
            config.fps = 60;
            config.export_with_settings(&target, Some(&path)).unwrap();
            let saved = Config::load_from(&path);
            assert_eq!(saved.fps, 60, "the alias reaches the settings in use");
            assert_eq!(saved.unfinished, cut("newer.mp4"), "recovery was lost through {}", target.display());
            assert_eq!(config.unfinished, saved.unfinished, "adopt the current recovery state as a normal save does");
            let backup = dir.join("backup.json");
            config.export_with_settings(&backup, Some(&path)).unwrap();
            assert!(Config::load_from(&backup).unfinished.is_empty(), "a separate export still leaves recovery with this copy");
        }
        #[cfg(unix)]
        assert!(fs::symlink_metadata(dir.join("file-alias.json")).unwrap().file_type().is_symlink(), "a file alias is kept intact");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn saving_through_a_linked_settings_file_keeps_the_link() {
        let dir = std::env::temp_dir().join(format!("tinycorder-linked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let (link, kept) = (dir.join("settings.json"), dir.join("dotfiles").join("tinycorder.json"));
        fs::write(&kept, br#"{"fps": 30}"#).unwrap();
        std::os::unix::fs::symlink("dotfiles/tinycorder.json", &link).unwrap();
        let mut config = Config::load_from(&link);
        config.fps = 60;
        config.save_to(&link).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link became a plain file");
        assert_eq!(Config::load_from(&kept).fps, 60, "the file linked to has the new settings");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn settings_edited_by_hand_stay_within_limits() {
        let dir = std::env::temp_dir().join(format!("tinycorder-range-{}", std::process::id()));
        let path = dir.join("settings.json");
        let absolute = std::env::temp_dir().join("recordings");
        let load = |json: String| {
            write_replacing(&path, json.as_bytes()).unwrap();
            Config::load_from(&path)
        };
        let wild = load(r#"{"replay_seconds": 86400, "fps": 0, "preview_fps": 0, "mic_volume": 5.0, "output_dir": ""}"#.to_owned());
        let huge = load(r#"{"replay_seconds": 1, "fps": 3000000000, "preview_fps": 240, "system_volume": -1.0, "output_dir": "videos"}"#.to_owned());
        let fine = load(serde_json::json!({"replay_seconds": 90, "fps": 30, "mic_volume": 0.5, "output_dir": absolute}).to_string());
        fs::remove_dir_all(&dir).unwrap();
        // A day of video in memory, and recordings wherever tinycorder was started from.
        assert_eq!((wild.replay_seconds, wild.fps, wild.preview_fps, wild.mic_volume), (600, 1, 1, MAX_VOLUME));
        assert_eq!(wild.output_dir, Config::default().output_dir);
        assert_eq!((huge.replay_seconds, huge.fps, huge.preview_fps, huge.system_volume), (5, 240, 30, 0.0));
        assert_eq!(huge.output_dir, Config::default().output_dir);
        assert_eq!((fine.replay_seconds, fine.fps, fine.mic_volume, fine.output_dir), (90, 30, 0.5, absolute));
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let c: Config = serde_json::from_str(r#"{"fps": 30}"#).unwrap();
        assert_eq!(c.fps, 30);
        assert_eq!(c.quality, Quality::Medium);
    }

    #[test]
    fn settings_saved_with_a_utf8_bom_still_load() {
        let c = Config::parse("\u{feff}{\"fps\": 30}").expect("settings with a BOM are rejected");
        assert_eq!(c.fps, 30);
    }

    #[test]
    fn a_setting_that_cannot_be_read_only_loses_itself() {
        // A value from a newer version, after going back to this one, and a hand edit of the
        // wrong type: every other setting stays.
        let json = r#"{"fps": 30, "resolution": "P2160", "cursor": "yes", "last_recording": "cut.mp4"}"#;
        let c = Config::parse(json).expect("every setting was lost");
        assert_eq!((c.fps, c.resolution, c.cursor), (30, Resolution::Native, true));
        assert_eq!(c.unfinished, cut("cut.mp4"), "the recording to repair");
    }

    #[test]
    fn second_hotkeys_are_kept_and_left_out_while_there_are_none() {
        let json = serde_json::to_string(&Config::default()).unwrap();
        assert!(!json.contains("\"second\""), "nothing for older versions to stumble on");
        // A file from before second hotkeys, with only some of the first ones.
        let c = Config::parse(r#"{"hotkeys": {"pause": null, "screenshot": "F9"}}"#).unwrap();
        assert_eq!((c.hotkeys.record.as_deref(), c.hotkeys.pause.as_deref(), c.hotkeys.screenshot.as_deref()), (Some("Ctrl+Alt+R"), None, Some("F9")));
        assert_eq!(c.hotkeys.second, SecondHotkeys::default());
        let mut c = Config::default();
        c.hotkeys.second.push_to_talk = Some("ControlLeft".into());
        let json = serde_json::to_string(&c).unwrap();
        let back = Config::parse(&json).unwrap();
        assert_eq!(back.hotkeys, c.hotkeys);
        assert_eq!(back.hotkeys.slots()[6], [&None, &Some("ControlLeft".to_owned())], "push-to-talk is the last action");
        // Only a second one (written by hand): it becomes the first when the file is read,
        // except on Linux, where the desktop keeps it under the second one's id.
        let c = Config::parse(r#"{"hotkeys": {"record": null, "second": {"record": "F9"}}}"#).unwrap().within_range();
        let wanted = if SECONDS_MOVE_UP { (Some("F9"), None) } else { (None, Some("F9")) };
        assert_eq!((c.hotkeys.record.as_deref(), c.hotkeys.second.record.as_deref()), wanted);
        // Second combinations that cannot be read lose only themselves.
        for second in ["null", r#"{"record": 5}"#, r#""F9""#] {
            let c = Config::parse(&format!(r#"{{"hotkeys": {{"record": "F9", "push_to_talk": "F10", "second": {second}}}}}"#)).unwrap();
            assert_eq!((c.hotkeys.record.as_deref(), c.hotkeys.push_to_talk.as_deref()), (Some("F9"), Some("F10")), "{second}");
            assert_eq!(c.hotkeys.second, SecondHotkeys::default());
        }
    }
}
