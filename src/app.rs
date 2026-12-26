//! UI and recording lifecycle.
//!
//! Everything is in one window: preview on top; Sources, Audio Mixer and Controls docks
//! below; status bar; Settings dialog.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Button, Color32, ComboBox, CornerRadius, FontId, Layout, Margin, Rect, RichText, Sense,
    Stroke, TextureHandle, TextureOptions, Vec2, pos2, vec2,
};

use crate::audio::{self, Device, Input, InputKind, METER_FLOOR, METER_FRAME, Mixer};
use crate::camera::{self, Camera, CameraConfig, CameraDevice, CameraFrame, PixelRect, Place};
use crate::capture::{self, RecordConfig, Session, SessionOptions, Source, SourceId};
use crate::platform::encoder::{Encoder, Outputs, PendingFile};
use crate::config::{Config, HOTKEY_ACTIONS, Hotkeys, MAX_VOLUME, Quality, Region, Resolution, SECONDS_MOVE_UP, WindowPlace};
use crate::hotkeys::{self, Binding, GlobalHotkeys};
use crate::i18n::{self, Language, tr};
use crate::report::{Errors, Facts, SessionReport};
use crate::tray::{Tray, TrayCommand, TrayState};
use crate::update::{self, Release};

const DOCK_HEIGHT: f32 = 236.0;

// Palette of the dark theme.
const GREY1: Color32 = Color32::from_rgb(0x5B, 0x62, 0x73);
const GREY3: Color32 = Color32::from_rgb(0x46, 0x4B, 0x59);
const GREY4: Color32 = Color32::from_rgb(0x3C, 0x40, 0x4D);
const GREY6: Color32 = Color32::from_rgb(0x27, 0x2A, 0x33);
const GREY7: Color32 = Color32::from_rgb(0x1D, 0x1F, 0x26);
/// The docks' body: lighter than the window around them, which has no lines between its parts.
const DOCK: Color32 = Color32::from_rgb(0x2B, 0x2E, 0x38);
const GREY8: Color32 = Color32::from_rgb(0x13, 0x14, 0x1A);
const PRIMARY: Color32 = Color32::from_rgb(0x28, 0x4C, 0xB8);
const PRIMARY_LIGHT: Color32 = Color32::from_rgb(0x47, 0x6B, 0xD7);
/// Links and other small blue text: PRIMARY_LIGHT is too dark to read well at that size.
const LINK: Color32 = Color32::from_rgb(0xA9, 0xBE, 0xF7);
/// Secondary text: grey with the blue tint of the rest of the window.
const TEXT_MUTED: Color32 = Color32::from_rgb(0x93, 0x99, 0xA8);
/// The mixer's icons and slider handles.
const TEXT_LIGHT: Color32 = Color32::from_rgb(0xE8, 0xEA, 0xF0);
const RED: Color32 = Color32::from_rgb(0xE3, 0x3B, 0x57);
/// Error messages: RED, light enough to read as text.
const ERROR_TEXT: Color32 = Color32::from_rgb(0xF5, 0x7D, 0x90);
/// Stop Recording while recording: dark enough for white text on it to read well.
const RECORDING: Color32 = Color32::from_rgb(0xC4, 0x2B, 0x45);
/// Rows and tiles on a dock, and under the pointer.
const CARD: Color32 = Color32::from_rgb(0x36, 0x3A, 0x47);
const CARD_HOVER: Color32 = Color32::from_rgb(0x40, 0x45, 0x54);
/// The second line of a row.
const TEXT_SOFT: Color32 = Color32::from_rgb(0xB9, 0xBF, 0xCE);
/// How round buttons and rows are.
const CORNER: f32 = 6.0;
/// The size of a switch.
const SWITCH: Vec2 = vec2(36.0, 20.0);
/// The rows of the Sources list, and under the pointer.
const ROW: Color32 = Color32::from_rgb(0x2A, 0x38, 0x65);
const ROW_HOVER: Color32 = Color32::from_rgb(0x2F, 0x44, 0x88);
const YELLOW: Color32 = Color32::from_rgb(0xE5, 0xAF, 0x24);
const GREEN: Color32 = Color32::from_rgb(0x37, 0xD2, 0x47);
const RED_DIM: Color32 = Color32::from_rgb(0x7D, 0x12, 0x24);
const YELLOW_DIM: Color32 = Color32::from_rgb(0x6E, 0x52, 0x0D);
const GREEN_DIM: Color32 = Color32::from_rgb(0x17, 0x64, 0x1E);
/// The font family of titles: Segoe UI Semibold on Windows, the normal font elsewhere.
const TITLE_FONT: &str = "title";
/// Widest the update dialog gets, in points; its texts wrap within it.
const MAX_DIALOG_WIDTH: f32 = 440.0;
/// How wide Settings is, less its margins.
const SETTINGS_WIDTH: f32 = 684.0;

/// What was chosen in the + menu of the Sources dock.
enum AddChoice {
    Source(SourceId),
    // Not offered on Linux yet.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    AppAudio(String),
    Camera(CameraDevice),
}

#[derive(Clone, Copy)]
enum Action {
    ToggleRecording,
    TogglePause,
    ToggleReplay,
    SaveReplay,
    Screenshot,
    ToggleMicMute,
    /// A push-to-talk hotkey (the first or second combination) went down (`true`) or up.
    Talk(usize, bool),
}

/// What each action with hotkeys is, in the order of `Hotkeys::slots`: its name, what it does,
/// and the ids of its first and second combination (the Linux desktop keeps shortcuts by id).
fn hotkey_actions() -> [(&'static str, Action, [&'static str; 2]); HOTKEY_ACTIONS] {
    [
        (tr!("Iniciar / Detener Grabación", "Start / Stop Recording"), Action::ToggleRecording, ["record", "record-2"]),
        (tr!("Pausar / Reanudar Grabación", "Pause / Resume Recording"), Action::TogglePause, ["pause", "pause-2"]),
        (tr!("Iniciar / Detener búfer de repetición", "Start / Stop Replay Buffer"), Action::ToggleReplay, ["replay", "replay-2"]),
        (tr!("Guardar repetición", "Save Replay"), Action::SaveReplay, ["save-replay", "save-replay-2"]),
        (tr!("Hacer captura de pantalla", "Take Screenshot"), Action::Screenshot, ["screenshot", "screenshot-2"]),
        (tr!("Silenciar / Activar micrófono", "Mute / Unmute Microphone"), Action::ToggleMicMute, ["mute-mic", "mute-mic-2"]),
        (tr!("Pulsar para hablar", "Push-to-Talk"), Action::Talk(0, false), [hotkeys::PUSH_TO_TALK, hotkeys::PUSH_TO_TALK_2]),
    ]
}

/// The hotkeys to register, and what each does. A combination given twice (by hand in
/// settings.json) is registered once: the second registration would fail.
fn hotkey_bindings(hotkeys: &Hotkeys) -> (Vec<Binding>, Vec<Action>) {
    let mut bindings: Vec<Binding> = Vec::new();
    let mut actions = Vec::new();
    for ((name, action, ids), texts) in hotkey_actions().into_iter().zip(hotkeys.slots()) {
        for (n, text) in texts.into_iter().enumerate() {
            let Some(text) = text.clone() else { continue };
            if bindings.iter().any(|b| b.text == text) {
                continue;
            }
            let description = if n == 0 { name.to_owned() } else { format!("{name} (2)") };
            bindings.push(Binding { id: ids[n], description, text });
            actions.push(match action {
                Action::Talk(_, down) => Action::Talk(n, down),
                action => action,
            });
        }
    }
    (bindings, actions)
}

/// The indexes of the push-to-talk hotkeys that were registered. With none, push-to-talk stays off:
/// it would keep the microphone silent for good.
fn registered_talks(bindings: &[Binding], actions: &[Action], failed: &[String]) -> Vec<usize> {
    let talks = bindings.iter().zip(actions).enumerate();
    talks.filter(|(_, (binding, action))| matches!(action, Action::Talk(..)) && !failed.contains(&binding.text)).map(|(i, _)| i).collect()
}

/// The notice for a hotkey that started or stopped the recording or the replay buffer, from
/// whether each ran before and after it: its text, and whether something started.
fn hotkey_notice(before: (bool, bool), after: (bool, bool)) -> Option<(&'static str, bool)> {
    match (before, after) {
        ((false, _), (true, _)) => Some((tr!("Grabación iniciada", "Recording started"), true)),
        ((true, _), (false, _)) => Some((tr!("Grabación detenida", "Recording stopped"), false)),
        ((_, false), (_, true)) => Some((tr!("Búfer de repetición iniciado", "Replay buffer started"), true)),
        ((_, true), (_, false)) => Some((tr!("Búfer de repetición detenido", "Replay buffer stopped"), false)),
        _ => None,
    }
}

/// What a bound hotkey asks for when it goes down or up: push-to-talk acts on both, the others
/// only when pressed.
fn hotkey_action(bound: Action, down: bool) -> Option<Action> {
    match bound {
        Action::Talk(n, _) => Some(Action::Talk(n, down)),
        action => down.then_some(action),
    }
}

enum RecState {
    Idle,
    /// Capturing and encoding, for a recording, the replay buffer or both.
    Active { session: Session, mixer: Option<Mixer>, recording: Option<Recording>, replay: bool },
    /// The last output was stopped and the recording is being written out.
    Saving(Receiver<Result<PathBuf, String>>),
}

/// A recording in progress (the session may also be running for the replay buffer).
struct Recording;

/// Updating this copy with the new release's installer (Windows, installed copies only).
#[cfg_attr(not(windows), allow(dead_code))]
enum Updating {
    No,
    /// The installer is being downloaded and checked; then Tinycorder closes to run it.
    Downloading(Receiver<Result<PathBuf, String>>),
    /// Why it could not be done; the dialog then links to the website instead.
    Failed(String),
}

struct UpdateCheck {
    result: Receiver<Result<Option<Release>, String>>,
    /// A requested check reports its outcome and ignores “Don't remind me”.
    manual: bool,
}

struct Status {
    text: String,
    file: Option<PathBuf>,
    error: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SettingsPage {
    General,
    Recording,
    Audio,
    Hotkeys,
}

/// The Settings dialog edits a copy; tr!("Aceptar", "OK") applies it, tr!("Cancelar", "Cancel") discards it.
struct SettingsDialog {
    draft: Config,
    page: SettingsPage,
    /// The hotkey row waiting for a key combination.
    capturing: Option<usize>,
}

/// The dialog of *Help › Diagnostics…*.
struct DiagnosticsDialog {
    /// Made when it was opened; the user can take out what they do not want to share.
    text: String,
    /// `text` is on the clipboard as it is.
    copied: bool,
    /// Tells one opening from the next: egui keeps the scroll position and what Ctrl+Z brings back.
    opened: Instant,
}

/// The webcam overlay being dragged on the preview.
struct CameraDrag {
    /// Where it was when the drag started (pixels of the recorded area).
    from: PixelRect,
    /// By its corner: resizing it rather than moving it.
    resize: bool,
    /// How far the pointer has gone, in points.
    moved: egui::Vec2,
}

impl CameraDrag {
    /// Where the overlay goes for the pointer `moved` that far (pixels) on an `area`-sized picture.
    fn place(&self, area: (u32, u32), moved: egui::Vec2) -> Place {
        let (x, y, w, h) = (self.from.0 as f32, self.from.1 as f32, self.from.2 as f32, self.from.3 as f32);
        if self.resize {
            // The corner follows the pointer, the camera keeping its aspect and its top left.
            // No wider than fits: past that only its place changed, and it slid to the edge.
            let width = (w + (moved.x + moved.y * w / h) / 2.0).min(camera::widest(area, w / h)).max(1.0);
            Place::at(area, (x, y), (width, width * h / w))
        } else {
            Place::at(area, (x + moved.x, y + moved.y), (w, h))
        }
    }
}

/// The last replay buffer, which stopped by itself (see `App::kept_replay`).
struct KeptReplay {
    outputs: Arc<Mutex<Outputs>>,
    /// Set once it is in a file.
    saved: Arc<AtomicBool>,
}

/// A recording to start once its folder has answered.
struct Starting {
    dir: PathBuf,
    file: Receiver<std::io::Result<PathBuf>>,
}

/// A file to make in the recordings' folder, named after the time it was asked for.
struct NewFile {
    dir: PathBuf,
    stem: String,
    ext: &'static str,
    named: Arc<Mutex<HashSet<PathBuf>>>,
}

impl NewFile {
    /// Makes the folder if it is not there, and gives the file a name no other has. Not for the
    /// window's thread: a network drive that does not answer takes many seconds.
    fn place(self) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        Ok(unused_name(&self.dir, &self.stem, self.ext, &self.named))
    }
}

/// A selected display that was disconnected.
#[cfg(not(target_os = "linux"))]
struct DisplayGone {
    /// Its `display_id`.
    id: String,
    /// It was the saved source.
    saved: bool,
    /// When it is looked for next.
    next: Instant,
    /// What the status bar said of it, no longer so once it is back.
    said: String,
}

/// The selected window was closed (see `App::follow_window`).
#[cfg_attr(target_os = "linux", allow(dead_code))]
struct WindowGone {
    /// Until when a new window of the same name is looked for.
    until: Instant,
    /// When it is looked for next.
    next: Instant,
    /// The sources listed when it was first missed: a new window is one not among them.
    known: Vec<SourceId>,
    /// The error shown then, if any.
    error: Option<String>,
}

/// Process CPU usage as a share of all cores.
struct CpuMeter {
    last: Option<(Instant, u64)>,
    percent: f64,
}

/// The space free on the recordings' disk, asked for every few seconds while recording.
#[derive(Default)]
struct DiskMeter {
    checked: Option<Instant>,
    free: Option<u64>,
    /// The answer to come. Not waited for: a network drive that stops answering takes many
    /// seconds, which would hold the window up, and Stop with it.
    asked: Option<Receiver<Option<u64>>>,
}

/// Less free space than this is shown as a warning while recording.
const LOW_DISK: u64 = 5 << 30;

pub struct App {
    config: Config,
    sources: Vec<Source>,
    selected: Option<SourceId>,
    system_devices: Vec<Device>,
    mic_devices: Vec<Device>,
    preview: Option<Session>,
    rec: RecState,
    system: Option<Input>,
    mic: Option<Input>,
    /// Application Audio Capture, when its application is running.
    app_audio: Option<Input>,
    audio_apps: Vec<capture::AudioApp>,
    cameras: Vec<CameraDevice>,
    camera: Option<Camera>,
    camera_texture: Option<TextureHandle>,
    camera_seq: Option<u64>,
    /// When the camera's next picture is due on screen: with the screen's next picture, or at
    /// the preview's rate on its own clock while the screen sends none.
    camera_due: Instant,
    /// The settings as last saved, and when they were last compared with them.
    saved_settings: String,
    settings_checked: Instant,
    /// The error OK in Settings showed when the file could not be written, until a retry saves it.
    settings_error: Option<String>,
    /// The camera stopping by itself has been dealt with (see `camera_ended`).
    camera_ended_shown: bool,
    /// The same for the audio inputs, in the mixer's order (see `audio_ended`).
    audio_ended_shown: [bool; 3],
    /// The replay buffer that a capture or an encoder ending by itself stopped, until it is saved or
    /// another one starts: a game that crashes is just when it is wanted.
    kept_replay: Option<KeptReplay>,
    /// Why the capture ended by itself, for when the recording it cut short is saved.
    capture_error: Option<String>,
    meters: [f32; 3],
    meter_db: [[f32; 2]; 3],
    meter_peak_db: [[f32; 2]; 3],
    meter_peak_hold: [[f32; 2]; 3],
    meter_last: Instant,
    /// Whether the meters can be seen: not while the window is hidden or covered.
    meters_shown: bool,
    /// For audio inputs to wake the UI when they start to make sound.
    ctx: egui::Context,
    /// When the window was last drawn, to tell when it is not shown (see `preview_hidden`).
    last_drawn: Instant,
    texture: Option<TextureHandle>,
    texture_seq: Option<u64>,
    /// The selected window was closed: a new one of the same name is looked for.
    window_gone: Option<WindowGone>,
    /// The selected display was disconnected: it is looked for until it is back.
    #[cfg(not(target_os = "linux"))]
    display_gone: Option<DisplayGone>,
    /// The selected display's `display_id`.
    #[cfg(not(target_os = "linux"))]
    display_id: Option<String>,
    /// The one that came back, until its preview works: on macOS a capture that cannot start says so
    /// only a moment later.
    #[cfg(target_os = "macos")]
    display_back: Option<DisplayGone>,
    /// The preview was started again after a recording, whose place the status bar shows.
    preview_after_saving: bool,
    /// What the status bar said of the last source that was lost, no longer so with another one.
    source_lost_said: Option<String>,
    /// The process of the window last selected, to know its new one by.
    #[cfg(not(target_os = "linux"))]
    window_owner: Option<u32>,
    /// macOS lists sources in the background: the listing last read, and whether the saved
    /// source is still to be picked once the first listing is there.
    #[cfg(target_os = "macos")]
    listing: u64,
    #[cfg(target_os = "macos")]
    pick_pending: bool,
    /// A listing that failed is asked for again then, this many times more at most.
    #[cfg(target_os = "macos")]
    list_again: (Option<Instant>, u32),
    /// When a preview that broke off was last started again (see `retry_display`).
    display_retried: Option<Instant>,
    /// Choosing a region on the preview, and the drag in progress (start, end).
    picking_region: bool,
    /// The region being chosen is a vertical 9:16 one.
    picking_vertical: bool,
    /// Whether the last pass made no preview pictures (window hidden or preview disabled).
    preview_was_off: bool,
    /// Minimized with nothing recording: the preview's capture and desktop audio are closed (see
    /// `rest`).
    resting: bool,
    region_drag: Option<(egui::Pos2, egui::Pos2)>,
    /// The webcam overlay being dragged on the preview (see `CameraDrag`).
    camera_drag: Option<CameraDrag>,
    status: Option<Status>,
    /// The errors the status bar has shown, for the diagnostics.
    errors: Errors,
    /// How the last recording or replay buffer went, for them too.
    last_session: Option<SessionReport>,
    /// The graphics card and driver that draw the window.
    renderer: Option<String>,
    diagnostics: Option<DiagnosticsDialog>,
    /// The window title last set: the recording's length while recording.
    title: String,
    settings: Option<SettingsDialog>,
    cpu: CpuMeter,
    disk: DiskMeter,
    actions: Arc<Mutex<Vec<Action>>>,
    hotkeys: Option<GlobalHotkeys>,
    /// The global hotkeys are registered (see `sync_hotkeys`).
    hotkeys_bound: bool,
    /// The action of each bound hotkey, by index, shared with the hotkey handler.
    bound_actions: Arc<Mutex<Vec<Action>>>,
    /// A push-to-talk hotkey is registered: the microphone is heard only while it is held.
    push_to_talk: bool,
    /// Push-to-talk was turned off because the desktop said it has no key. A press of it says
    /// otherwise (Hyprland never tells which key a shortcut has) and turns it on again.
    talk_keyless: bool,
    /// Each push-to-talk hotkey (first and second combination) is held.
    talking: [bool; 2],
    /// The indexes, among the bound hotkeys, of the push-to-talk ones that were registered.
    talk_bindings: Vec<usize>,
    /// The main window, for excluding it from capture.
    native_window: Option<isize>,
    /// The screen the window was last on (see `sys::screen_of`).
    #[cfg(windows)]
    screen: Option<(isize, bool)>,
    /// Where the window is, kept as it moves and saved when Tinycorder closes.
    window_place: Option<WindowPlace>,
    tray: Option<Tray>,
    tray_commands: Arc<Mutex<Vec<TrayCommand>>>,
    /// Minimized to the tray.
    hidden: bool,
    /// The window was closed to the tray: kept minimized and out of the taskbar until shown again.
    closed_to_tray: bool,
    /// Exit was asked for (File › Exit, the tray's Exit, an update): the window really closes.
    quitting: bool,
    /// A newer release, once an update check has answered.
    update: Option<Release>,
    update_check: Option<UpdateCheck>,
    /// The dialog telling of `update` is open.
    update_dialog: bool,
    updating: Updating,
    /// The dialog asking whether to exit while recording is open.
    exit_dialog: bool,
    /// Exit was chosen in it: the window closes without asking again.
    exit_confirmed: bool,
    /// Recordings to repair since the last start (see `repair_recordings`), and the one being
    /// repaired now.
    to_repair: VecDeque<PathBuf>,
    repairing: Option<JoinHandle<(PathBuf, std::io::Result<bool>)>>,
    /// Files being written in the background (a stopped recording, a replay).
    jobs: Vec<JoinHandle<Status>>,
    /// Why the recordings' folder could not be opened, once it is known (see `show_recordings`).
    folder_error: Option<Receiver<String>>,
    /// The recording asked for, while its folder takes its time to answer.
    starting: Option<Starting>,
    /// Output files named this run, which may not exist yet.
    named: Arc<Mutex<HashSet<PathBuf>>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, config: Config) -> Self {
        // In the background: otherwise the first recording would start more than a second late.
        #[cfg(windows)]
        crate::platform::encoder::list_hardware_encoders_early();
        apply_theme(&cc.egui_ctx);
        let font_warning = apply_language(&cc.egui_ctx, config.language, crate::platform::sys::ui_fonts(), crate::platform::sys::cjk_font);
        let actions = Arc::new(Mutex::new(Vec::new()));
        let bound_actions: Arc<Mutex<Vec<Action>>> = Arc::default();
        let on_key = {
            let (actions, bound, ctx) = (actions.clone(), bound_actions.clone(), cc.egui_ctx.clone());
            move |index: usize, down: bool| {
                if let Some(action) = bound.lock().unwrap().get(index).and_then(|&bound| hotkey_action(bound, down)) {
                    actions.lock().unwrap().push(action);
                    ctx.request_repaint();
                }
            }
        };
        let (hotkeys, hotkey_error) = match GlobalHotkeys::new(on_key) {
            Ok(hotkeys) => (Some(hotkeys), None),
            Err(e) => (None, Some(e)),
        };

        let mut app = Self {
            system: None,
            mic: None,
            app_audio: None,
            audio_apps: Vec::new(),
            cameras: Vec::new(),
            camera: None,
            camera_texture: None,
            camera_seq: None,
            camera_due: Instant::now(),
            saved_settings: serde_json::to_string(&config).unwrap_or_default(),
            settings_checked: Instant::now(),
            settings_error: None,
            camera_ended_shown: false,
            audio_ended_shown: [false; 3],
            kept_replay: None,
            capture_error: None,
            config,
            sources: Vec::new(),
            selected: None,
            system_devices: Vec::new(),
            mic_devices: Vec::new(),
            preview: None,
            rec: RecState::Idle,
            meters: [0.0; 3],
            meter_db: [[-60.0; 2]; 3],
            meter_peak_db: [[-60.0; 2]; 3],
            meter_peak_hold: [[0.0; 2]; 3],
            meter_last: Instant::now(),
            meters_shown: true,
            ctx: cc.egui_ctx.clone(),
            last_drawn: Instant::now(),
            texture: None,
            texture_seq: None,
            window_gone: None,
            #[cfg(target_os = "macos")]
            display_back: None,
            preview_after_saving: false,
            source_lost_said: None,
            #[cfg(not(target_os = "linux"))]
            display_gone: None,
            #[cfg(not(target_os = "linux"))]
            display_id: None,
            #[cfg(not(target_os = "linux"))]
            window_owner: None,
            #[cfg(target_os = "macos")]
            listing: 0,
            #[cfg(target_os = "macos")]
            pick_pending: false,
            #[cfg(target_os = "macos")]
            list_again: (None, 3),
            display_retried: None,
            picking_region: false,
            picking_vertical: false,
            preview_was_off: false,
            resting: false,
            region_drag: None,
            camera_drag: None,
            status: None,
            errors: Errors::default(),
            last_session: None,
            renderer: renderer(cc),
            diagnostics: None,
            title: "Tinycorder".to_owned(),
            settings: None,
            cpu: CpuMeter { last: None, percent: 0.0 },
            disk: DiskMeter::default(),
            actions,
            hotkeys,
            hotkeys_bound: false,
            bound_actions,
            push_to_talk: false,
            talk_keyless: false,
            talking: [false; 2],
            talk_bindings: Vec::new(),
            native_window: crate::platform::sys::window_handle(cc),
            #[cfg(windows)]
            screen: None,
            window_place: None,
            tray: None,
            tray_commands: Arc::new(Mutex::new(Vec::new())),
            hidden: false,
            closed_to_tray: false,
            quitting: false,
            update: None,
            update_check: None,
            update_dialog: false,
            updating: Updating::No,
            exit_dialog: false,
            exit_confirmed: false,
            to_repair: VecDeque::new(),
            repairing: None,
            jobs: Vec::new(),
            folder_error: None,
            starting: None,
            named: Arc::default(),
        };
        if let Some(warning) = font_warning {
            app.set_status(warning, None, true);
        }
        // Still hidden: shown where it was, not first where the system puts a new window.
        #[cfg(windows)]
        if let (Some(window), Some(place)) = (app.native_window, app.config.window)
            && let Some(position) = place.position
        {
            crate::platform::sys::move_window(window, position, place.maximized);
        }
        // An installer downloaded by the last update has been run by now.
        #[cfg(windows)]
        let _ = std::fs::remove_file(update::installer_path());
        // The Flatpak has no network access, for privacy; Linux users follow the Releases page.
        if cfg!(windows) && app.config.check_updates {
            app.check_for_updates(&cc.egui_ctx, false);
        }
        let commands = app.tray_commands.clone();
        match Tray::new(&cc.egui_ctx, crate::ICON_RGBA, 64, move |c| commands.lock().unwrap().push(c)) {
            Ok(tray) => app.tray = Some(tray),
            Err(e) => app.set_status(tr!("Icono de la bandeja no disponible: {}", "Tray icon unavailable: {}", e), None, true),
        }
        // Tinycorder started again: as if its tray icon were clicked.
        #[cfg(windows)]
        {
            let (commands, ctx) = (app.tray_commands.clone(), cc.egui_ctx.clone());
            crate::platform::sys::on_show_request(move || {
                commands.lock().unwrap().push(TrayCommand::Show);
                ctx.request_repaint();
            });
        }
        app.apply_capture_visibility();
        app.refresh_devices();
        // The application first: desktop audio leaves it out.
        app.restart_app_audio();
        app.restart_input(InputKind::System);
        app.restart_input(InputKind::Microphone);
        #[cfg(target_os = "macos")]
        capture::set_listing_repaint(cc.egui_ctx.clone());
        app.pick_saved_source();
        // The camera first: it may be what is previewed.
        app.restart_camera(&cc.egui_ctx);
        app.restart_preview(&cc.egui_ctx);
        app.bind_hotkeys();
        if let Some(e) = hotkey_error {
            app.set_status(tr!("Atajos globales no disponibles: {}", "Global hotkeys unavailable: {}", e), None, true);
        }
        if let Some(e) = app.config.unreadable().map(str::to_owned) {
            app.set_status(tr!("No se pudieron leer los ajustes: {}. Se usan los predeterminados hasta reiniciar Tinycorder.", "Could not read the settings: {}. The defaults are used until Tinycorder restarts.", e), None, true);
        }
        // Another Tinycorder may still be writing that recording.
        if crate::config::first_instance() {
            app.to_repair = app.config.unfinished.iter().map(|u| u.path.clone()).collect();
            app.repair_recordings();
        }
        app
    }

    /// Recordings Tinycorder was writing when it stopped (a crash, a power cut) are still fragmented
    /// MP4s: makes them regular ones, one after another, on a thread of its own, as a slow drive or
    /// one on the network can take its time. A finished recording is left as it is.
    fn repair_recordings(&mut self) {
        if self.repairing.as_ref().is_some_and(|repair| !repair.is_finished()) {
            return;
        }
        if let Some(Ok((path, result))) = self.repairing.take().map(JoinHandle::join) {
            self.recording_repaired(path, result);
        }
        let Some(path) = self.to_repair.pop_front() else { return };
        // Saved before the repair: a file that crashes it must not crash every start. A repair that
        // did not end is tried once more, as Tinycorder may only have been killed meanwhile.
        match self.config.unfinished.iter_mut().find(|u| u.path == path) {
            Some(unfinished) if !unfinished.tried => unfinished.tried = true,
            _ => self.config.recording_finished(&path),
        }
        let _ = self.config.save();
        let ctx = self.ctx.clone();
        self.repairing = Some(thread::spawn(move || {
            let result = crate::mp4::repair(&path);
            ctx.request_repaint();
            (path, result)
        }));
    }

    fn recording_repaired(&mut self, path: PathBuf, result: std::io::Result<bool>) {
        match result {
            // Kept to be tried again at the next start, unless the file is gone or is no recording
            // it can repair. Another Tinycorder may still be writing it (WouldBlock), the disk may still
            // be full, the drive it is on may not be plugged in.
            Err(e) if !repair_given_up(&e, &path) => self.config.recording_started(path),
            result => {
                self.config.recording_finished(&path);
                // An error shown meanwhile stays.
                if matches!(result, Ok(true)) && self.status.as_ref().is_none_or(|s| !s.error) {
                    self.set_status(tr!("Se recuperó la grabación interrumpida: {}", "Recovered the interrupted recording: {}", file_name(&path)), Some(path), false);
                }
            }
        }
        // Saved now too: Windows shutting down ends Tinycorder without its exit.
        let _ = self.config.save();
    }

    fn is_recording(&self) -> bool {
        matches!(self.rec, RecState::Active { recording: Some(_), .. })
    }

    fn is_replaying(&self) -> bool {
        matches!(self.rec, RecState::Active { replay: true, .. })
    }

    /// Whether there is a replay buffer to save, running or kept.
    fn can_save_replay(&self) -> bool {
        self.is_replaying() || self.kept_replay.is_some()
    }

    fn is_session_active(&self) -> bool {
        matches!(self.rec, RecState::Active { .. })
    }

    /// The capture session of a recording or the replay buffer.
    fn active_session(&self) -> Option<&Session> {
        match &self.rec {
            RecState::Active { session, .. } => Some(session),
            _ => None,
        }
    }

    fn is_paused(&self) -> bool {
        self.is_recording() && self.active_session().is_some_and(|s| s.shared.outputs.lock().unwrap().file_paused())
    }

    /// Recording and the encoder clock is running (pausing before that would be lost).
    fn is_live(&self) -> bool {
        self.is_recording() && self.active_session().is_some_and(|s| s.shared.encoder_ready.load(Ordering::Acquire))
    }

    /// Lists the sources again (windows come and go). The selection is left as it is: only the
    /// user changes it, and a source that went away is noticed when its capture ends.
    fn refresh_source_list(&mut self) {
        self.sources = capture::list_sources();
    }

    /// At start-up: selects the saved source, or else the first one.
    fn pick_saved_source(&mut self) {
        self.refresh_source_list();
        // Not listed yet: picked when the listing comes (see `read_listing`).
        #[cfg(target_os = "macos")]
        if capture::listing().0 == 0 {
            self.pick_pending = true;
            return;
        }
        let saved = self.config.source_label.as_deref().and_then(|label| saved_source(&self.sources, label));
        match saved.map(|s| (s.id, s.label.clone())) {
            Some((id, label)) => {
                self.selected = Some(id);
                // A window found by its application has another title now: follow_window looks
                // for that one if the window closes and opens again.
                self.config.source_label = Some(label);
                self.config.region = self.config.region.or(self.config.absent_region.take());
            }
            None => {
                self.selected = self.sources.first().map(|s| s.id);
                // A region belongs to the source it was drawn on, and is kept for it.
                if let Some(region) = self.config.region.take() {
                    self.config.absent_region = Some(region);
                }
            }
        }
    }

    fn refresh_devices(&mut self) {
        self.system_devices = audio::list_devices(InputKind::System);
        self.mic_devices = audio::list_devices(InputKind::Microphone);
    }

    /// The chosen desktop audio device, if it is connected. One that is not (unplugged, a dock not
    /// seen yet) stays chosen, to be used again once it is back; the default device is used
    /// meanwhile.
    fn system_device(&self) -> Option<&str> {
        connected(&self.config.system_device, &self.system_devices)
    }

    /// Whether the selected source is the saved one, and not one that stands in for it while it is
    /// not there: the saved name is what finds it once it is back. Asked before listing again.
    fn on_saved_source(&self) -> bool {
        self.config.source_label.is_none() || self.selected_source().map(|s| &s.label) == self.config.source_label.as_ref()
    }

    fn selected_source(&self) -> Option<&Source> {
        self.selected.and_then(|id| self.sources.iter().find(|s| s.id == id))
    }

    fn select_source(&mut self, ctx: &egui::Context, id: SourceId) {
        self.selected = Some(id);
        #[cfg(not(target_os = "linux"))]
        {
            (self.display_gone, self.display_id, self.window_owner) = (None, None, None);
        }
        #[cfg(target_os = "macos")]
        {
            (self.pick_pending, self.display_back) = (false, None);
        }
        self.preview_after_saving = false;
        // A region belongs to the source it was drawn on.
        (self.config.region, self.config.absent_region) = (None, None);
        self.config.source_label = self.selected_source().map(|s| s.label.clone());
        // A camera recorded by itself goes over the screen or window chosen now.
        if self.config.camera_only() {
            if let Some(camera) = &mut self.config.camera {
                camera.only = false;
            }
            self.restart_camera(ctx);
        }
        // The last picture is of the previous source, and so is the message that it was gone.
        self.texture = None;
        let said = self.source_lost_said.take();
        self.status.take_if(|s| said.as_ref() == Some(&s.text));
        self.restart_preview(ctx);
    }

    fn set_status(&mut self, text: impl Into<String>, file: Option<PathBuf>, error: bool) {
        self.show_status(Status { text: text.into(), file, error });
    }

    /// Shows how something that ended out of sight went, also as a notification if they are on.
    fn announce(&mut self, status: Status) {
        if self.config.notifications {
            crate::platform::sys::notify(&status.text);
        }
        self.show_status(status);
    }

    fn show_status(&mut self, status: Status) {
        if status.error {
            self.keep_error(&status.text);
        }
        self.status = Some(status);
    }

    /// For the diagnostics.
    fn keep_error(&mut self, text: &str) {
        let named = self.named.lock().unwrap();
        self.errors.add(crate::report::without_names(text, &self.config, named.iter().map(PathBuf::as_path)));
    }

    fn channel(&self, kind: InputKind) -> (bool, Option<String>, f32) {
        let c = &self.config;
        match kind {
            InputKind::System | InputKind::SystemExcept(_) => {
                (c.system_audio, self.system_device().map(str::to_owned), channel_gain(c.system_volume, c.system_muted))
            }
            InputKind::Microphone => (c.mic, connected(&c.mic_device, &self.mic_devices).map(str::to_owned), self.mic_gain()),
            InputKind::Application(_) => (c.app_audio.is_some(), None, channel_gain(c.app_volume, c.app_muted)),
        }
    }

    /// The process whose audio is captured now as the configured application's.
    fn captured_app(&self) -> Option<u32> {
        self.app_audio.as_ref().and_then(|a| match a.kind {
            InputKind::Application(pid) => Some(pid),
            _ => None,
        })
    }

    /// The process of the configured application, if it is running. The one captured, while it
    /// runs: closed to the notification area or on another desktop it has no window to list but
    /// plays on, and without its channel its sound would go into desktop audio; and a second copy
    /// of the program is not taken for it.
    fn running_app(&self) -> Option<u32> {
        let exe = self.config.app_audio.as_deref()?;
        self.captured_app()
            .filter(|&pid| capture::app_running(pid, exe))
            .or_else(|| capture::audio_app(exe))
    }

    /// Captures the configured application's audio, if that application is running now.
    fn start_app_audio(&mut self) {
        let running = self.running_app();
        self.app_audio = None; // release the capture before starting it again
        let Some(kind) = running.map(InputKind::Application) else { return };
        let (_, _, gain) = self.channel(kind);
        self.app_audio = Some(Input::start(kind, None, gain, Some(self.ctx.clone())));
    }

    /// Restarts the application's capture and, when that changes what desktop audio has to
    /// leave out, desktop audio too.
    fn restart_app_audio(&mut self) {
        self.start_app_audio();
        let wanted = system_kind(self.app_audio.as_ref().map(|a| a.kind), self.system_device());
        if self.system.as_ref().is_some_and(|s| s.kind != wanted) {
            self.restart_input(InputKind::System);
        }
    }

    fn restart_input(&mut self, kind: InputKind) {
        let kind = match kind {
            InputKind::System | InputKind::SystemExcept(_) => {
                system_kind(self.app_audio.as_ref().map(|a| a.kind), self.system_device())
            }
            other => other,
        };
        let (enabled, device, gain) = self.channel(kind);
        let slot = match kind {
            InputKind::System | InputKind::SystemExcept(_) => &mut self.system,
            InputKind::Microphone => &mut self.mic,
            InputKind::Application(_) => &mut self.app_audio,
        };
        *slot = None; // release the device before reopening it
        *slot = enabled.then(|| Input::start(kind, device, gain, Some(self.ctx.clone())));
        if kind == InputKind::Microphone
            && let Some(mic) = &self.mic
        {
            mic.shared.set_denoise(self.config.mic_denoise);
        }
    }

    fn restart_camera(&mut self, ctx: &egui::Context) {
        (self.camera, self.camera_texture, self.camera_seq, self.camera_ended_shown) = (None, None, None, false);
        if let Some(c) = &self.config.camera {
            let widest = if self.config.camera_only() { camera::ONLY_WIDTH } else { camera::OVERLAY_WIDTH };
            self.camera = Some(Camera::start(c.device.clone(), widest, Some(ctx.clone())));
        }
    }

    /// Uses another camera, none, or the same one in another way.
    fn set_camera(&mut self, ctx: &egui::Context, camera: Option<CameraConfig>) {
        let before = self.config.camera_only();
        self.config.camera = camera;
        self.restart_camera(ctx);
        if before || self.config.camera_only() {
            // The last picture is of the previous source.
            self.texture = None;
            self.restart_preview(ctx);
        }
    }

    /// Whether there is something to record: a screen or window, or the camera by itself.
    fn has_source(&self) -> bool {
        self.config.camera_only() || self.selected.is_some()
    }

    /// Captures the camera by itself (see `Config::camera_only`).
    #[cfg_attr(not(windows), allow(unused_variables))]
    fn capture_camera(&self, ctx: &egui::Context, fps: u32, record: Option<RecordConfig>) -> Result<Session, String> {
        #[cfg(windows)]
        if let Some(camera) = &self.camera {
            return Session::of_camera(camera.shared.clone(), fps, self.config.preview_fps, record, Some(ctx.clone()));
        }
        Err(source_gone().into())
    }

    /// The camera overlay, when a camera is configured and running, and not recorded by itself.
    fn overlay(&self) -> Option<Place> {
        if self.config.camera_only() {
            return None;
        }
        self.camera.as_ref().filter(|c| !c.shared.ended()).and(self.config.camera.as_ref()).map(|c| c.place)
    }

    /// A camera that stopped by itself (unplugged, say): its picture leaves a recording going on
    /// until it sends one again, and the user is told of both.
    fn camera_ended(&mut self) {
        let Some(camera) = &self.camera else { return };
        let ended = camera.shared.ended();
        // On every pass: a camera can be back and gone again between two, leaving a picture.
        if ended
            && let Some(session) = self.active_session()
            && let Some(encoder) = session.shared.encoder.lock().unwrap().as_ref()
        {
            encoder.clear_overlay();
        }
        if ended == self.camera_ended_shown {
            return;
        }
        self.camera_ended_shown = ended;
        if !ended {
            return self.set_status(tr!("La cámara vuelve a funcionar.", "The camera works again."), None, false);
        }
        let error = camera.shared.error.lock().unwrap().clone().unwrap_or_default();
        self.set_status(tr!("La cámara se detuvo: {}", "The camera stopped: {}", error), None, true);
    }

    /// An audio input that failed while its sound was wanted, in a recording or the replay buffer:
    /// they go on without it until it works again, and the user is told of both.
    fn audio_ended(&mut self) {
        if !self.is_session_active() {
            return;
        }
        let names = [tr!("Audio del escritorio", "Desktop Audio"), microphone(), self.config.app_audio.as_deref().unwrap_or_default()];
        let mut told = Vec::new();
        for (i, input) in [&self.system, &self.mic, &self.app_audio].into_iter().enumerate() {
            // Desktop audio is on by default: a computer with no output has none to miss (macOS has
            // no list of them). One told as failed is not back because its device is gone.
            let missed = i != 0 || cfg!(target_os = "macos") || !self.system_devices.is_empty() || self.audio_ended_shown[i];
            let error = input.as_ref().and_then(|input| input.shared.error()).filter(|_| missed);
            let shown = std::mem::replace(&mut self.audio_ended_shown[i], error.is_some());
            match error {
                Some(e) if !shown => told.push(failed(tr!("Sin sonido de {}: {}", "No sound from {}: {}", names[i], e))),
                None if shown => told.push(Status { text: tr!("Vuelve el sonido de {}.", "Sound from {} is back.", names[i]), file: None, error: false }),
                _ => {}
            }
        }
        for status in told {
            self.announce(status);
        }
    }

    /// Closes the preview's capture, with what the graphics driver keeps for it, and desktop audio,
    /// while the window is minimized and nothing is recorded. The microphone stays open: a Bluetooth
    /// one can take seconds to open, and a recording started with a hotkey would miss the first
    /// words. So does the application's audio: closed to the notification area, the application is
    /// only known by its capture.
    fn rest(&mut self) {
        if self.preview.take().is_some() {
            self.system = None;
            self.resting = true;
        }
    }

    /// Opens again what `rest` closed. Without `preview`, for a session, which captures by itself.
    fn wake(&mut self, ctx: &egui::Context, preview: bool) {
        if !std::mem::take(&mut self.resting) {
            return;
        }
        self.restart_input(InputKind::System);
        // Nobody saw the display go meanwhile, and one that is back has another handle.
        #[cfg(not(target_os = "linux"))]
        if !self.config.camera_only() && matches!(self.selected, Some(SourceId::Monitor(m)) if !crate::platform::capture::display_connected(m)) {
            self.source_lost(source_gone().into());
            self.find_display();
        }
        if preview {
            self.preview_was_off = false;
            self.restart_preview(ctx);
        }
    }

    fn restart_preview(&mut self, ctx: &egui::Context) {
        self.preview = None;
        self.texture_seq = None;
        if self.active_session().is_some() {
            return;
        }
        if self.config.camera_only() {
            self.window_gone = None;
            match self.capture_camera(ctx, self.config.preview_fps, None) {
                Ok(s) => self.preview = Some(s),
                Err(e) => self.source_lost(tr!("No se pudo capturar la fuente: {}", "Could not capture the source: {}", e)),
            }
            return;
        }
        #[cfg(not(target_os = "linux"))]
        if let Some(SourceId::Window(w)) = self.selected
            && !capture::window_open(w)
            && !self.follow_window(ctx)
        {
            return;
        }
        self.window_gone = None;
        let Some(source) = self.selected else { return };
        #[cfg(not(target_os = "linux"))]
        if let SourceId::Window(w) = source {
            self.window_owner = capture::window_owner(w);
        }
        #[cfg(not(target_os = "linux"))]
        if let SourceId::Monitor(m) = source
            && let Some(id) = crate::platform::capture::display_id(m)
        {
            self.display_id = Some(id);
        }
        let opts = SessionOptions {
            source,
            fps: self.config.preview_fps,
            cursor: self.config.cursor,
            preview_fps: self.config.preview_fps,
            record: None,
        };
        match Session::start(opts, Some(ctx.clone())) {
            Ok(s) => self.preview = Some(s),
            Err(e) => self.source_lost(tr!("No se pudo capturar la fuente: {}", "Could not capture the source: {}", e)),
        }
    }

    /// The selected window was closed. A game switching between full screen and a window closes
    /// its window and opens a new one with the same name, maybe a moment later: that one is
    /// selected instead. It is looked for every 250 ms for 2 s; then the source is lost.
    #[cfg(not(target_os = "linux"))]
    fn follow_window(&mut self, ctx: &egui::Context) -> bool {
        // Only a window that was not there before: not another one already open with that name.
        // Those listed when the window was first missed: by the next try a listing taken in the
        // background (macOS) may already hold the new window.
        let now = Instant::now();
        let sources = &self.sources;
        let gone = self.window_gone.get_or_insert_with(|| WindowGone {
            until: now + Duration::from_secs(2),
            next: now,
            known: sources.iter().map(|s| s.id).collect(),
            error: self.status.as_ref().filter(|s| s.error).map(|s| s.text.clone()),
        });
        let known = std::mem::take(&mut gone.known);
        self.refresh_source_list();
        let label = self.config.source_label.as_deref();
        if let Some(new) = new_window(&self.sources, &known, label, self.window_owner, capture::window_owner) {
            self.selected = Some(new);
            // Said to a hotkey pressed between the two windows; no longer so.
            self.status = self.status.take().filter(|s| s.text != source_gone());
            return true;
        }
        let gone = self.window_gone.as_mut().expect("set above");
        gone.known = known;
        if now < gone.until {
            gone.next = now + Duration::from_millis(250);
            ctx.request_repaint_after(Duration::from_millis(250));
        } else {
            let error = self.window_gone.take().and_then(|gone| gone.error);
            // A message shown meanwhile, such as where the recording of that window went or why it
            // could not be saved, stays; an error from before does not.
            let shown = self.status.take().filter(|s| !s.error || Some(&s.text) != error.as_ref());
            self.source_lost(
                source_gone().into(),
            );
            if shown.is_some() {
                self.status = shown;
            }
        }
        false
    }

    /// The selected source cannot be captured (e.g. its window was closed): stop showing
    /// it as the source and drop its last frame from the preview.
    fn source_lost(&mut self, message: String) {
        // The screen or window chosen stays, for when the camera goes over it again.
        if self.config.camera_only() {
            (self.preview, self.texture, self.texture_seq) = (None, None, None);
            return self.set_status(message, None, true);
        }
        #[cfg(not(target_os = "linux"))]
        if matches!(self.selected, Some(SourceId::Monitor(m)) if !crate::platform::capture::display_connected(m)) {
            // One that stands in for the saved source stays that.
            let saved = self.on_saved_source();
            self.display_gone = self.display_id.clone().map(|id| DisplayGone { id, saved, next: Instant::now(), said: message.clone() });
        }
        self.preview = None;
        self.selected = None;
        self.texture = None;
        self.texture_seq = None;
        self.source_lost_said = Some(message.clone());
        self.set_status(message, None, true);
    }

    /// Selects the display that was disconnected if it is back. A monitor on DisplayPort goes also
    /// when it is switched off or sleeps, and one on a dock or a KVM switch with it: a hotkey
    /// pressed later in a game recorded nothing.
    #[cfg(not(target_os = "linux"))]
    fn find_display(&mut self) -> bool {
        use crate::platform::capture::{display_id, list_displays};
        let Some(gone) = &self.display_gone else { return false };
        let is_it = |s: &Source| matches!(s.id, SourceId::Monitor(m) if display_id(m).as_ref() == Some(&gone.id));
        let (back, others): (Vec<Source>, Vec<Source>) = list_displays().into_iter().partition(is_it);
        // The saved source it stood in for goes first, with its region.
        let label = self.config.source_label.as_deref().filter(|_| !gone.saved);
        let saved = label.and_then(|label| saved_source(&others, label)).cloned();
        if saved.is_some() {
            self.config.region = self.config.region.or(self.config.absent_region.take());
        }
        let is_saved = gone.saved || saved.is_some();
        let Some(back) = saved.or(back.into_iter().next()) else { return false };
        let (id, label) = (back.id, back.label.clone());
        // Its number or its size may be others now.
        if is_saved && self.config.source_label.is_some() {
            self.config.source_label = Some(label);
        }
        self.status.take_if(|s| s.text == gone.said);
        #[cfg(target_os = "macos")]
        {
            self.display_back = self.display_gone.take();
        }
        self.display_gone = None;
        self.refresh_source_list();
        // Not in the last listing, on macOS: the new one is still being made.
        if !self.sources.iter().any(|s| s.id == id) {
            self.sources.push(back);
        }
        self.selected = Some(id);
        true
    }

    /// Looks for the display that was disconnected every few seconds, and shows it once it is back.
    #[cfg(not(target_os = "linux"))]
    fn follow_display(&mut self, ctx: &egui::Context) {
        const EVERY: Duration = Duration::from_secs(5);
        let now = Instant::now();
        let Some(gone) = self.display_gone.as_mut().filter(|gone| now >= gone.next) else { return };
        gone.next = now + EVERY;
        let (id, saved) = (gone.id.clone(), gone.saved);
        if self.find_display() {
            self.restart_preview(ctx);
            // Back, but not to be captured yet.
            if self.selected.is_none() {
                let said = self.status.as_ref().map(|s| s.text.clone()).unwrap_or_default();
                self.display_gone = Some(DisplayGone { id, saved, next: now + EVERY, said });
            }
        }
        if self.display_gone.is_some() {
            ctx.request_repaint_after(EVERY);
        }
    }

    fn handle(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            // The buttons are off meanwhile; a hotkey or the tray must not be left without an answer.
            Action::ToggleRecording | Action::ToggleReplay if matches!(self.rec, RecState::Saving(_)) => self.wait_until_saved(),
            Action::ToggleRecording => match self.rec {
                RecState::Active { recording: Some(_), .. } => self.stop_recording(ctx),
                _ => self.start_recording(ctx),
            },
            Action::ToggleReplay => match self.rec {
                RecState::Active { replay: true, .. } => self.stop_replay(ctx),
                _ => self.start_replay(ctx),
            },
            Action::SaveReplay => self.save_replay(ctx),
            Action::TogglePause => {
                if self.is_live()
                    && let Some(session) = self.active_session()
                {
                    let mut outputs = session.shared.outputs.lock().unwrap();
                    let paused = outputs.file_paused();
                    outputs.set_file_paused(!paused);
                }
            }
            Action::Screenshot => self.take_screenshot(ctx),
            Action::ToggleMicMute => {
                self.config.mic_muted = !self.config.mic_muted;
                self.apply_mic_gain();
            }
            Action::Talk(n, down) => {
                if down && self.talk_keyless {
                    self.set_push_to_talk(true);
                }
                self.talking[n] = down;
                self.apply_mic_gain();
            }
        }
    }

    /// Does what a hotkey asks for and returns the notice to show over whatever is on screen, as
    /// hotkeys work while the window is out of sight: what started or stopped (`true` for
    /// started), or why nothing did.
    fn handle_hotkey(&mut self, ctx: &egui::Context, action: Action) -> Option<(String, bool)> {
        let before = (self.is_recording(), self.is_replaying());
        // Out of the way, so that an error found there after is this hotkey's.
        let shown = self.status.take();
        #[cfg(not(target_os = "linux"))]
        let gone = self.display_gone.as_ref().map(|gone| gone.said.clone());
        self.handle(ctx, action);
        // The display it said was gone is back.
        #[cfg(not(target_os = "linux"))]
        let shown = shown.filter(|s| self.display_gone.is_some() || Some(&s.text) != gone.as_ref());
        // Push-to-talk has a key after all.
        let shown = shown.filter(|s| self.talk_keyless || s.text != talk_without_a_key());
        let after = (self.is_recording(), self.is_replaying());
        let error = self.status.as_ref().filter(|s| s.error).map(|s| (s.text.clone(), false));
        // Starting a recording clears the message on purpose.
        if self.status.is_none() && (before.0 || !after.0) {
            self.status = shown;
        }
        let waiting = matches!(action, Action::ToggleRecording) && self.starting.is_some();
        let waiting = waiting.then(|| (waiting_for_the_folder().to_owned(), false));
        hotkey_notice(before, after).map(|(text, on)| (text.to_owned(), on)).or(error).or(waiting)
    }

    /// Does what the tray menu asks for. The window may be out of sight: why it could not be done
    /// is also a notification, if they are on.
    fn handle_tray(&mut self, ctx: &egui::Context, action: Action) {
        let Some((text, _)) = self.handle_hotkey(ctx, action) else { return };
        // On the status bar already.
        if self.config.notifications && self.status.as_ref().is_some_and(|s| s.error && s.text == text) {
            crate::platform::sys::notify(&text);
        }
    }

    fn wait_until_saved(&mut self) {
        self.set_status(tr!("Espera a que se guarde la grabación.", "Wait until the recording is saved."), None, true);
    }

    /// The microphone is silent while push-to-talk is set up and its hotkey is not held.
    fn mic_waiting_to_talk(&self) -> bool {
        self.push_to_talk && !self.talking.contains(&true)
    }

    fn mic_gain(&self) -> f32 {
        channel_gain(self.config.mic_volume, self.config.mic_muted || self.mic_waiting_to_talk())
    }

    fn apply_mic_gain(&self) {
        if let Some(mic) = &self.mic {
            mic.shared.set_gain(self.mic_gain());
        }
    }

    /// A file to make in the recordings' folder, named after the current time (after `prefix`).
    fn new_file(&self, prefix: Option<&str>, ext: &'static str) -> NewFile {
        let time = time_stamp(crate::platform::sys::local_time());
        let stem = prefix.map_or_else(|| time.clone(), |p| format!("{p} {time}"));
        NewFile { dir: self.config.output_dir.clone(), stem, ext, named: self.named.clone() }
    }

    /// Starts recording, or once the recordings' folder answers if it takes its time (a network
    /// drive, a disk that slept): the window does not wait for it.
    fn start_recording(&mut self, ctx: &egui::Context) {
        // Any folder that is ready answers well before this. The tests share the PC with others.
        const READY: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 200 });
        if self.starting.is_some() {
            return self.set_status(waiting_for_the_folder(), None, false);
        }
        if let Some(problem) = self.output_dir_problem() {
            return self.set_status(problem, None, true);
        }
        let (tx, rx) = mpsc::channel();
        let (file, ctx2) = (self.new_file(None, "mp4"), ctx.clone());
        let dir = file.dir.clone();
        thread::spawn(move || {
            let _ = tx.send(file.place());
            ctx2.request_repaint();
        });
        match rx.recv_timeout(READY) {
            Ok(file) => self.record_into(ctx, file),
            Err(_) => {
                self.starting = Some(Starting { dir, file: rx });
                self.set_status(waiting_for_the_folder(), None, false);
            }
        }
    }

    /// Starts the recording that waited for its folder, once that has answered. The window may be
    /// out of sight by then: how it went is also a notice, if they are on.
    fn start_waiting_recording(&mut self, ctx: &egui::Context) {
        let Some(starting) = &self.starting else { return };
        // Start Recording pressed again would be let go as Stop, which takes its place.
        let pressing = |i: &egui::InputState| i.pointer.any_down() || i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { .. } | egui::Event::Key { .. }));
        if ctx.input(pressing) {
            return ctx.request_repaint_after(Duration::from_millis(50));
        }
        // Another folder chosen meanwhile is asked at once.
        let file = if starting.dir == self.config.output_dir {
            match starting.file.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                answer => Some(answer.unwrap_or_else(|e| Err(std::io::Error::other(e)))),
            }
        } else {
            None
        };
        self.starting = None;
        // As from the tray: Settings applies a copy of the config taken when it opened.
        if !matches!(file, Some(Err(_))) && self.settings.is_some() && !self.is_session_active() {
            return self.announce(failed(tr!("Cierra los ajustes para empezar.", "Close Settings to start.").into()));
        }
        // One of a file saved meanwhile, which the start would clear.
        let error = self.status.take_if(|s| s.error);
        match file {
            Some(file) => self.record_into(ctx, file),
            None => self.start_recording(ctx),
        }
        if self.is_recording() {
            self.status = error;
            // The tray was brought up to date before.
            ctx.request_repaint();
            if self.config.notifications {
                crate::platform::sys::flash(tr!("Grabación iniciada", "Recording started"), true);
            }
        } else if self.config.notifications
            && let Some(status) = self.status.as_ref().filter(|s| s.error)
        {
            // On the status bar already.
            crate::platform::sys::notify(&status.text);
        }
    }

    /// Records into `file`, or says why the recordings' folder gave none.
    fn record_into(&mut self, ctx: &egui::Context, file: std::io::Result<PathBuf>) {
        let path = match file {
            Ok(path) => path,
            Err(e) => return self.set_status(tr!("No se puede usar la ruta de grabación: {}", "Cannot use the recording path: {}", e), None, true),
        };
        if !self.start_session(ctx) {
            return;
        }
        let RecState::Active { session, recording, .. } = &mut self.rec else { return };
        session.shared.outputs.lock().unwrap().start_file(path.clone());
        *recording = Some(Recording);
        self.status = None;
        // Saved now, so the next start can repair the file if Tinycorder stops while writing it.
        self.config.recording_started(path);
        let _ = self.config.save();
    }

    fn start_replay(&mut self, ctx: &egui::Context) {
        if !self.start_session(ctx) {
            return;
        }
        let RecState::Active { session, replay, .. } = &mut self.rec else { return };
        session.shared.outputs.lock().unwrap().set_replay(Some(self.config.replay_seconds));
        *replay = true;
        self.kept_replay = None;
    }

    /// Opens the recordings' folder, made now if nothing has been saved in it yet: the file manager
    /// opened another one, or none, without a word. Not waited for, as in `DiskMeter`, and nor does
    /// exit, unlike with `spawn_job`.
    fn show_recordings(&mut self, ctx: &egui::Context) {
        if let Some(problem) = self.output_dir_problem() {
            return self.set_status(problem, None, true);
        }
        let (tx, rx) = mpsc::channel();
        self.folder_error = Some(rx);
        let (dir, ctx) = (self.config.output_dir.clone(), ctx.clone());
        thread::spawn(move || match std::fs::create_dir_all(&dir) {
            Ok(()) => crate::platform::sys::open_folder(&dir),
            Err(e) => {
                let _ = tx.send(tr!("No se puede usar la ruta de grabación: {}", "Cannot use the recording path: {}", e));
                ctx.request_repaint();
            }
        });
    }

    /// Why files cannot go to the recordings folder, if they cannot.
    fn output_dir_problem(&self) -> Option<String> {
        crate::platform::sys::volatile(&self.config.output_dir).then(|| {
            tr!(
                "La ruta de grabación no está compartida con Tinycorder: lo que se guardara ahí se perdería al cerrarlo. Elige la carpeta con Examinar.",
                "The recording path is not shared with Tinycorder: anything saved there would be lost when it closes. Choose the folder with Browse."
            )
            .to_owned()
        })
    }

    /// Saves the replay buffer as a new file, in the background.
    fn save_replay(&mut self, ctx: &egui::Context) {
        let running = self.active_session().filter(|_| self.is_replaying()).map(|session| &session.shared.outputs);
        let Some(outputs) = running.or(self.kept_replay.as_ref().map(|kept| &kept.outputs)) else {
            return self.set_status(tr!("Inicia el búfer de repetición para poder guardar repeticiones.", "Start the replay buffer to save replays."), None, true);
        };
        if let Some(problem) = self.output_dir_problem() {
            return self.set_status(problem, None, true);
        }
        let replay = outputs.lock().unwrap().replay();
        let replay = match replay {
            Ok(replay) => replay,
            Err(e) => return self.set_status(tr!("No se pudo guardar la repetición: {}", "Could not save the replay: {}", e), None, true),
        };
        let file = self.new_file(Some(tr!("Repetición", "Replay")), "mp4");
        let kept = self.kept_replay.as_ref().map(|kept| kept.saved.clone());
        self.spawn_job(ctx, move || match file.place().map_err(|e| e.to_string()).and_then(|path| replay.save(path)) {
            Ok(path) => {
                if let Some(kept) = kept {
                    kept.store(true, Ordering::Release);
                }
                saved(tr!("Repetición guardada: {}", "Replay saved: {}", file_name(&path)), path)
            }
            Err(e) => failed(tr!("No se pudo guardar la repetición: {}", "Could not save the replay: {}", e)),
        });
    }

    /// Runs `job` on another thread; its status is shown when it ends, and exit waits for it.
    fn spawn_job(&mut self, ctx: &egui::Context, job: impl FnOnce() -> Status + Send + 'static) {
        let ctx = ctx.clone();
        self.jobs.push(thread::spawn(move || {
            let status = job();
            ctx.request_repaint();
            status
        }));
    }

    /// Starts capturing and encoding for a recording or the replay buffer, unless already
    /// doing so. Returns whether the session is running.
    fn start_session(&mut self, ctx: &egui::Context) -> bool {
        match self.rec {
            RecState::Active { .. } => {
                // What is not working is told again: the session goes on without it, and so does
                // a recording started in it.
                (self.camera_ended_shown, self.audio_ended_shown) = (false, [false; 3]);
                return true;
            }
            RecState::Saving(_) => return false,
            RecState::Idle => {}
        }
        self.wake(ctx, false);
        #[cfg(not(target_os = "linux"))]
        self.find_display();
        if !self.has_source() {
            self.set_status(tr!("Añade una fuente con el botón + del panel Fuentes.", "Add a source with the + button in the Sources dock."), None, true);
            return false;
        }
        // None: the camera by itself.
        let source = self.selected.filter(|_| !self.config.camera_only());
        self.audio_ended_shown = [false; 3];
        // One capture session at a time: the recording session also feeds the preview. Its
        // pictures are counted from 0 again, so the one on screen is not taken for its first.
        self.preview = None;
        self.texture_seq = None;
        // A menu left open (the session started from a hotkey) would still change the sources.
        egui::Popup::close_all(ctx);
        // So would a region still being drawn, which would show on the preview but not be in the
        // file: the session takes the one set now.
        (self.picking_region, self.region_drag) = (false, None);

        // The application may have started, restarted or exited since, and a device that failed
        // (unplugged) may be back.
        if self.config.app_audio.is_some() && app_audio_stale(self.captured_app(), self.running_app(), input_failed(&self.app_audio)) {
            self.restart_app_audio();
        }
        // A chosen device may have been plugged in or out since the lists were made: one that is
        // back is used again, and one that is gone gives way to the default device. Inputs on the
        // default device follow it by themselves, so the lists are only made for a chosen one.
        if self.config.system_device.is_some() || self.config.mic_device.is_some() {
            self.refresh_devices();
        }
        let mic_device = connected(&self.config.mic_device, &self.mic_devices);
        let (system_stale, mic_stale) = (
            input_failed(&self.system) || on_other_device(&self.system, self.system_device()),
            input_failed(&self.mic) || on_other_device(&self.mic, mic_device),
        );
        if system_stale {
            self.restart_input(InputKind::System);
        }
        if mic_stale {
            self.restart_input(InputKind::Microphone);
        }
        // A camera that stopped (unplugged, say) may be back.
        if self.camera.as_ref().is_some_and(|c| c.shared.ended()) {
            self.restart_camera(ctx);
        }
        // A game that just changed between full screen and a window closed the one selected: the new
        // one is recorded.
        #[cfg(not(target_os = "linux"))]
        let source = match source {
            Some(SourceId::Window(w)) if !capture::window_open(w) => match self.follow_window(ctx).then_some(self.selected).flatten() {
                Some(new) => {
                    self.window_gone = None;
                    Some(new)
                }
                None => {
                    self.set_status(source_gone(), None, true);
                    return false;
                }
            },
            source => source,
        };
        let inputs: Vec<_> =
            [&self.system, &self.mic, &self.app_audio].into_iter().flatten().map(|i| i.shared.clone()).collect();
        let record = Some(RecordConfig {
            quality: self.config.quality,
            resolution: self.config.resolution,
            stretch_16_9: self.config.stretches(),
            audio_tracks: audio_tracks(inputs.len(), self.config.separate_audio_tracks),
            region: self.config.recorded_region(),
            overlay: self.overlay(),
            camera: self.overlay().and(self.camera.as_ref()).map(|c| c.shared.clone()),
        });
        let (fps, preview_fps) = (self.config.fps, self.config.preview_fps);
        let session = match source {
            Some(source) => Session::start(SessionOptions { source, fps, cursor: self.config.cursor, preview_fps, record }, Some(ctx.clone())),
            None => self.capture_camera(ctx, fps, record),
        };
        let session = match session {
            Ok(s) => s,
            Err(e) => {
                self.restart_preview(ctx);
                self.set_status(tr!("No se pudo iniciar la grabación: {}", "Could not start recording: {}", e), None, true);
                return false;
            }
        };
        let mixer = (!inputs.is_empty()).then(|| {
            let shared = session.shared.clone();
            let separate = audio_tracks(inputs.len(), self.config.separate_audio_tracks) > 1;
            Mixer::start(inputs, separate, shared.encoder_ready.clone(), shared.clock.clone(), move |track, pcm| {
                if let Some(enc) = shared.encoder.lock().unwrap().as_ref() {
                    enc.push_audio(track, pcm);
                }
            })
        });
        if let Some(camera) = self.camera.as_ref().filter(|_| !self.config.camera_only()) {
            let shared = session.shared.clone();
            *camera.shared.sink.lock().unwrap() = Some(Box::new(move |frame: &CameraFrame| {
                // Scale outside the encoder lock: audio and screen frames wait on it, and audio
                // arriving late made the encoder emit black frames.
                let size = (frame.width, frame.height);
                let Some(rect) = shared.encoder.lock().unwrap().as_ref().and_then(|e| e.overlay_rect(size)) else { return };
                let pixels = camera::resize(&frame.bgra, size, (rect.2, rect.3));
                if let Some(enc) = shared.encoder.lock().unwrap().as_ref() {
                    enc.push_overlay(rect, pixels);
                }
            }));
        }
        self.rec = RecState::Active { session, mixer, recording: None, replay: false };
        true
    }

    fn stop_recording(&mut self, ctx: &egui::Context) {
        let RecState::Active { session, recording, replay, .. } = &mut self.rec else { return };
        if recording.is_none() {
            return;
        }
        if !*replay {
            return self.stop_session(ctx, StopReason::User);
        }
        *recording = None;
        // The replay buffer keeps the session going: only the file ends.
        let file = session.shared.outputs.lock().unwrap().take_file();
        self.set_status(tr!("Guardando grabación…", "Saving recording…"), None, false);
        self.spawn_job(ctx, move || match file.map(PendingFile::finish) {
            Some(Ok(path)) => saved(tr!("Grabación guardada: {}", "Recording saved: {}", file_name(&path)), path),
            Some(Err(e)) => failed(tr!("Error al guardar la grabación: {}", "Error saving the recording: {}", e)),
            None => failed(tr!("no se capturó ningún fotograma", "no frames were captured").into()),
        });
    }

    fn stop_replay(&mut self, ctx: &egui::Context) {
        let RecState::Active { session, recording, replay, .. } = &mut self.rec else { return };
        *replay = false;
        if recording.is_none() {
            return self.stop_session(ctx, StopReason::User);
        }
        session.shared.outputs.lock().unwrap().set_replay(None);
    }

    /// Ends capture and encoding, writing out the recording if there is one.
    fn stop_session(&mut self, ctx: &egui::Context, why: StopReason) {
        let RecState::Active { session, mixer, recording, replay } = std::mem::replace(&mut self.rec, RecState::Idle) else {
            return;
        };
        drop(mixer);
        if let Some(camera) = &self.camera {
            *camera.shared.sink.lock().unwrap() = None;
        }
        // What the encoder still has goes there too, as it is finished below.
        let outputs = session.shared.outputs.clone();
        let shared = session.shared.clone();
        // A file that cannot be written is stopped as the user would stop it.
        let by_itself = !matches!(why, StopReason::User) || outputs.lock().unwrap().failed();
        let (encoder, stop_error) = session.stop();
        let ended = Some(self.errors.open_for());
        self.last_session = Some(SessionReport { ended, by_itself, ..self.session_report(&shared, encoder.as_ref()) });
        let mut reason = stop_message(&why, stop_error.as_deref(), recording.is_some());
        if replay && !matches!(why, StopReason::User) && outputs.lock().unwrap().replay().is_ok() {
            self.kept_replay = Some(KeptReplay { outputs, saved: Arc::default() });
            if recording.is_none() {
                let still = tr!("Aún puedes guardar la repetición.", "You can still save the replay.");
                reason = reason.map(|reason| format!("{reason} {still}"));
            }
        }
        // Sharing stopped from the desktop: a preview started now would ask the desktop for it again,
        // or be given it back without asking.
        #[cfg(target_os = "linux")]
        if matches!(why, StopReason::Ended) && stop_error.is_none() && self.selected == Some(SourceId::Portal) {
            (self.selected, self.texture) = (None, None);
        }
        self.capture_error = stop_error.clone().filter(|_| matches!(why, StopReason::Ended));
        if recording.is_none() {
            // Only the replay buffer: nothing to write; let the encoder wind down elsewhere.
            if let Some(encoder) = encoder {
                thread::spawn(move || encoder.finish().map(PendingFile::finish));
            }
            self.restart_preview(ctx);
            if let Some(reason) = reason {
                self.announce(failed(reason));
            }
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        // Finalizing the MP4 can take a moment; keep the UI responsive.
        thread::spawn(move || {
            let result = match encoder.map(Encoder::finish) {
                Some(Some(file)) => file.finish(),
                _ => Err(stop_error.unwrap_or_else(|| tr!("no se capturó ningún fotograma", "no frames were captured").into())),
            };
            let _ = tx.send(result);
            ctx2.request_repaint();
        });
        self.rec = RecState::Saving(rx);
        self.set_status(reason.unwrap_or_else(|| tr!("Guardando grabación…", "Saving recording…").into()), None, false);
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.hidden) {
            self.set_taskbar_button(true);
        }
        self.closed_to_tray = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        // Wayland lets no app bring its own window back: the desktop points it out instead.
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
    }

    /// Keeps where the window is and how big, for `on_exit` to save. Minimized or full screen it
    /// is not where it should open again; maximized, its size and place are the ones from before.
    fn track_window_place(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor();
        // The size from the area egui draws in, known everywhere: the window's own rectangles
        // need its position, which Wayland does not tell.
        let (minimized, maximized, fullscreen, outer, size, scale) = ctx.input(|i| {
            let v = i.viewport();
            (v.minimized, v.maximized, v.fullscreen, v.outer_rect, i.viewport_rect().size(), v.native_pixels_per_point)
        });
        if minimized == Some(true) || fullscreen == Some(true) {
            return;
        }
        let maximized = maximized == Some(true);
        let mut place = self.window_place.or(self.config.window).unwrap_or(WindowPlace { position: None, size: [1180.0, 800.0], maximized });
        place.maximized = maximized;
        if !maximized && size.x > 0.0 && size.y > 0.0 {
            place.size = [size.x * zoom, size.y * zoom];
            // egui's points are the desktop's pixels divided by the screen's scale and the zoom.
            let pixels = outer.zip(scale).map(|(outer, scale)| outer.min * scale * zoom);
            place.position = if cfg!(windows) { pixels.map(|p| [p.x.round() as i32, p.y.round() as i32]) } else { None };
        }
        self.window_place = Some(place);
    }

    fn set_taskbar_button(&self, visible: bool) {
        if let Some(window) = self.native_window {
            crate::platform::sys::set_taskbar_button(window, visible);
        }
    }

    /// File › Export Settings: a copy of the settings in use wherever the user chooses.
    fn export_settings(&mut self, frame: &eframe::Frame) {
        let mut dialog = file_dialog(frame).set_file_name("settings.json").add_filter("JSON", &["json"]);
        if let Some(folder) = crate::config::export_folder() {
            dialog = dialog.set_directory(folder);
        }
        let Some(target) = dialog.save_file() else { return };
        match self.config.export_to(&target) {
            Ok(()) => {
                let shown = crate::platform::sys::display_path(&target);
                self.set_status(tr!("Ajustes exportados a '{}'", "Settings exported to '{}'", shown.display()), Some(target), false);
            }
            Err(e) => self.set_status(tr!("No se pudieron exportar los ajustes: {}", "Could not export the settings: {}", e), None, true),
        }
    }

    /// Saves the newest frame of the current source as a PNG in the recordings folder.
    fn take_screenshot(&mut self, ctx: &egui::Context) {
        if matches!(self.rec, RecState::Saving(_)) {
            return self.wait_until_saved();
        }
        // Minimized, the capture starts again for this: its first picture comes a moment later.
        if self.resting {
            self.wake(ctx, true);
            let until = Instant::now() + Duration::from_secs(1);
            while self.preview.as_ref().is_some_and(|p| p.source_size().is_none() && !p.is_finished()) && Instant::now() < until {
                thread::sleep(Duration::from_millis(5));
            }
        }
        let Some(session) = self.active_session().or(self.preview.as_ref()) else {
            return self.set_status(tr!("Añade una fuente con el botón + del panel Fuentes.", "Add a source with the + button in the Sources dock."), None, true);
        };
        if let Some(problem) = self.output_dir_problem() {
            return self.set_status(problem, None, true);
        }
        let (mut width, mut height, mut rgba) = match session.snapshot() {
            Ok(image) => image,
            Err(e) => return self.set_status(tr!("No se pudo hacer la captura: {}", "Could not take the screenshot: {}", e), None, true),
        };
        let area = match capture::recorded_area(self.config.recorded_region(), (width, height)) {
            Ok(area) => area,
            Err(e) => return self.set_status(tr!("No se pudo hacer la captura: {}", "Could not take the screenshot: {}", e), None, true),
        };
        if let Some(region) = area {
            rgba = capture::crop_rgba(&rgba, width, region);
            (width, height) = (region.width, region.height);
        }
        // Stretch to 16:9 records the source stretched to the frame, so the screenshot
        // shows that too, with the webcam placed as in the recording. The recording is
        // even-sized, so an odd-sized source loses its last row or column by cropping:
        // crop the snapshot to the recorded size first, or the resize would resample
        // the whole picture and blur it. A source under 2 pixels on a side has nothing left
        // after that crop, so it is saved as it is.
        if width >= 2 && height >= 2 && self.stretch_applies(Some(session), Some((width, height))) {
            let even = (width & !1, height & !1);
            if (width, height) != even {
                rgba = capture::crop_rgba(&rgba, width, Region { x: 0, y: 0, width: even.0, height: even.1 });
                (width, height) = even;
            }
            let frame = crate::config::canvas_size(true, (width, height));
            if frame != (width, height) {
                rgba = camera::resize(&rgba, (width, height), frame);
                (width, height) = frame;
            }
        }
        if let (Some(place), Some(camera)) = (self.overlay(), self.camera.as_ref())
            && let Some(frame) = camera.shared.latest.lock().unwrap().clone()
        {
            paste_camera(&mut rgba, width, height, &frame, place);
        }
        self.save_screenshot(ctx, width, height, rgba);
    }

    /// Writes the picture as a PNG in the recordings folder, and copies it if set to. PNG encoding
    /// of a large frame takes a moment, so it happens on another thread; exit waits for it, or the
    /// file would be left cut short.
    fn save_screenshot(&mut self, ctx: &egui::Context, width: u32, height: u32, rgba: Vec<u8>) {
        let file = self.new_file(Some(tr!("Captura", "Screenshot")), "png");
        let copy = self.config.copy_screenshots && capture::can_copy_pictures();
        self.spawn_job(ctx, move || {
            let written = file.place().map_err(|e| e.to_string()).and_then(|path| capture::write_png(&path, width, height, &rgba).map(|()| path));
            match written {
                Ok(path) => screenshot_saved(path, copy.then(|| capture::copy_picture(width, height, rgba))),
                Err(e) => failed(tr!("No se pudo guardar la captura: {}", "Could not save the screenshot: {}", e)),
            }
        });
    }

    /// Checks in the background, including when the automatic start-up check is disabled.
    fn check_for_updates(&mut self, ctx: &egui::Context, manual: bool) {
        if manual {
            self.set_status(tr!("Buscando actualizaciones…", "Checking for updates…"), None, false);
        }
        if let Some(check) = &mut self.update_check {
            // Reuse a pending start-up request instead of making a second GitHub request.
            check.manual |= manual;
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(update::newer_release());
            ctx.request_repaint();
        });
        self.update_check = Some(UpdateCheck { result: rx, manual });
    }

    /// Takes a listing of sources and applications that finished since the last frame. The
    /// first one picks the saved source and starts what needed the lists; a failed one (the
    /// Screen Recording permission) is said in the status bar, and asked for again a few times while
    /// that source is still to be picked.
    #[cfg(target_os = "macos")]
    fn read_listing(&mut self, ctx: &egui::Context) {
        let (generation, error) = capture::listing();
        if generation == self.listing {
            if self.list_again.0.take_if(|at| Instant::now() >= *at).is_some() {
                capture::list_sources();
            }
            return;
        }
        let first = self.listing == 0;
        let again = self.pick_pending && !first;
        self.listing = generation;
        let saved = self.on_saved_source();
        self.sources = capture::listed_sources();
        self.audio_apps = capture::listed_audio_apps();
        if self.pick_pending && error.is_some() {
            const AFTER: Duration = Duration::from_secs(5);
            if self.list_again.1 > 0 {
                self.list_again = (Some(Instant::now() + AFTER), self.list_again.1 - 1);
                ctx.request_repaint_after(AFTER);
            }
        } else if std::mem::take(&mut self.pick_pending) {
            let said = self.source_lost_said.take();
            self.status.take_if(|s| Some(&s.text) == said.as_ref());
            self.pick_saved_source();
            self.restart_preview(ctx);
        } else if let Some(display) = self.selected_source().filter(|s| saved && matches!(s.id, SourceId::Monitor(_))) {
            // Its name follows the language, and the listing with the new names comes after the
            // change: saved under the old one, the display would not be found at the next start. A
            // window keeps the name `follow_window` looks for.
            self.config.source_label = Some(display.label.clone());
        }
        if first && app_audio_stale(self.captured_app(), self.running_app(), input_failed(&self.app_audio)) {
            self.restart_app_audio();
        }
        if let Some(e) = error
            && (first || !again && self.status.as_ref().is_none_or(|s| s.text != e))
        {
            self.source_lost_said = Some(e.clone());
            self.set_status(e, None, true);
        }
    }

    /// Background bookkeeping; runs even while the window is minimized.
    fn poll(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        self.read_listing(ctx);
        let actions: Vec<Action> = self.actions.lock().unwrap().drain(..).collect();
        for action in actions {
            let notice = self.handle_hotkey(ctx, action);
            if self.config.notifications
                && let Some((text, on)) = notice
            {
                crate::platform::sys::flash(&text, on);
            }
        }
        if let Some(e) = self.hotkeys.as_ref().and_then(GlobalHotkeys::take_error) {
            // The desktop took none of them: push-to-talk would keep the microphone silent for good.
            self.set_push_to_talk(false);
            self.set_status(tr!("Atajos globales no disponibles: {}", "Global hotkeys unavailable: {}", e), None, true);
        }
        let unassigned = self.hotkeys.as_ref().map(GlobalHotkeys::take_unassigned).unwrap_or_default();
        let talks = &self.talk_bindings;
        if self.push_to_talk && !talks.is_empty() && talks.iter().all(|talk| unassigned.contains(talk)) {
            // The desktop gave them no key: nothing could ever let the microphone through.
            self.set_push_to_talk(false);
            self.talk_keyless = true;
            self.set_status(talk_without_a_key(), None, true);
        }
        if let Some(check) = &self.update_check {
            let result = match check.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(tr!("La búsqueda de actualizaciones se detuvo.", "The update check stopped.").to_owned())),
            };
            if let Some(result) = result {
                let manual = self.update_check.take().unwrap().manual;
                match result {
                    // The release being downloaded is the one installed; a check meanwhile changes nothing.
                    Ok(_) if matches!(self.updating, Updating::Downloading(_)) => {}
                    Ok(mut release) => {
                        // Only a copy where the installer put it can be updated by the installer.
                        if let Some(release) = &mut release
                            && !update::installed()
                        {
                            release.installer = None;
                        }
                        self.update_dialog = release.as_ref().is_some_and(|r| manual || self.config.skipped_version.as_ref() != Some(&r.version));
                        if manual && release.is_none() {
                            self.set_status(tr!("Tinycorder está actualizado.", "Tinycorder is up to date."), None, false);
                        } else if manual && self.status.as_ref().is_some_and(|s| s.text == tr!("Buscando actualizaciones…", "Checking for updates…")) {
                            // The dialog opens, and the status bar's link names the new version.
                            self.status = None;
                        }
                        self.update = release;
                        if matches!(self.updating, Updating::Failed(_)) {
                            self.updating = Updating::No;
                        }
                    }
                    Err(e) if manual => self.set_status(tr!("No se pudieron buscar actualizaciones: {}", "Could not check for updates: {}", e), None, true),
                    Err(_) => {} // An offline start-up check stays quiet.
                }
            }
        }
        if let Updating::Downloading(rx) = &self.updating
            && let Ok(result) = rx.try_recv()
        {
            self.updating = match result {
                // Started from a hotkey or the tray while downloading: closing would end it.
                Ok(_) if self.is_session_active() => Updating::Failed(
                    tr!("Detén la grabación y el búfer de repetición primero.", "Stop the recording and the replay buffer first.").to_owned(),
                ),
                Ok(msi) => {
                    #[cfg(windows)]
                    update::install_on_exit(msi);
                    #[cfg(not(windows))]
                    let _ = msi;
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    Updating::No
                }
                Err(e) => Updating::Failed(tr!("No se pudo descargar la actualización: {}", "Could not download the update: {}", e)),
            };
        }
        let commands: Vec<TrayCommand> = self.tray_commands.lock().unwrap().drain(..).collect();
        for command in commands {
            match command {
                // Settings applies a copy of the config taken when it opened, which a session started
                // now would not be in; stopping is fine.
                TrayCommand::ToggleRecording | TrayCommand::ToggleReplay if self.settings.is_some() && !self.is_session_active() => {
                    self.announce(failed(tr!("Cierra los ajustes para empezar.", "Close Settings to start.").into()));
                }
                TrayCommand::ToggleRecording => {
                    self.handle_tray(ctx, Action::ToggleRecording);
                    if self.starting.is_some() {
                        self.announce(Status { text: waiting_for_the_folder().into(), file: None, error: false });
                    }
                }
                TrayCommand::TogglePause => self.handle_tray(ctx, Action::TogglePause),
                TrayCommand::ToggleReplay => self.handle_tray(ctx, Action::ToggleReplay),
                TrayCommand::SaveReplay => self.handle_tray(ctx, Action::SaveReplay),
                TrayCommand::Screenshot => self.handle_tray(ctx, Action::Screenshot),
                TrayCommand::Show => self.show_window(ctx),
                TrayCommand::Exit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.track_window_place(ctx);
        // On a virtual screen, or in a remote session, captures are all anyone sees of the window.
        #[cfg(windows)]
        {
            let screen = self.native_window.map(crate::platform::sys::screen_of);
            if screen != self.screen {
                self.screen = screen;
                self.apply_capture_visibility();
            }
        }
        // Minimize to tray: the window stays minimized (a hidden window would stop eframe from
        // handling hotkeys and tray clicks) and only loses its taskbar button.
        let minimized = ctx.input(|i| i.viewport().minimized);
        // If creating the tray icon failed, the taskbar must still offer a way back.
        let to_tray = (self.config.minimize_to_tray || self.closed_to_tray) && self.tray.is_some();
        if to_tray && !self.hidden && minimized == Some(true) {
            self.set_taskbar_button(false);
            self.hidden = true;
        } else if self.hidden && (!to_tray || minimized == Some(false)) {
            // Restored some other way (e.g. Alt+Tab), or no longer minimizing to the tray.
            self.set_taskbar_button(true);
            self.hidden = false;
        }
        if minimized == Some(false) {
            self.closed_to_tray = false;
        }
        let state = TrayState {
            recording: self.is_recording(),
            can_pause: self.is_live(),
            paused: self.is_paused(),
            replay: self.is_replaying(),
            can_save_replay: self.can_save_replay(),
            saving: matches!(self.rec, RecState::Saving(_)),
            language: i18n::current(),
        };
        if let Some(tray) = &mut self.tray {
            tray.update(state);
        }

        if let RecState::Saving(rx) = &self.rec
            && let Ok(result) = rx.try_recv()
        {
            self.rec = RecState::Idle;
            // Before the status: if the source is gone, its error must not hide where the file went.
            self.restart_preview(ctx);
            self.preview_after_saving = true;
            // Said again: why the recording is shorter than expected must not go with "saving…".
            let stopped = self.capture_error.take();
            match result {
                Ok(path) => {
                    self.config.recording_finished(&path);
                    // Shown with where the file is, which is no error.
                    if let Some(e) = &stopped {
                        self.keep_error(&format!("Capture stopped, recording saved: {e}"));
                    }
                    let name = file_name(&path);
                    let msg = match stopped {
                        Some(e) => tr!("La captura se detuvo: {}. Grabación guardada: {}", "Capture stopped: {}. Recording saved: {}", e, name),
                        None => tr!("Grabación guardada: {}", "Recording saved: {}", name),
                    };
                    self.announce(saved(msg, path));
                }
                Err(e) => {
                    let e = stopped.filter(|stopped| *stopped != e).map(|stopped| format!("{stopped}; {e}")).unwrap_or(e);
                    self.announce(failed(tr!("Error al guardar la grabación: {}", "Error saving the recording: {}", e)));
                }
            }
        }

        self.repair_recordings();
        let (done, running) = std::mem::take(&mut self.jobs).into_iter().partition(JoinHandle::is_finished);
        self.jobs = running;
        // A recording saved while the replay buffer goes on, a replay or a screenshot. Errors
        // last: a file saved at the same moment must not hide them.
        let mut statuses: Vec<Status> = done.into_iter().filter_map(|job| job.join().ok()).collect();
        statuses.sort_by_key(|s| s.error);
        for status in statuses {
            if let Some(path) = &status.file {
                self.config.recording_finished(path);
                self.kept_replay.take_if(|kept| kept.saved.load(Ordering::Acquire));
            }
            self.announce(status);
        }
        // After the hotkeys and the tray, as a second press meant to start it would stop it, and after
        // the files saved, which must not hide why it did not start.
        self.start_waiting_recording(ctx);

        // An encoder that failed ends the session, replay buffer included: nothing more would be
        // encoded. A recording that cannot be written (its folder, a full disk) is stopped now,
        // not when the user stops it, so the error shows right away.
        if let RecState::Active { session, recording, .. } = &self.rec {
            let outputs = session.shared.outputs.lock().unwrap();
            if let Some(e) = outputs.encoder_error().map(str::to_owned) {
                drop(outputs);
                return self.stop_session(ctx, StopReason::EncoderFailed(e));
            }
            if recording.is_some() && outputs.failed() {
                drop(outputs);
                return self.stop_recording(ctx);
            }
        }
        if self.active_session().is_some_and(Session::is_finished) {
            return self.stop_session(ctx, StopReason::Ended);
        }
        if self.preview.as_ref().is_some_and(Session::is_finished) {
            let preview = self.preview.take().expect("checked");
            #[cfg(target_os = "macos")]
            let by_user = preview.stopped_by_user();
            #[cfg(not(target_os = "macos"))]
            let by_user = false;
            let started = preview.shared.frames.load(Ordering::Relaxed) > 0;
            if started {
                self.preview_after_saving = false;
            }
            let (_, error) = preview.stop();
            #[cfg(target_os = "macos")]
            if started || by_user {
                self.display_back = None;
            }
            match error {
                Some(_) if !by_user && (retry_display(self.selected, self.display_retried) || self.config.camera_only() && not_just_tried(self.display_retried)) => {
                    self.display_retried = Some(Instant::now());
                    self.restart_preview(ctx);
                }
                Some(e) => {
                    // On macOS a capture that cannot start says so a moment later: where the
                    // recording just made went stays in sight.
                    let after_saving = std::mem::take(&mut self.preview_after_saving);
                    let shown = self.status.take_if(|s| after_saving && !started && !s.error);
                    self.source_lost(tr!("No se pudo capturar la fuente: {}", "Could not capture the source: {}", e));
                    // Back, but not to be captured yet: looked for again.
                    #[cfg(target_os = "macos")]
                    if let (Some(back), Some(said)) = (self.display_back.take(), self.source_lost_said.clone()) {
                        self.display_gone = Some(DisplayGone { next: Instant::now() + Duration::from_secs(5), said, ..back });
                    }
                    if shown.is_some() {
                        self.status = shown;
                    }
                }
                #[cfg(not(target_os = "linux"))]
                None if matches!(self.selected, Some(SourceId::Window(w)) if capture::window_open(w)) => self.source_lost(
                    if cfg!(target_os = "macos") {
                        tr!("macOS dejó de capturar esta ventana. Usa Captura de pantalla.", "macOS stopped capturing this window. Use Display Capture instead.")
                    } else {
                        tr!("Windows dejó de capturar esta ventana. Usa Captura de pantalla.", "Windows stopped capturing this window. Use Display Capture instead.")
                    }
                    .into(),
                ),
                // Its window was closed: a new one of the same name is looked for.
                #[cfg(not(target_os = "linux"))]
                None if matches!(self.selected, Some(SourceId::Window(_))) => self.restart_preview(ctx),
                None => self.source_lost(source_gone().into()),
            }
        }
        if self.window_gone.as_ref().is_some_and(|w| Instant::now() >= w.next) && self.preview.is_none() {
            self.restart_preview(ctx);
        }
        #[cfg(not(target_os = "linux"))]
        self.follow_display(ctx);
        self.camera_ended();
        self.audio_ended();
        self.cpu.update();
        let recording = matches!(self.rec, RecState::Active { recording: Some(_), .. });
        self.disk.update(recording.then_some(self.config.output_dir.as_path()));
        if let Some(problem) = self.folder_error.as_ref().and_then(|error| error.try_recv().ok()) {
            self.set_status(problem, None, true);
        }
    }

    /// `with_screen`: a new picture of the screen goes on screen in this pass.
    fn update_camera_texture(&mut self, ctx: &egui::Context, with_screen: bool) {
        // One recorded by itself is the preview's own picture.
        let Some(camera) = self.camera.as_ref().filter(|_| !self.config.camera_only()) else { return };
        // Not drawn while the preview is disabled; it catches up when enabled again.
        if !self.config.preview && !self.picking_region {
            return;
        }
        let seq = camera.shared.seq.load(Ordering::Relaxed);
        if self.camera_seq == Some(seq) {
            return;
        }
        let Some(frame) = camera.shared.latest.lock().unwrap().clone() else {
            // The camera stopped: its last picture goes.
            self.camera_seq = Some(seq);
            self.camera_texture = None;
            return;
        };
        // At the preview's rate, like the screen's picture, not the camera's 30 a second, however
        // often the window is drawn for other reasons (sound in the meters, the mouse).
        let now = Instant::now();
        let due = self.camera_texture.is_some().then_some(self.camera_due);
        let Some(due) = camera_picture_now(due, now, with_screen, preview_interval(self.config.preview_fps)) else { return };
        self.camera_due = due;
        // Told now, not at the next pass: `logic` ran before this, with the due time just passed.
        camera.shared.want_picture_at(Some(self.camera_due));
        self.camera_seq = Some(seq);
        let image = camera_image(&frame);
        match &mut self.camera_texture {
            Some(t) => t.set(image, TextureOptions::LINEAR),
            None => self.camera_texture = Some(ctx.load_texture("camera", image, TextureOptions::LINEAR)),
        }
    }

    /// Whether a new picture of the screen went on screen.
    fn update_texture(&mut self, ctx: &egui::Context) -> bool {
        let Some(session) = self.active_session().or(self.preview.as_ref()) else { return false };
        let (seq, image) = {
            let guard = session.shared.preview.lock().unwrap();
            let Some(frame) = guard.as_ref() else { return false };
            if self.texture_seq == Some(frame.seq) && self.texture.is_some() {
                return false;
            }
            // Preview pictures are opaque, so as premultiplied they are the same pixels, without
            // egui's per-pixel look at the alpha.
            (frame.seq, egui::ColorImage::from_rgba_premultiplied(frame.size, &frame.rgba))
        };
        self.texture_seq = Some(seq);
        match &mut self.texture {
            Some(t) => t.set(image, TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("preview", image, TextureOptions::LINEAR)),
        }
        true
    }

    fn open_settings(&mut self) {
        self.refresh_devices();
        self.settings = Some(SettingsDialog { draft: self.config.clone(), page: SettingsPage::General, capturing: None });
        self.sync_hotkeys();
    }

    fn apply_settings(&mut self, new: Config) {
        let old = self.config.clone();
        // Only Settings' fields come from its draft. Hotkeys and completed jobs can change
        // the live mute and recording state while the dialog is open.
        let c = &mut self.config;
        c.output_dir = typed_output_dir(new.output_dir, &c.output_dir);
        c.language = new.language;
        c.minimize_to_tray = new.minimize_to_tray;
        c.close_to_tray = new.close_to_tray;
        c.notifications = new.notifications;
        c.copy_screenshots = new.copy_screenshots;
        c.check_updates = new.check_updates;
        c.hide_from_capture = new.hide_from_capture;
        c.quality = new.quality;
        c.replay_seconds = new.replay_seconds;
        c.system_audio = new.system_audio;
        c.system_device = new.system_device;
        c.mic = new.mic;
        c.mic_device = new.mic_device;
        c.mic_denoise = new.mic_denoise;
        c.separate_audio_tracks = new.separate_audio_tracks;
        c.resolution = new.resolution;
        c.fps = new.fps;
        c.preview_fps = new.preview_fps;
        c.hotkeys = new.hotkeys;
        c.hotkeys.move_seconds_up();
        let c = &self.config;
        // Also when a chosen device was plugged in or out since its input started.
        let system_changed =
            (old.system_audio, &old.system_device) != (c.system_audio, &c.system_device) || on_other_device(&self.system, self.system_device());
        let mic_changed = (old.mic, &old.mic_device) != (c.mic, &c.mic_device) || on_other_device(&self.mic, connected(&c.mic_device, &self.mic_devices));
        if old.language != c.language {
            if let Some(warning) = apply_language(&self.ctx, c.language, crate::platform::sys::ui_fonts(), crate::platform::sys::cjk_font) {
                self.set_status(warning, None, true);
            }
            // Source names are translated ("Pantalla 1" / "Display 1").
            let saved = self.on_saved_source();
            self.refresh_source_list();
            // A window may not be listed now (on another virtual desktop); its name is no word of ours.
            if saved && let Some(source) = self.selected_source() {
                self.config.source_label = Some(source.label.clone());
            }
        }
        // OK also tries again a device that failed, when no session reads it.
        let active = self.is_session_active();
        if restart_on_ok(system_changed, input_failed(&self.system), active) {
            self.restart_input(InputKind::System);
        }
        if restart_on_ok(mic_changed, input_failed(&self.mic), active) {
            self.restart_input(InputKind::Microphone);
        }
        if let Some(mic) = &self.mic {
            mic.shared.set_denoise(self.config.mic_denoise);
        }
        self.apply_capture_visibility();
        // A recording keeps its preview rate until it stops.
        if old.preview_fps != self.config.preview_fps {
            let ctx = self.ctx.clone();
            self.restart_preview(&ctx);
        }
        if let Err(e) = self.config.save() {
            let text = tr!("No se pudieron guardar los ajustes: {}", "Could not save the settings: {}", e);
            self.settings_error = Some(text.clone());
            self.set_status(text, None, true);
        }
    }

    /// Saves the settings once a second when they changed (a volume, a mute, the region…):
    /// signing out or shutting down Windows ends Tinycorder without its exit, which saved them.
    fn save_changed_settings(&mut self) {
        if self.settings_checked.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.settings_checked = Instant::now();
        let Ok(now) = serde_json::to_string(&self.config) else { return };
        if now != self.saved_settings && self.config.save().is_ok() {
            self.saved_settings = serde_json::to_string(&self.config).unwrap_or(now);
            // The error is no longer true; another message shown since stays.
            if let Some(text) = self.settings_error.take()
                && self.status.as_ref().is_some_and(|status| status.text == text)
            {
                self.status = None;
            }
        }
    }

    /// Registers the configured hotkeys, reporting the ones another application already uses.
    fn bind_hotkeys(&mut self) {
        self.hotkeys_bound = true;
        let Some(hotkeys) = &mut self.hotkeys else { return };
        let (bindings, actions) = hotkey_bindings(&self.config.hotkeys);
        // Before they are registered: a press of a new one must not be read as the old list's.
        *self.bound_actions.lock().unwrap() = actions.clone();
        let failed = hotkeys.bind(&bindings);
        self.talk_bindings = registered_talks(&bindings, &actions, &failed);
        self.set_push_to_talk(!self.talk_bindings.is_empty());
        if !failed.is_empty() {
            let list = failed.join(", ");
            self.set_status(tr!("Atajos no disponibles (¿los usa otra aplicación?): {}", "Hotkeys unavailable (used by another application?): {}", list), None, true);
        }
    }

    fn unbind_hotkeys(&mut self) {
        self.hotkeys_bound = false;
        if let Some(hotkeys) = &mut self.hotkeys {
            hotkeys.unbind();
        }
        self.set_push_to_talk(false);
    }

    /// Turns push-to-talk on or off; either way it starts with its hotkey up, as a release
    /// after the hotkeys changed is never told.
    fn set_push_to_talk(&mut self, on: bool) {
        self.push_to_talk = on;
        self.talk_keyless = false;
        self.talking = [false; 2];
        self.apply_mic_gain();
    }

    /// While Settings is open the global hotkeys are let go: registered combinations never reach
    /// the window, so they could not be typed again. But not while a recording or the replay
    /// buffer runs, which locks every setting: Stop and Pause must still work from a game.
    fn sync_hotkeys(&mut self) {
        let wanted = hotkeys_wanted(self.settings.is_some(), self.is_session_active());
        if wanted != self.hotkeys_bound {
            if wanted {
                self.bind_hotkeys();
            } else {
                self.unbind_hotkeys();
            }
        }
    }

    fn apply_capture_visibility(&self) {
        if let Some(window) = self.native_window {
            crate::platform::sys::exclude_from_capture(window, self.config.hide_from_capture);
        }
    }

    // ------------------------------------------------------------------ main window

    fn menu_bar(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr!("Archivo", "File"), |ui| {
                if ui.button(tr!("Hacer captura de pantalla", "Take Screenshot")).clicked() {
                    self.take_screenshot(ui.ctx());
                    ui.close();
                }
                if ui.button(tr!("Mostrar grabaciones", "Show Recordings")).clicked() {
                    self.show_recordings(ui.ctx());
                    ui.close();
                }
                if ui.button(tr!("Ajustes", "Settings")).clicked() {
                    self.open_settings();
                    ui.close();
                }
                // Its dialog holds the window up: no hotkey would stop a recording meanwhile.
                let idle = matches!(self.rec, RecState::Idle);
                if ui.add_enabled(idle, Button::new(tr!("Exportar ajustes…", "Export Settings…"))).clicked() {
                    ui.close();
                    self.export_settings(frame);
                }
                ui.separator();
                if ui.button(tr!("Salir", "Exit")).clicked() {
                    self.quitting = true;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button(tr!("Ayuda", "Help"), |ui| {
                if cfg!(windows) {
                    let label = if self.update_check.is_some() {
                        tr!("Buscando actualizaciones…", "Checking for updates…")
                    } else {
                        tr!("Buscar actualizaciones…", "Check for updates…")
                    };
                    if ui.add_enabled(!matches!(self.updating, Updating::Downloading(_)), Button::new(label)).clicked() {
                        self.check_for_updates(ui.ctx(), true);
                        ui.close();
                    }
                }
                // Both open the same dialog, whose button goes on to the report.
                for name in [tr!("Reportar un error", "Report a bug"), tr!("Diagnóstico…", "Diagnostics…")] {
                    if ui.button(name).on_hover_text(diagnostics_hint()).clicked() {
                        self.open_diagnostics(ui.ctx());
                        ui.close();
                    }
                }
                ui.separator();
                ui.label(RichText::new(concat!("Tinycorder ", env!("CARGO_PKG_VERSION"))).small().color(TEXT_MUTED));
            });
        });
    }

    /// Whether Stretch to 16:9 applies to a frame of `size` from `session`: the checkbox is
    /// on, no region is set or being picked, and, while recording, the frame is the size the
    /// recording was set up for. The preview and the screenshot use the same check, as the
    /// recording does, except on Linux with a GPU, where a resized window stays stretched.
    /// Never on macOS, whose recordings do not stretch yet.
    fn stretch_applies(&self, session: Option<&Session>, size: Option<(u32, u32)>) -> bool {
        !cfg!(target_os = "macos")
            && self.config.stretches()
            && self.config.recorded_region().is_none()
            && !self.picking_region
            && session.and_then(Session::recorded_area).is_none_or(|area| {
                size.is_some_and(|s| (s.0 & !1, s.1 & !1) == area)
            })
    }

    /// Tab stops at the preview only while Enter does something there: it places a vertical region.
    fn preview_sense(&self) -> Sense {
        if self.picking_region && self.picking_vertical { Sense::click_and_drag() } else { Sense::CLICK | Sense::DRAG }
    }

    fn preview_area(&mut self, ui: &mut egui::Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), self.preview_sense());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tr!("Vista previa", "Preview")));
        let (source, stretch) = {
            let session = self.active_session().or(self.preview.as_ref());
            let source = session.and_then(Session::source_size);
            // Stretch to 16:9 shows the source filling the frame, as the recording will; a
            // region is pixel-exact and keeps the source shape, and one being picked is drawn
            // on the source as it is, so the picked region is in source pixels. While
            // recording, the stretch applies only while the frame is the size the recording
            // was set up for, as the recording does: a window resized during the recording
            // is shown as without Stretch (on Linux with a GPU the recording keeps stretching).
            let stretch = self.stretch_applies(session, source);
            (source, stretch)
        };
        let preview_source = if stretch {
            source.map(|s| crate::config::canvas_size(true, s))
        } else {
            source
        };
        let mut screenshot = false;
        response.context_menu(|ui| {
            if ui.button(tr!("Hacer captura de pantalla", "Take Screenshot")).clicked() {
                screenshot = true;
                ui.close();
            }
            if ui.checkbox(&mut self.config.preview, tr!("Habilitar vista previa", "Enable Preview")).clicked() {
                ui.close();
            }
        });
        if screenshot {
            self.take_screenshot(ui.ctx());
        }
        let painter = ui.painter_at(rect);
        let picture = self.texture.as_ref().map(|t| t.resolution());
        let (canvas, _) = preview_canvas(rect, ui.ctx().pixels_per_point(), preview_source, picture);
        // The capture thread makes the preview from the raw frame, so ask for the width the
        // source is drawn at, not the stretched width: for a narrow source the stretched
        // width asks it to read back and downscale up to three times more pixels than are
        // drawn. (Without Stretch the two widths are the same.)
        let (_, source_pixels) = preview_canvas(rect, ui.ctx().pixels_per_point(), source, picture);
        if let Some(session) = self.active_session().or(self.preview.as_ref()) {
            session.shared.preview_width.store(source_pixels.min(MAX_TEXTURE_SIDE), Ordering::Relaxed);
        }
        painter.rect_filled(canvas, 0.0, Color32::BLACK);
        // Around the picture, never on it: that it is being recorded, or paused.
        if self.is_live() {
            let color = if self.is_paused() { YELLOW } else { RED };
            // Whole pixels, or it would be blurred: one, two from a scale of 200 % on.
            let ppp = ui.ctx().pixels_per_point();
            let line = Stroke::new(ppp.floor().max(1.0) / ppp, color);
            ui.painter().rect_stroke(canvas, 0.0, line, egui::StrokeKind::Outside);
        }
        if !self.config.preview && !self.picking_region && self.has_source() {
            let msg = tr!("Vista previa desactivada · clic derecho para activarla", "Preview disabled · right-click to enable it");
            painter.text(canvas.center(), Align2::CENTER_CENTER, msg, FontId::proportional(15.0), TEXT_MUTED);
            return;
        }
        match &self.texture {
            Some(texture) => {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(texture.id(), canvas, uv, Color32::WHITE);
            }
            // Nothing to show yet: the first thing to do is right there.
            None if !self.has_source() => {
                let text = RichText::new(format!("+  {}", tr!("Añadir fuente", "Add Source"))).size(15.0).color(Color32::WHITE);
                let button = Button::new(text).fill(PRIMARY).min_size(vec2(170.0, 38.0));
                let place = Rect::from_center_size(canvas.center(), vec2(canvas.width().min(400.0), 38.0));
                let mut area = ui.new_child(egui::UiBuilder::new().max_rect(place).layout(Layout::top_down(Align::Center)));
                let (add, menu) = egui::containers::menu::MenuButton::from_button(button).ui(&mut area, |ui| self.add_source_menu(ui));
                if add.clicked() {
                    self.refresh_add_menu();
                }
                if let Some(choice) = menu.and_then(|m| m.inner) {
                    self.add_source(ui.ctx(), choice);
                }
                return;
            }
            None => {}
        }
        let Some(source) = source.filter(|_| self.texture.is_some()) else { return };
        let area = self.config.recorded_region().and_then(|r| r.fit(source));
        // The frame the recording is on: the region, or the whole source stretched to 16:9.
        let frame = preview_source.unwrap_or(source);
        let camera = self.overlay().zip(self.camera_texture.as_ref().map(|t| (t.id(), t.resolution())));
        if let Some((place, (texture, size))) = camera
            && !self.picking_region
        {
            // The overlay sits in the recorded area, at the recording's size: the region, or
            // the whole frame. Placed on the source, the stretch would squash it and move it,
            // while the recording places it on the frame.
            let area = area.unwrap_or(Region { x: 0, y: 0, width: frame.0, height: frame.1 });
            let at = camera::overlay_rect((area.width, area.height), (size[0] as u32, size[1] as u32), place);
            let rect = region_rect(Region { x: area.x + at.0, y: area.y + at.1, width: at.2, height: at.3 }, canvas, frame);
            painter.image(texture, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            self.move_camera(ui, &painter, rect, at, (area.width, area.height), frame.0 as f32 / canvas.width());
        }
        if self.picking_region {
            self.pick_region(ui, &response, &painter, canvas, source);
        } else if let Some(region) = area {
            outline_region(&painter, canvas, region_rect(region, canvas, source));
        }
    }

    /// Drag the webcam on the preview to move it, or its corner to resize it. `at` is where it is
    /// on the recorded `area` (pixels), drawn at `rect`; `scale` is pixels per point.
    fn move_camera(&mut self, ui: &egui::Ui, painter: &egui::Painter, rect: Rect, at: PixelRect, area: (u32, u32), scale: f32) {
        let id = ui.scope_id().with("camera overlay");
        // Not `Sense::drag()`, which Tab stops at: only the mouse can move them.
        let body = ui.interact(rect, id, Sense::DRAG);
        let handle = Rect::from_center_size(rect.max, vec2(12.0, 12.0));
        let corner = ui.interact(handle, id.with("corner"), Sense::DRAG);
        let resizing = corner.hovered() || corner.dragged();
        if body.drag_started() || corner.drag_started() {
            self.camera_drag = Some(CameraDrag { from: at, resize: corner.drag_started(), moved: egui::Vec2::ZERO });
        }
        let mut moved_to = None;
        if let Some(drag) = &mut self.camera_drag {
            drag.moved += body.drag_delta() + corner.drag_delta();
            let place = drag.place(area, drag.moved * scale);
            if let Some(camera) = &mut self.config.camera {
                camera.place = place;
                moved_to = Some(place);
            }
            if body.drag_stopped() || corner.drag_stopped() || !(body.dragged() || corner.dragged()) {
                self.camera_drag = None;
            }
        }
        // While recording or with the replay buffer on, the webcam moves there too.
        if let Some(place) = moved_to
            && let Some(session) = self.active_session()
            && let Some(encoder) = session.shared.encoder.lock().unwrap().as_ref()
        {
            encoder.set_overlay_place(place);
        }
        if resizing || self.camera_drag.as_ref().is_some_and(|d| d.resize) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
        } else if body.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if body.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if body.hovered() || resizing || self.camera_drag.is_some() {
            painter.rect_stroke(rect, 0.0, Stroke::new(1.5, PRIMARY_LIGHT), egui::StrokeKind::Inside);
            painter.rect_filled(handle.shrink(2.0), 1.0, PRIMARY_LIGHT);
        }
        body.on_hover_text(tr!("Arrastra para mover la cámara; arrastra su esquina para cambiar el tamaño", "Drag to move the camera; drag its corner to resize it"));
    }

    /// Drag on the preview to choose the region to record; Escape cancels.
    fn pick_region(&mut self, ui: &egui::Ui, response: &egui::Response, painter: &egui::Painter, canvas: Rect, source: (u32, u32)) {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            (self.picking_region, self.region_drag) = (false, None);
            return;
        }
        let pointer = response.interact_pointer_pos();
        // From where the button went down: a drag is told only once the pointer has moved a little.
        if response.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin()).or(pointer)
        {
            self.region_drag = Some((p, p));
        }
        if let (Some(drag), Some(p)) = (&mut self.region_drag, pointer) {
            drag.1 = p;
        }
        if self.picking_vertical {
            self.pick_vertical_region(response, painter, canvas, source);
            return;
        }
        match self.region_drag {
            Some((start, end)) => {
                let selection = Rect::from_two_pos(start, end).intersect(canvas);
                outline_region(painter, canvas, selection);
                if response.drag_stopped() {
                    self.finish_region(picked_region(self.config.region, selection, canvas, source));
                }
            }
            None => {
                painter.rect_filled(canvas, 0.0, Color32::from_black_alpha(90));
                let hint = tr!("Arrastra para elegir la región que se grabará · Esc para cancelar", "Drag to choose the region to record · Esc to cancel");
                painter.text(canvas.center(), Align2::CENTER_CENTER, hint, FontId::proportional(15.0), Color32::WHITE);
            }
        }
    }

    /// A 9:16 frame as tall as the source goes with the pointer: a click puts it there, a drag
    /// draws a smaller one.
    fn pick_vertical_region(&mut self, response: &egui::Response, painter: &egui::Painter, canvas: Rect, source: (u32, u32)) {
        let drawn = self.region_drag.and_then(|(start, end)| drawn_vertical_region(start, end, canvas, source));
        let at = response.interact_pointer_pos().or(response.hover_pos()).unwrap_or(canvas.center());
        let region = drawn.or_else(|| whole_vertical_region(at, canvas, source));
        if let Some(region) = region {
            outline_region(painter, canvas, region_rect(region, canvas, source));
        }
        if response.drag_stopped() || response.clicked() {
            self.finish_region(region.or(self.config.region));
            return;
        }
        let hint = tr!("Clic para colocarla · Arrastra para hacerla más pequeña · Esc para cancelar", "Click to place it · Drag for a smaller one · Esc to cancel");
        let text = painter.layout(hint.to_owned(), FontId::proportional(15.0), Color32::WHITE, canvas.width() - 40.0);
        let pill = Align2::CENTER_BOTTOM.anchor_size(canvas.center_bottom() - vec2(0.0, 16.0), text.size() + vec2(24.0, 12.0));
        painter.rect_filled(pill, 6.0, Color32::from_black_alpha(200));
        painter.galley(pill.min + vec2(12.0, 6.0), text, Color32::WHITE);
    }

    /// Records only `region` from now on, and ends choosing it.
    fn finish_region(&mut self, region: Option<Region>) {
        self.config.region = region;
        // The source it was drawn on, which may be there instead of the saved one.
        if region.is_some()
            && let Some(label) = self.selected_source().map(|s| s.label.clone())
        {
            (self.config.source_label, self.config.absent_region) = (Some(label), None);
        }
        (self.picking_region, self.region_drag) = (false, None);
    }

    fn docks(&mut self, ui: &mut egui::Ui) {
        let gap = 4.0;
        let width = ui.available_width() - gap * 2.0;
        let height = ui.available_height();
        // In a small window the controls keep room for their texts.
        let controls = (width * 0.26).max(264.0);
        let sources = (width - controls) * 0.4;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            dock(ui, tr!("Fuentes", "Sources"), vec2(sources, height), self, Self::add_source_button, Self::sources_dock);
            dock(ui, tr!("Mezclador de audio", "Audio Mixer"), vec2(width - controls - sources, height), self, Self::mixer_warning, Self::mixer_dock);
            dock(ui, tr!("Controles", "Controls"), vec2(controls, height), self, |_, _| (), Self::controls_dock);
        });
    }

    /// The + menu of the Sources dock, also opened from the empty preview: what was chosen in it.
    fn add_source_menu(&self, ui: &mut egui::Ui) -> Option<AddChoice> {
        let mut chosen = None;
        // Without the Screen Recording permission nothing can be listed: say why,
        // rather than show empty menus.
        #[cfg(target_os = "macos")]
        if let (_, Some(e)) = capture::listing() {
            ui.set_max_width(320.0);
            ui.label(RichText::new(e).color(TEXT_MUTED));
            ui.separator();
        }
        // On Linux only an X11 desktop lists its screens; the portal's dialog is the other way.
        let monitors: Vec<&Source> = self.sources.iter().filter(|s| matches!(s.id, SourceId::Monitor(_))).collect();
        if cfg!(not(target_os = "linux")) || !monitors.is_empty() {
            icon_menu(ui, Icon::Display, tr!("Captura de pantalla", "Display Capture"), |ui| {
                for s in monitors {
                    if ui.button(&s.label).clicked() {
                        chosen = Some(AddChoice::Source(s.id));
                    }
                }
            });
        }
        // The portal's dialog lets the user pick the screen or window.
        #[cfg(target_os = "linux")]
        if ui.button(tr!("Captura de pantalla o ventana…", "Screen or Window Capture…")).clicked() {
            capture::forget_choice();
            chosen = Some(AddChoice::Source(SourceId::Portal));
        }
        #[cfg(not(target_os = "linux"))]
        icon_menu(ui, Icon::Window, tr!("Captura de ventana", "Window Capture"), |ui| {
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for s in self.sources.iter().filter(|s| matches!(s.id, SourceId::Window(_))) {
                    if called(ui.add(egui::Button::new(&s.label).truncate()).on_hover_text(&s.label), || s.label.clone(), "").clicked() {
                        chosen = Some(AddChoice::Source(s.id));
                    }
                }
            });
        });
        #[cfg(not(target_os = "linux"))]
        icon_menu(ui, Icon::Speaker, tr!("Captura de audio de aplicación", "Application Audio Capture"), |ui| {
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for app in &self.audio_apps {
                    let text = format!("{}  ·  {}", app.exe, app.title);
                    if called(ui.add(egui::Button::new(&text).truncate()).on_hover_text(&text), || text.clone(), "").clicked() {
                        chosen = Some(AddChoice::AppAudio(app.exe.clone()));
                    }
                }
            });
        });
        icon_menu(ui, Icon::Camera, tr!("Dispositivo de captura de vídeo", "Video Capture Device"), |ui| {
            if self.cameras.is_empty() {
                ui.label(RichText::new(tr!("No se ha encontrado ninguna cámara", "No camera found")).color(TEXT_MUTED));
            }
            for device in &self.cameras {
                if ui.button(&device.name).clicked() {
                    chosen = Some(AddChoice::Camera(device.clone()));
                }
            }
        });
        chosen
    }

    /// Windows come and go; the + menu lists them again each time it opens.
    fn refresh_add_menu(&mut self) {
        self.refresh_source_list();
        self.cameras = camera::list_devices();
        self.audio_apps = capture::list_audio_apps();
    }

    fn add_source(&mut self, ctx: &egui::Context, choice: AddChoice) {
        match choice {
            AddChoice::Source(id) => self.select_source(ctx, id),
            AddChoice::AppAudio(exe) => {
                self.config.app_audio = Some(exe);
                self.restart_app_audio();
            }
            AddChoice::Camera(device) => {
                // Another camera goes where the last one was.
                let (place, only) = self.config.camera.as_ref().map_or_else(Default::default, |c| (c.place, c.only));
                self.set_camera(ctx, Some(CameraConfig { device: device.id, name: device.name, place, only }));
            }
        }
    }

    /// The button of the Sources dock's title that adds one; not while recording, which locks them.
    fn add_source_button(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(!matches!(self.rec, RecState::Active { .. }), |ui| {
            let text = RichText::new(format!("+  {}", tr!("Añadir fuente", "Add Source"))).size(12.5).color(LINK);
            let button = Button::new(text).fill(Color32::TRANSPARENT).min_size(vec2(0.0, 22.0));
            let (add, menu) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| self.add_source_menu(ui));
            if add.clicked() {
                self.refresh_add_menu();
            }
            if let Some(choice) = menu.and_then(|m| m.inner) {
                self.add_source(ui.ctx(), choice);
                ui.close();
            }
        });
    }

    /// The screen's or window's row, with its options on a click; false if there is none.
    fn source_row(&mut self, ui: &mut egui::Ui, recording: bool) -> bool {
        let ctx = ui.ctx().clone();
        let Some(source) = self.selected_source() else { return false };
        let (kind, icon) = match source.id {
            SourceId::Monitor(_) => (tr!("Captura de pantalla", "Display Capture"), Icon::Display),
            SourceId::Window(_) => (tr!("Captura de ventana", "Window Capture"), Icon::Window),
            #[cfg(target_os = "linux")]
            SourceId::Portal => (tr!("Captura de pantalla o ventana", "Screen or Window Capture"), Icon::Display),
        };
        // A window's program goes below its title, which is often too long to show in full.
        let app = window_app(&source.label).filter(|_| matches!(source.id, SourceId::Window(_)));
        let name = app.and_then(|app| source.label.strip_suffix(app)?.strip_suffix(" — ")).unwrap_or(&source.label);
        let region = self.config.region.map(|r| format!("{} {}×{}", tr!("región", "region"), r.width, r.height));
        let below = [Some(kind), region.as_deref(), app].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
        // Each source's options on a click; none while recording, which locks them.
        let row = list_row(ui, icon, name, &below, ROW, !recording);
        if !recording {
            row_menu(&row, |ui| {
                if ui.checkbox(&mut self.config.cursor, tr!("Capturar el cursor", "Capture Cursor")).changed() {
                    self.restart_preview(&ctx);
                }
                // One checkbox: stretch a narrower source to the 16:9 frame.
                // A single global value, it stays
                // on when the source changes. The stretch is only applied when drawing,
                // so a repaint is enough, no restart of the preview. Not on macOS
                // yet, whose recordings do not stretch.
                #[cfg(not(target_os = "macos"))]
                if ui.checkbox(&mut self.config.stretch_16_9, tr!("Estirar a 16:9", "Stretch to 16:9")).changed() {
                    ctx.request_repaint();
                }
                ui.separator();
                if ui.button(tr!("Seleccionar región…", "Select Region…")).clicked() {
                    (self.picking_region, self.picking_vertical) = (true, false);
                    ui.close();
                }
                let vertical = tr!("Región vertical 9:16…", "Vertical Region 9:16…");
                if ui.button(vertical).on_hover_text(tr!("Para TikTok, Shorts, Reels…", "For TikTok, Shorts, Reels…")).clicked() {
                    (self.picking_region, self.picking_vertical) = (true, true);
                    ui.close();
                }
                let whole = Button::new(tr!("Grabar toda la fuente", "Record Whole Source"));
                if ui.add_enabled(self.config.region.is_some(), whole).clicked() {
                    self.config.region = None;
                    ui.close();
                }
            });
        }
        true
    }

    fn sources_dock(&mut self, ui: &mut egui::Ui) {
        let recording = matches!(self.rec, RecState::Active { .. });
        let ctx = ui.ctx().clone();
        ui.spacing_mut().item_spacing.y = 6.0;
        // A camera recorded by itself has only its own row: the screen is not recorded.
        let only = self.config.camera_only();
        if !only && !self.source_row(ui, recording) {
            ui.label(RichText::new(tr!("No hay ninguna fuente. Pulsa + para añadir una.", "No sources. Press + to add one.")).color(TEXT_MUTED));
            return;
        }
        if let Some(exe) = self.config.app_audio.clone() {
            let running = self.app_audio.is_some();
            let below = if running { tr!("Captura de audio de aplicación", "Application Audio Capture") } else { tr!("No se está ejecutando", "Not running") };
            let row = list_row(ui, Icon::Speaker, &exe, below, CARD, !recording);
            if !recording {
                row_menu(&row, |ui| {
                    if ui.button(tr!("Quitar audio de aplicación", "Remove Application Audio")).clicked() {
                        self.config.app_audio = None;
                        self.restart_app_audio();
                        ui.close();
                    }
                });
            }
        }
        if let Some(name) = self.config.camera.as_ref().map(|c| c.name.clone()) {
            let error = self.camera.as_ref().and_then(|c| c.shared.error.lock().unwrap().clone());
            let below = tr!("Dispositivo de captura de vídeo", "Video Capture Device");
            let mut row = list_row(ui, Icon::Camera, &name, below, if only { ROW } else { CARD }, !recording);
            if let Some(e) = error {
                let error = tr!("Error de la cámara: {}", "Camera error: {}", e);
                describe(&row, &error);
                row = row.on_hover_text(error);
            }
            if !recording {
                row_menu(&row, |ui| {
                    #[cfg(windows)]
                    {
                        let mut checked = only;
                        let hint = tr!("Para una capturadora: la pantalla no se graba.", "For a capture card: the screen is not recorded.");
                        if ui.checkbox(&mut checked, tr!("Grabar solo la cámara", "Record Only the Camera")).on_hover_text(hint).changed() {
                            let camera = self.config.camera.clone().map(|c| CameraConfig { only: checked, ..c });
                            self.set_camera(&ctx, camera);
                            ui.close();
                        }
                        ui.separator();
                    }
                    if ui.button(tr!("Quitar cámara", "Remove Camera")).clicked() {
                        self.set_camera(&ctx, None);
                        ui.close();
                    }
                });
            }
        }
    }

    /// At the right of the mixer's title: the recording lowers the volume because the mix is too loud.
    fn mixer_warning(&mut self, ui: &mut egui::Ui) {
        if matches!(&self.rec, RecState::Active { mixer: Some(mixer), .. } if mixer.limiting()) {
            let text = RichText::new(tr!("Mezcla al límite: baja algún volumen", "Mix at its limit: lower a volume")).small().color(ERROR_TEXT);
            ui.add(egui::Label::new(text).truncate()).on_hover_text(tr!(
                "Los canales juntos superan el máximo. Para que no se distorsione, la grabación baja el volumen en esos momentos.",
                "The channels add up to more than the maximum. To keep it from distorting, the recording lowers the volume at those moments."
            ));
        }
    }

    fn mixer_dock(&mut self, ui: &mut egui::Ui) {
        // Two channels and the microphone's row, or three channels, fit; an error may take more.
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.mixer_channels(ui));
    }

    fn mixer_channels(&mut self, ui: &mut egui::Ui) {
        let app_label = self.config.app_audio.clone().unwrap_or_default();
        let dt = self.meter_last.elapsed().as_secs_f32().clamp(0.0, 0.1);
        self.meter_last = Instant::now();
        let mut any = false;
        let mut switch_mic = false;
        // Three channels fit without the numbers of their scales.
        let numbers = [&self.system, &self.mic, &self.app_audio].into_iter().flatten().count() < 3;
        ui.spacing_mut().item_spacing.y = if numbers { 3.0 } else { 1.0 };
        ui.spacing_mut().interact_size.y = 20.0;
        ui.spacing_mut().button_padding.y = 1.0;
        let session_active = self.is_session_active();
        for i in 0..3 {
            // Waiting for the push-to-talk hotkey: shown and mixed as muted, but the mute button
            // keeps saying what it was set to.
            let waiting = i == 1 && self.mic_waiting_to_talk();
            let c = &mut self.config;
            let (label, volume, muted, input) = match i {
                0 => (tr!("Audio del escritorio", "Desktop Audio").to_owned(), &mut c.system_volume, &mut c.system_muted, &self.system),
                1 => (microphone().to_owned(), &mut c.mic_volume, &mut c.mic_muted, &self.mic),
                _ => (app_label.clone(), &mut c.app_volume, &mut c.app_muted, &self.app_audio),
            };
            // Disabled devices are not shown, except the microphone: it is off until turned on,
            // and a recording without a voice is only noticed at the end.
            let Some(input) = input else {
                switch_mic |= i == 1 && mic_off_row(ui, session_active);
                self.meters[i] = 0.0;
                self.meter_db[i] = [-60.0; 2];
                self.meter_peak_db[i] = [-60.0; 2];
                self.meter_peak_hold[i] = [0.0; 2];
                continue;
            };
            any = true;
            let gain = channel_gain(*volume, *muted || waiting);
            // Unseen, they stay at silence (and so do not keep the window drawing).
            let (pl, pr) = if self.meters_shown { input.shared.stereo_peaks() } else { (0.0, 0.0) };
            let stereo_peaks = [pl * gain, pr * gain];
            // Smooth exponential ballistics (magnitude integration) + peak hold per channel.
            const ATTACK_TAU: f32 = 0.045;
            const RELEASE_TAU: f32 = 0.25;
            const PEAK_FALLOFF_DB_PER_SEC: f32 = 23.53;
            let mut active_db = -60.0f32;
            for (ch, &peak) in stereo_peaks.iter().enumerate() {
                let target_db = (20.0 * peak.max(1e-6).log10()).clamp(-60.0, 0.0);
                let tau = if target_db >= self.meter_db[i][ch] { ATTACK_TAU } else { RELEASE_TAU };
                let alpha = 1.0 - (-dt / tau).exp();
                self.meter_db[i][ch] = (self.meter_db[i][ch] + (target_db - self.meter_db[i][ch]) * alpha).clamp(-60.0, 0.0);
                if self.meter_db[i][ch] < -59.9 && target_db <= -60.0 {
                    self.meter_db[i][ch] = -60.0;
                }
                if target_db >= self.meter_peak_db[i][ch] {
                    self.meter_peak_db[i][ch] = target_db;
                    self.meter_peak_hold[i][ch] = 1.5;
                } else if self.meter_peak_hold[i][ch] > 0.0 {
                    self.meter_peak_hold[i][ch] = (self.meter_peak_hold[i][ch] - dt).max(0.0);
                } else {
                    self.meter_peak_db[i][ch] =
                        (self.meter_peak_db[i][ch] - PEAK_FALLOFF_DB_PER_SEC * dt).max(self.meter_db[i][ch]).max(-60.0);
                }
                active_db = active_db.max(self.meter_db[i][ch]).max(self.meter_peak_db[i][ch]);
            }
            self.meters[i] = if active_db <= -60.0 { 0.0 } else { 10.0f32.powf(active_db / 20.0) };

            let vol_gain = channel_gain(*volume, false);
            let vol_db_text = if vol_gain <= 1e-6 {
                "-inf dB".to_owned()
            } else {
                let db = 20.0 * vol_gain.log10();
                // A drag that ends a hair off 100 % is still 0.0 dB, not -0.0.
                if db.abs() < 0.05 { "0.0 dB".to_owned() } else if db > 0.0 { format!("+{db:.1} dB") } else { format!("{db:.1} dB") }
            };

            ui.horizontal(|ui| {
                let (place, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
                paint_icon(ui.painter(), if i == 1 { Icon::Mic } else { Icon::Speaker }, place.center(), 6.5, TEXT_LIGHT);
                ui.label(&label);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if i == 1 {
                        switch_mic |= mic_switch(ui, true, session_active).clicked();
                        ui.add_space(4.0);
                    }
                    ui.label(RichText::new(vol_db_text).color(TEXT_MUTED));
                    if let Some(e) = input.shared.error() {
                        ui.label(RichText::new("Error").small().color(ERROR_TEXT)).on_hover_text(e);
                    }
                });
            });
            meter(ui, self.meter_db[i], self.meter_peak_db[i], *muted || waiting, numbers);
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 40.0).max(60.0);
                let changed = volume_slider(ui, &label, volume, *muted, width);
                let tip = if *muted { tr!("Quitar silencio", "Unmute") } else { tr!("Silenciar", "Mute") };
                let toggled = called(mute_button(ui, *muted).on_hover_text(tip), || format!("{tip}: {label}"), "").clicked();
                if toggled {
                    *muted = !*muted;
                }
                if changed || toggled {
                    input.shared.set_gain(channel_gain(*volume, *muted || waiting));
                }
            });
            ui.add_space(if numbers { 8.0 } else { 4.0 });
        }
        if !any {
            ui.label(RichText::new(tr!("No hay dispositivos de audio activos.\nActívalos en Ajustes › Audio.", "No active audio devices.\nEnable them in Settings › Audio.")).color(TEXT_MUTED));
        }
        if switch_mic {
            self.config.mic = !self.config.mic;
            self.restart_input(InputKind::Microphone);
        }
    }

    fn controls_dock(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        let full = ui.available_width();
        self.record_controls(ui, full);
        self.replay_control(ui, full);
        // What used to be only in the File menu, or in a button as big as Start Recording.
        let ctx = ui.ctx().clone();
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.allocate_ui_with_layout(vec2(full, 46.0), Layout::left_to_right(Align::Center), |ui| {
                let size = vec2((full - 2.0 * ui.spacing().item_spacing.x) / 3.0, 46.0);
                let hint = hotkey_hint(&self.config.hotkeys.screenshot, &self.config.hotkeys.second.screenshot);
                let tip = format!("{} {hint}", tr!("Hacer captura de pantalla", "Take Screenshot"));
                if tile_button(ui, Icon::Photo, tr!("Captura", "Screenshot"), size).on_hover_text(tip.trim_end()).clicked() {
                    self.take_screenshot(&ctx);
                }
                if tile_button(ui, Icon::Folder, tr!("Grabaciones", "Recordings"), size).on_hover_text(tr!("Mostrar grabaciones", "Show Recordings")).clicked() {
                    self.show_recordings(&ctx);
                }
                if tile_button(ui, Icon::Sliders, tr!("Ajustes", "Settings"), size).clicked() {
                    self.open_settings();
                }
            });
        });
    }

    /// Start Recording, the window's main button; while recording, Stop with the time, and Pause.
    fn record_controls(&mut self, ui: &mut egui::Ui, full: f32) {
        const HEIGHT: f32 = 42.0;
        let ctx = ui.ctx().clone();
        let hint = hotkey_hint(&self.config.hotkeys.record, &self.config.hotkeys.second.record);
        ui.horizontal(|ui| match &self.rec {
            RecState::Idle | RecState::Active { recording: None, .. } => {
                let start = main_button(ui, Icon::Record, tr!("Iniciar Grabación", "Start Recording"), PRIMARY, vec2(full, HEIGHT));
                if start.on_hover_text(hint).clicked() {
                    self.handle(&ctx, Action::ToggleRecording);
                }
            }
            RecState::Active { .. } => {
                let (time, paused) = self.recorded().unwrap_or_default();
                let text = format!("{}  {}", tr!("Detener", "Stop"), clock(time));
                let stop = main_button(ui, Icon::Stop, &text, RECORDING, vec2(full - HEIGHT - ui.spacing().item_spacing.x, HEIGHT));
                let tip = tr!("Detener Grabación", "Stop Recording");
                // Without the time: a screen reader would say the button again every second.
                if called(stop.on_hover_text(format!("{tip} {hint}")), || tip.to_owned(), &hint).clicked() {
                    self.handle(&ctx, Action::ToggleRecording);
                }
                let tip = if paused { tr!("Reanudar Grabación", "Resume Recording") } else { tr!("Pausar Grabación", "Pause Recording") };
                let hint = hotkey_hint(&self.config.hotkeys.pause, &self.config.hotkeys.second.pause);
                let pause = icon_button(ui, if paused { Icon::Play } else { Icon::Pause }, vec2(HEIGHT, HEIGHT), self.is_live(), if paused { PRIMARY } else { GREY4 });
                if called(pause.on_hover_text(format!("{tip} {hint}")), || tip.to_owned(), &hint).clicked() {
                    self.handle(&ctx, Action::TogglePause);
                }
            }
            RecState::Saving(_) => {
                ui.add_enabled(false, Button::new(tr!("Guardando…", "Saving…")).min_size(vec2(full, HEIGHT)).corner_radius(CORNER));
            }
        });
    }

    /// The replay buffer: a row that turns it on and off wherever it is clicked, with a switch that
    /// says which, and the button that saves it.
    fn replay_control(&mut self, ui: &mut egui::Ui, full: f32) {
        let ctx = ui.ctx().clone();
        let on = self.is_replaying();
        let seconds = self.config.replay_seconds;
        let name = tr!("Búfer de repetición", "Replay Buffer");
        let state = if on { tr!("Activo · últimos {} s", "On · last {} s", seconds) } else { tr!("Últimos {} s", "Last {} s", seconds) };
        let tip = tr!("Guarda en memoria los últimos {} s, para guardarlos cuando quieras. {}", "Keeps the last {} s in memory, to save whenever you want. {}", seconds, hotkey_hint(&self.config.hotkeys.replay, &self.config.hotkeys.second.replay));
        let enabled = !matches!(self.rec, RecState::Saving(_));
        let save = self.can_save_replay();
        let (rect, row) = ui.allocate_exact_size(vec2(full, 42.0), if enabled { Sense::click() } else { Sense::hover() });
        row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, on, name));
        let switch = Rect::from_center_size(pos2(rect.right() - 10.0 - SWITCH.x / 2.0, rect.center().y), SWITCH);
        let button = Rect::from_center_size(pos2(switch.left() - 10.0 - 16.0, rect.center().y), vec2(32.0, 28.0));
        let left = rect.left() + 12.0;
        let room = if save { button.left() } else { switch.left() } - 8.0 - left;
        let painter = ui.painter();
        painter.rect_filled(rect, CORNER, if enabled && row.hovered() { CARD_HOVER } else { CARD });
        focus_ring(painter, rect, &row);
        two_lines(ui, pos2(left, rect.center().y), room, name, &state, if on { LINK } else { TEXT_SOFT });
        paint_switch(ui, row.id, switch, on, enabled);
        if row.on_hover_text(tip.trim_end()).clicked() {
            self.handle(&ctx, Action::ToggleReplay);
        }
        if save {
            let mut place = ui.new_child(egui::UiBuilder::new().max_rect(button));
            let name = tr!("Guardar repetición", "Save Replay");
            let hint = hotkey_hint(&self.config.hotkeys.save_replay, &self.config.hotkeys.second.save_replay);
            let save = icon_button(&mut place, Icon::Save, button.size(), true, PRIMARY).on_hover_text(format!("{name} {hint}").trim_end());
            if called(save, || name.to_owned(), &hint).clicked() {
                self.handle(&ctx, Action::SaveReplay);
            }
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        // Reserve the indicators first: a long message must not push them out of the window.
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                self.recording_indicator(ui);
                ui.label(RichText::new(format!("CPU: {:.1}%", self.cpu.percent)).small().color(TEXT_MUTED));
                if let Some(release) = &self.update {
                    let text = tr!("Nueva versión {} disponible", "New version {} available", release.version);
                    let link = clickable_text(ui, egui::Label::new(RichText::new(text).small().color(LINK).underline()));
                    if link.clicked() {
                        self.update_dialog = true;
                    }
                }
                // The same id whatever is at its right, or a screen reader would say the text again as a
                // new one each time that changes.
                let place = egui::UiBuilder::new().scope_id(egui::Id::unique("status")).layout(Layout::left_to_right(Align::Center));
                ui.scope_builder(place, |ui| {
                    let Some(status) = &self.status else { return };
                    let color = if status.error { ERROR_TEXT } else { TEXT_MUTED };
                    let Some(file) = status.file.as_ref().filter(|_| !status.error) else {
                        announced(&ui.add(egui::Label::new(RichText::new(&status.text).small().color(color)).truncate()));
                        return;
                    };
                    // A file was saved: a check mark, and links to it that are always in sight.
                    let (check, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                    paint_icon(ui.painter(), Icon::Check, check.center(), 5.0, GREEN);
                    let links = [tr!("Abrir", "Open"), tr!("Mostrar en la carpeta", "Show in folder")].map(|t| RichText::new(t).small().color(LINK).underline());
                    let widths = links.clone().map(|link| {
                        let galley = egui::WidgetText::from(link).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Small);
                        galley.size().x + ui.spacing().item_spacing.x
                    });
                    let room = ui.available_width() - widths.iter().sum::<f32>();
                    ui.scope(|ui| {
                        ui.set_max_width(room.max(0.0));
                        let text = egui::Label::new(RichText::new(&status.text).small().color(TEXT_LIGHT)).truncate();
                        let text = ui.add(text);
                        announced(&text);
                        text.on_hover_text(crate::platform::sys::display_path(file).display().to_string());
                    });
                    let [open, show] = links.map(|link| clickable_text(ui, egui::Label::new(link)));
                    if open.clicked() {
                        crate::platform::sys::open_file(file);
                    }
                    if show.clicked() {
                        crate::platform::sys::show_in_folder(file);
                    }
                });
            });
        });
    }

    /// While recording, the window title starts with the recording's length, so the taskbar
    /// shows it too. Set only when it changes: once a second.
    fn show_time_in_title(&mut self, ctx: &egui::Context) {
        let title = match self.recorded() {
            Some((time, false)) => format!("● {} · Tinycorder", clock(time)),
            Some((time, true)) => format!("{} · {}", clock(time), tr!("Tinycorder · En pausa", "Tinycorder · Paused")),
            None => "Tinycorder".to_owned(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// How much has been recorded and whether it is paused, once the encoder has started.
    fn recorded(&self) -> Option<(Duration, bool)> {
        let (Some(session), RecState::Active { recording: Some(_), .. }) = (self.active_session(), &self.rec) else { return None };
        if !session.shared.encoder_ready.load(Ordering::Acquire) {
            return None;
        }
        let outputs = session.shared.outputs.lock().unwrap();
        Some((outputs.recorded(), outputs.file_paused()))
    }

    /// The recording's length while the timer is counting it: recording, started and not paused.
    fn timer(&self) -> Option<Duration> {
        let (Some(session), RecState::Active { recording: Some(_), .. }) = (self.active_session(), &self.rec) else { return None };
        if !session.shared.encoder_ready.load(Ordering::Acquire) {
            return None;
        }
        let outputs = session.shared.outputs.lock().unwrap();
        (!outputs.file_paused()).then(|| outputs.recorded())
    }

    /// The file being recorded: its size, the space left for it, and whether frames are lost. How long
    /// it is shows in the Stop button.
    fn recording_indicator(&self, ui: &mut egui::Ui) {
        let (Some(session), RecState::Active { recording: Some(_), .. }) = (self.active_session(), &self.rec) else { return };
        let shared = &session.shared;
        if !shared.encoder_ready.load(Ordering::Acquire) {
            // Hardware encoder start-up takes 0.2–1 s (more when cold); nothing is recorded yet.
            ui.label(RichText::new(tr!("Preparando…", "Starting…")).small().color(TEXT_MUTED));
            ui.spinner();
            return;
        }
        let bytes = shared.outputs.lock().unwrap().file_bytes();
        // The file so far and, when the system tells, the space left for it.
        let low = self.disk.free.is_some_and(|free| free < LOW_DISK);
        let text = match self.disk.free {
            Some(free) => tr!("{} · {} libres", "{} · {} free", size_text(bytes), size_text(free)),
            None => size_text(bytes),
        };
        let size = ui.label(RichText::new(text).small().color(if low { YELLOW } else { TEXT_MUTED }));
        if low {
            size.on_hover_text(tr!("Queda poco espacio en el disco: la grabación se detendrá si se llena.", "Little space left on the disk: the recording stops if it fills up."));
        } else if self.disk.free.is_some() {
            size.on_hover_text(tr!("Tamaño de la grabación y espacio libre en el disco", "Size of the recording and free space on the disk"));
        }
        if let Some((encoded, lagged)) = shared.encoder.lock().unwrap().as_ref().map(|e| e.stats())
            && lagged > 0
        {
            let pct = lagged as f64 * 100.0 / (encoded + lagged).max(1) as f64;
            ui.label(RichText::new(tr!("Fotogramas perdidos {} ({:.1}%)", "Dropped frames {} ({:.1}%)", lagged, pct)).small().color(YELLOW))
                .on_hover_text(tr!("El equipo no da abasto: prueba a bajar la resolución o los FPS en Ajustes › Grabación", "This computer can't keep up: try a lower resolution or FPS in Settings › Recording"));
        }
    }

    // ------------------------------------------------------------------ settings dialog

    fn settings_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.settings.is_none() {
            return;
        }
        // A recording may have started or stopped since the dialog opened.
        self.sync_hotkeys();
        let Some(dialog) = &mut self.settings else { return };
        let recording = matches!(self.rec, RecState::Active { .. });
        // The size of what is recorded, for how much a minute of it takes.
        let source = self.preview.as_ref().and_then(Session::source_size);
        // Read before the dialog runs: Escape there ends the wait for a hotkey, and must not then
        // also close the dialog.
        let capturing = dialog.capturing.is_some();
        let mut decision = None;
        let mut reporting = false;
        let read = opens_for_a_screen_reader(ctx, "settings");
        let response = egui::Modal::new(egui::Id::unique("settings"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(SETTINGS_WIDTH);
                dialog_title(ui, tr!("Ajustes", "Settings"));
                ui.add_space(10.0);
                // Fixed body size: a modal has unbounded height, so nothing may grow to fill it. What
                // does not fit (second hotkeys, a small window) scrolls.
                let body = (ctx.content_rect().height() - 170.0).clamp(200.0, 468.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.allocate_ui_with_layout(vec2(144.0, body), Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(vec2(144.0, body));
                        for (page, icon, name) in [
                            (SettingsPage::General, Icon::Sliders, tr!("General", "General")),
                            (SettingsPage::Recording, Icon::Record, tr!("Grabación", "Recording")),
                            (SettingsPage::Audio, Icon::Speaker, tr!("Audio", "Audio")),
                            (SettingsPage::Hotkeys, Icon::Keyboard, tr!("Atajos", "Hotkeys")),
                        ] {
                            let button = page_button(ui, icon, name, dialog.page == page);
                            if read && dialog.page == page {
                                button.request_focus();
                            }
                            if button.clicked() {
                                // A hotkey wait only makes sense on its own page.
                                (dialog.page, dialog.capturing) = (page, None);
                            }
                        }
                    });
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), body), Layout::top_down(Align::Min), |ui| {
                        egui::ScrollArea::vertical().id_salt(dialog.page as u8).auto_shrink([false, false]).max_height(body).show(ui, |ui| {
                            if recording {
                                ui.label(RichText::new(tr!("Detén la grabación y el búfer de repetición para cambiar estos ajustes.", "Stop recording and the replay buffer to change these settings.")).color(YELLOW));
                                ui.add_space(8.0);
                            }
                            ui.add_enabled_ui(!recording, |ui| {
                                settings_page(ui, dialog, &self.system_devices, &self.mic_devices, source, frame);
                            });
                        });
                    });
                });
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new(tr!("Cancelar", "Cancel")).min_size(vec2(92.0, 30.0))).clicked() {
                        decision = Some(false);
                    }
                    let ok = Button::new(RichText::new(tr!("Aceptar", "OK")).color(Color32::WHITE)).fill(PRIMARY);
                    if ui.add(ok.min_size(vec2(92.0, 30.0))).clicked() {
                        decision = Some(true);
                    }
                    // The version, the same in every language, in the row's free space on the left,
                    // and the link to report a bug with it.
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new(concat!("Tinycorder ", env!("CARGO_PKG_VERSION"))).small().color(TEXT_MUTED));
                        // Drawn as the status bar's update link is.
                        let text = RichText::new(tr!("Reportar un error", "Report a bug")).small().color(LINK).underline();
                        let report = clickable_text(ui, egui::Label::new(text));
                        reporting = report.on_hover_text(diagnostics_hint()).clicked();
                    });
                });
            });
        if response.should_close() && decision.is_none() && !capturing {
            decision = Some(false);
        }
        if reporting {
            self.open_diagnostics(ctx); // over Settings, which stays open
        }
        match decision {
            Some(true) => {
                let draft = self.settings.take().expect("dialog is open").draft;
                self.apply_settings(draft);
                self.sync_hotkeys();
            }
            Some(false) => {
                self.settings = None;
                self.sync_hotkeys();
            }
            None => {}
        }
    }

    /// Closing the window while recording asks first, however it was closed (its button, Exit, the
    /// tray). With Close to the system tray on, its close button only hides it there. Signing out
    /// or shutting down does not come through here.
    fn ask_before_exit(&mut self, ctx: &egui::Context) {
        // It may have stopped while the dialog was open: there is nothing left to ask.
        if self.exit_dialog && !self.is_recording() {
            self.exit_dialog = false;
            self.quitting = false;
        }
        if !ctx.input(|i| i.viewport().close_requested()) || self.exit_confirmed {
            return;
        }
        // Hidden, it keeps recording (and its hotkeys and tray icon work) until Exit is picked.
        if closes_to_tray(self.config.close_to_tray, self.tray.is_some(), self.quitting, self.exit_confirmed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(ctx);
            return;
        }
        if self.is_recording() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.exit_dialog = true;
            // Minimized or in the tray, the question would not be seen.
            self.show_window(ctx);
        }
    }

    /// Sends the window to the tray as its close button does: kept minimized and out of the
    /// taskbar, the tray icon brings it back (see `poll`).
    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.closed_to_tray = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }

    fn exit_dialog(&mut self, ctx: &egui::Context) {
        if !self.exit_dialog {
            return;
        }
        let read = opens_for_a_screen_reader(ctx, "exit");
        let response = egui::Modal::new(egui::Id::unique("exit"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_max_width(MAX_DIALOG_WIDTH);
                dialog_title(ui, tr!("¿Salir mientras se graba?", "Exit while recording?"));
                ui.add_space(8.0);
                ui.label(tr!("La grabación se detendrá y se guardará.", "The recording will be stopped and saved."));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.add(Button::new(tr!("Salir", "Exit")).min_size(vec2(92.0, 30.0))).clicked() {
                        self.exit_confirmed = true;
                        self.quitting = true;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    let stay = Button::new(RichText::new(tr!("Seguir grabando", "Keep Recording")).color(Color32::WHITE)).fill(PRIMARY);
                    let stay = ui.add(stay.min_size(vec2(92.0, 30.0)));
                    if read {
                        stay.request_focus();
                    }
                    if stay.clicked() {
                        ui.close();
                    }
                });
            });
        if response.should_close() {
            self.exit_dialog = false;
            // Kept recording: the close button goes back to hiding the window in the tray.
            self.quitting = false;
        }
    }

    /// What is captured, for the diagnostics.
    fn source_kind(&self) -> &'static str {
        match self.selected {
            _ if self.config.camera_only() => "camera",
            Some(SourceId::Monitor(_)) => "display",
            Some(SourceId::Window(_)) => "window",
            #[cfg(target_os = "linux")]
            Some(SourceId::Portal) => "screen or window from the desktop's dialog",
            None => "none",
        }
    }

    /// How a recording or the replay buffer is going; its encoder is no longer in `shared` once the
    /// capture has stopped.
    fn session_report(&self, shared: &crate::platform::capture::Shared, encoder: Option<&Encoder>) -> SessionReport {
        let sizes = *shared.sizes.lock().unwrap();
        SessionReport {
            source: self.source_kind(),
            ended: None,
            by_itself: false,
            sizes,
            fps: sizes.map_or(self.config.fps, |(_, output)| crate::config::fitting_fps(self.config.fps, output)),
            encoder: encoder.map(|e| {
                let (encoded, dropped) = e.stats();
                (e.name().to_owned(), encoded, dropped)
            }),
            captured: shared.frames.load(Ordering::Relaxed),
        }
    }

    fn open_diagnostics(&mut self, ctx: &egui::Context) {
        let now = self.active_session().map(|session| {
            let encoder = session.shared.encoder.lock().unwrap();
            self.session_report(&session.shared, encoder.as_ref())
        });
        let text = crate::report::diagnostics(&Facts {
            config: &self.config,
            source: self.source_kind(),
            source_size: self.active_session().or(self.preview.as_ref()).and_then(Session::source_size),
            renderer: self.renderer.as_deref(),
            scale: ctx.input(|i| i.viewport().native_pixels_per_point),
            session: now.as_ref().or(self.last_session.as_ref()),
            errors: &self.errors,
        });
        self.diagnostics = Some(DiagnosticsDialog { text, copied: false, opened: Instant::now() });
    }

    fn diagnostics_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.diagnostics else { return };
        let field = egui::Id::unique("diagnostics text");
        let read = opens_for_a_screen_reader(ctx, "diagnostics");
        let response = egui::Modal::new(egui::Id::unique("diagnostics"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(MAX_DIALOG_WIDTH);
                dialog_title(ui, tr!("Diagnóstico", "Diagnostics"));
                ui.add_space(8.0);
                ui.label(tr!(
                    "Cópialo en tu informe de error. Tinycorder no lo guarda ni lo envía. Léelo antes y borra lo que no quieras compartir.",
                    "Copy this into your bug report. Tinycorder does not save or send it. Read it first, and delete what you do not want to share."
                ));
                ui.add_space(8.0);
                let height = (ctx.content_rect().height() - 260.0).clamp(120.0, 340.0);
                egui::ScrollArea::vertical().id_salt(dialog.opened).max_height(height).show(ui, |ui| {
                    let text = egui::TextEdit::multiline(&mut dialog.text).id(field).font(FontId::proportional(12.0)).desired_width(f32::INFINITY);
                    if called(ui.add(text), || tr!("Diagnóstico", "Diagnostics").to_owned(), "").changed() {
                        dialog.copied = false;
                    }
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let close = ui.add(Button::new(tr!("Cerrar", "Close")).min_size(vec2(92.0, 30.0)));
                    if read {
                        close.request_focus();
                    }
                    if close.clicked() {
                        ui.close();
                    }
                    let text = if dialog.copied { tr!("Copiado", "Copied") } else { tr!("Copiar", "Copy") };
                    let copy = ui.add(Button::new(text).min_size(vec2(92.0, 30.0)));
                    if dialog.copied {
                        announced(&copy);
                    }
                    let report = Button::new(RichText::new(tr!("Reportar un error", "Report a bug")).color(Color32::WHITE)).fill(PRIMARY);
                    let hint = tr!("Copia este texto y abre un informe nuevo en GitHub, donde lo pegas.", "Copies this text and opens a new report on GitHub, where you paste it.");
                    let report = ui.add(report.min_size(vec2(92.0, 30.0))).on_hover_text(hint).clicked();
                    if report {
                        open_url(&crate::report::bug_report_url());
                    }
                    if report || copy.clicked() {
                        ui.ctx().copy_text(dialog.text.clone());
                        dialog.copied = true;
                    }
                });
            });
        if response.should_close() {
            self.diagnostics = None;
            // What Ctrl+Z would bring back, with what the user deleted.
            ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(field));
        }
    }

    /// Waits for the settings dialog to close: OK there would save its older copy of the config. And
    /// for the diagnostics, which may be being edited.
    fn update_dialog(&mut self, ctx: &egui::Context) {
        let Some(release) = self.update.as_ref().filter(|_| self.update_dialog && self.settings.is_none() && self.diagnostics.is_none()) else { return };
        // An installed copy can update itself; a portable one, or after a failure, gets the website.
        let installer = release.installer.as_ref();
        let downloading = matches!(self.updating, Updating::Downloading(_));
        let busy = self.is_session_active();
        let mut skip = false;
        let mut start = None;
        let read = opens_for_a_screen_reader(ctx, "update");
        let response = egui::Modal::new(egui::Id::unique("update"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                // Long texts (an error from Windows) wrap instead of widening the dialog.
                ui.set_max_width(MAX_DIALOG_WIDTH);
                dialog_title(ui, tr!("Nueva versión disponible", "New version available"));
                ui.add_space(8.0);
                ui.label(tr!(
                    "Ya está disponible Tinycorder {}. Tienes la {}.",
                    "Tinycorder {} is available. You have {}.",
                    release.version,
                    env!("CARGO_PKG_VERSION")
                ));
                match &self.updating {
                    Updating::Failed(e) => {
                        ui.add_space(6.0);
                        announced(&ui.label(RichText::new(e).color(ERROR_TEXT)));
                    }
                    _ if installer.is_some() => {
                        ui.add_space(6.0);
                        ui.label(RichText::new(tr!("Tinycorder se cierra, se actualiza y se vuelve a abrir.", "Tinycorder closes, updates and opens again.")).color(TEXT_MUTED));
                    }
                    _ => {}
                }
                ui.add_space(14.0);
                // The buttons, the widest row, set the dialog's width (it differs by language).
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!downloading, |ui| {
                        if ui.add(Button::new(tr!("No recordar", "Don't remind me")).min_size(vec2(0.0, 30.0))).clicked() {
                            skip = true;
                            ui.close();
                        }
                        let close = ui.add(Button::new(tr!("Cerrar", "Close")).min_size(vec2(92.0, 30.0)));
                        if read {
                            close.request_focus();
                        }
                        if close.clicked() {
                            ui.close();
                        }
                    });
                    match installer.filter(|_| !matches!(self.updating, Updating::Failed(_))) {
                        Some(installer) => {
                            let text = if downloading { tr!("Descargando…", "Downloading…") } else { tr!("Actualizar ahora", "Update now") };
                            let button = Button::new(RichText::new(text).color(Color32::WHITE)).fill(PRIMARY).min_size(vec2(92.0, 30.0));
                            let mut response = ui.add_enabled(!downloading && !busy, button);
                            if busy {
                                response = response.on_disabled_hover_text(tr!(
                                    "Detén la grabación y el búfer de repetición primero.",
                                    "Stop the recording and the replay buffer first."
                                ));
                            }
                            if downloading {
                                announced(&response);
                            }
                            if response.clicked() {
                                start = Some(installer.clone());
                            }
                            // For whoever prefers to download it themselves.
                            let web = ui.add_enabled(!downloading, Button::new(tr!("Web", "Web")).min_size(vec2(0.0, 30.0)));
                            if web.on_hover_text(update::download_page()).clicked() {
                                open_url(update::download_page());
                                ui.close();
                            }
                        }
                        None => {
                            let download = Button::new(RichText::new(tr!("Descargar", "Download")).color(Color32::WHITE)).fill(PRIMARY);
                            if ui.add(download.min_size(vec2(92.0, 30.0))).on_hover_text(update::download_page()).clicked() {
                                open_url(update::download_page());
                                ui.close();
                            }
                        }
                    }
                });
            });
        if skip {
            self.config.skipped_version = Some(release.version.clone());
            let _ = self.config.save();
        }
        #[cfg(windows)]
        if let Some(installer) = start {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let _ = tx.send(update::download(&installer));
                ctx.request_repaint();
            });
            self.updating = Updating::Downloading(rx);
        }
        #[cfg(not(windows))]
        let _ = start;
        // While downloading, Escape or a click outside does not close it: it closes Tinycorder.
        if response.should_close() && !downloading {
            self.update_dialog = false;
        }
    }
}

/// The graphics card and driver that draw the window, for the diagnostics. Read as the app is made,
/// when the window's OpenGL context is sure to be current.
fn renderer(cc: &eframe::CreationContext<'_>) -> Option<String> {
    use eframe::glow::{HasContext, RENDERER, VERSION};
    let gl = cc.gl.as_ref()?;
    let [card, version] = [RENDERER, VERSION].map(|name| unsafe { gl.get_parameter_string(name) });
    // OpenGL ES says so itself.
    let api = if version.starts_with("OpenGL") { "" } else { "OpenGL " };
    Some(format!("{card}, {api}{version}"))
}

/// What *Diagnostics…* and *Report a bug* show.
fn diagnostics_hint() -> &'static str {
    tr!("Muestra los detalles que ayudan a resolver un error, para copiarlos en un informe.", "Shows the details that help to solve a bug, to copy into a report.")
}

/// Opens a web page in the default browser.
fn open_url(url: &str) {
    crate::platform::sys::open_url(url);
}

fn file_dialog(frame: &eframe::Frame) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    // Windows keeps an owned modal dialog above its owner and disables input to the owner.
    if cfg!(windows) { dialog.set_parent(frame) } else { dialog }
}

fn settings_page(ui: &mut egui::Ui, dialog: &mut SettingsDialog, system: &[Device], mic: &[Device], source: Option<(u32, u32)>, frame: &eframe::Frame) {
    let SettingsDialog { draft: c, page, capturing } = dialog;
    ui.spacing_mut().interact_size.y = 28.0;
    match page {
        SettingsPage::General => {
            card(ui, tr!("General", "General"), |ui| {
                setting(ui, tr!("Idioma", "Language"), "", |ui, row| {
                    let options: Vec<_> = std::iter::once(None).chain(Language::ALL.map(Some)).collect();
                    // Japanese and Chinese names are boxes unless a font for them is loaded.
                    let body = egui::TextStyle::Body.resolve(ui.style());
                    let names = Language::ALL.map(|l| {
                        if ui.ctx().fonts_mut(|f| f.has_glyphs(&body, l.name())) { l.name() } else { l.english_name() }
                    });
                    let name = |l: Option<Language>| match l {
                        None => tr!("Automático (idioma del sistema)", "Automatic (system language)").to_owned(),
                        Some(l) => names[Language::ALL.iter().position(|&a| a == l).unwrap_or_default()].to_owned(),
                    };
                    combo(ui, "language", row, &mut c.language, &options, name, 250.0);
                });
                // The taskbar button can be taken away only there.
                if cfg!(windows) {
                    setting_switch(ui, tr!("Minimizar a la bandeja del sistema", "Minimize to the system tray"), "", &mut c.minimize_to_tray);
                    setting_switch(ui, tr!("Cerrar a la bandeja del sistema", "Close to the system tray"), "", &mut c.close_to_tray);
                }
                setting_switch(ui, tr!("Mostrar notificaciones", "Show notifications"), "", &mut c.notifications);
                // Not on Linux: the Flatpak has no network access.
                if cfg!(windows) {
                    setting_switch(ui, tr!("Buscar versiones nuevas al iniciar", "Check for new versions at startup"), "", &mut c.check_updates);
                }
            });
            card(ui, tr!("Capturas y vista previa", "Screenshots and Preview"), |ui| {
                if capture::can_copy_pictures() {
                    let copy = tr!("Copiar las capturas de pantalla al portapapeles", "Copy screenshots to the clipboard");
                    setting_switch(ui, copy, tr!("Además de guardarlas", "Besides saving them"), &mut c.copy_screenshots);
                }
                // Wayland cannot keep a window out of screen captures.
                if cfg!(windows) {
                    setting_switch(ui, tr!("Ocultar Tinycorder de la captura de pantalla", "Hide Tinycorder from screen capture"), "", &mut c.hide_from_capture);
                }
                let cost = tr!("Más FPS gastan más CPU. La grabación no cambia.", "More FPS use more CPU. The recording does not change.");
                setting(ui, tr!("FPS de la vista previa", "Preview FPS"), cost, |ui, row| {
                    combo(ui, "preview_fps", row, &mut c.preview_fps, &[5, 10, 15, 30], |f| f.to_string(), 90.0);
                });
            });
        }
        SettingsPage::Recording => {
            let rate = source.map(|source| Rate::new(c, source));
            card(ui, tr!("Grabación", "Recording"), |ui| {
                setting(ui, tr!("Ruta de grabación", "Recording Path"), "", |ui, row| {
                    let shown = crate::platform::sys::display_path(&c.output_dir);
                    let mut path = shown.display().to_string();
                    // A folder granted through the folder picker (in the Linux sandbox) shows
                    // where it really is, which cannot be typed back in: only Browse changes it.
                    let editable = shown == c.output_dir;
                    if ui.button(tr!("Examinar", "Browse")).clicked()
                        && let Some(dir) = file_dialog(frame).set_directory(&c.output_dir).pick_folder()
                    {
                        c.output_dir = dir;
                    }
                    let field = egui::TextEdit::singleline(&mut path).desired_width(fit(ui, 230.0, 100.0)).margin(Margin::symmetric(8, 5)).interactive(editable);
                    if row.names(ui.add(field).on_hover_text(shown.display().to_string())).changed() {
                        c.output_dir = PathBuf::from(path);
                    }
                });
                setting(ui, tr!("Resolución", "Resolution"), "", |ui, row| {
                    combo(ui, "res", row, &mut c.resolution, &Resolution::ALL, |r| r.label().into(), 90.0);
                });
                setting(ui, "FPS", "", |ui, row| {
                    combo(ui, "fps", row, &mut c.fps, &[30, 60, 120], |f| f.to_string(), 90.0);
                });
                let size = tr!("Lo que ocupa cada minuto si se mueve mucho", "What each minute takes with a lot of motion");
                setting(ui, tr!("Calidad", "Quality"), if rate.is_some() { size } else { "" }, |ui, row| {
                    let label = |q: Quality| match &rate {
                        Some(rate) => format!("{}  ·  {}/min", q.label(), size_text(rate.bytes(q, 60))),
                        None => q.label().to_owned(),
                    };
                    combo(ui, "quality", row, &mut c.quality, &Quality::ALL, label, 210.0);
                });
                setting(ui, tr!("Formato de grabación", "Recording Format"), tr!("H.264 por hardware (por software si la GPU no tiene)", "Hardware H.264 (software if the GPU has none)"), |ui, row| {
                    describe(&ui.label(RichText::new("MP4").color(TEXT_SOFT)), row.hint);
                });
                let tracks = tr!("Cada fuente en su pista, además de la mezcla", "Each source on its own track, plus the mix");
                setting_switch(ui, tr!("Pistas de audio separadas", "Separate Audio Tracks"), tracks, &mut c.separate_audio_tracks).on_hover_text(tr!(
                    "Para editar después: el audio del escritorio, el micrófono y la aplicación, los que estén en uso, cada una con su volumen, y la mezcla como última pista, que es la que suena en los reproductores.",
                    "For editing later: desktop audio, the microphone and the application, those in use, each at its volume, and the mix as the last track, which is what players play."
                ));
            });
            card(ui, tr!("Búfer de repetición", "Replay Buffer"), |ui| {
                let memory = rate.map(|rate| tr!("Usa hasta unos {} de memoria", "Uses up to about {} of memory", size_text(rate.bytes(c.quality, c.replay_seconds.into()))));
                let name = tr!("Tiempo máximo de repetición", "Maximum Replay Time");
                setting(ui, name, &memory.unwrap_or_default(), |ui, row| {
                    // Right to left: a click on either end steps it, and it can also be typed or dragged.
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let range = 5..=600;
                    if called(ui.add(Button::new("+").min_size(vec2(28.0, 28.0))), || format!("{name}: +5 s"), "").clicked() {
                        c.replay_seconds = (c.replay_seconds / 5 * 5 + 5).min(*range.end());
                    }
                    row.names(ui.add_sized([70.0, 28.0], egui::DragValue::new(&mut c.replay_seconds).range(range.clone()).suffix(" s")));
                    if called(ui.add(Button::new("−").min_size(vec2(28.0, 28.0))), || format!("{name}: −5 s"), "").clicked() {
                        c.replay_seconds = (c.replay_seconds.div_ceil(5) * 5).saturating_sub(5).max(*range.start());
                    }
                });
            });
        }
        SettingsPage::Audio => {
            card(ui, tr!("Dispositivos de audio", "Audio Devices"), |ui| {
                setting(ui, tr!("Audio del escritorio", "Desktop Audio"), "", |ui, row| device_combo(ui, "sysdev", row, &mut c.system_audio, &mut c.system_device, system));
                setting(ui, microphone(), "", |ui, row| device_combo(ui, "micdev", row, &mut c.mic, &mut c.mic_device, mic));
                setting_switch(ui, tr!("Supresión de ruido del micrófono (RNNoise)", "Microphone noise suppression (RNNoise)"), "", &mut c.mic_denoise);
            });
        }
        SettingsPage::Hotkeys => {
            let mut slots = c.hotkeys.slots_mut();
            // A second combination moves up when the first is cleared, or taken by another action.
            for (i, [first, second]) in slots.iter_mut().enumerate() {
                if SECONDS_MOVE_UP && first.is_none() && second.is_some() && !matches!(*capturing, Some(row) if row % HOTKEY_ACTIONS == i) {
                    **first = second.take();
                }
            }
            card(ui, tr!("Atajos globales", "Global Hotkeys"), |ui| {
                let (mut firsts, mut seconds) = (Vec::new(), Vec::new());
                let mut set = None;
                // Rows 0 to 6 are the first combinations, 7 to 13 the second ones.
                for (i, ((name, action, _), [first, second])) in hotkey_actions().into_iter().zip(slots).enumerate() {
                    // Only push-to-talk can be a key alone: held, it types nothing; a toggle on
                    // Ctrl or Alt would fire with every combination that uses it.
                    let alone = matches!(action, Action::Talk(..));
                    let more = i + HOTKEY_ACTIONS;
                    let shown = second.is_some() || *capturing == Some(more);
                    let mut add = false;
                    setting(ui, name, "", |ui, _| {
                        let now_set;
                        (now_set, add) = hotkey_field(ui, i, name, first, capturing, alone, first.is_some() && !shown);
                        if now_set {
                            set = Some(i);
                        }
                    });
                    if add {
                        wait_for_key(ui, capturing, more);
                    }
                    if shown || add {
                        setting(ui, "", "", |ui, _| {
                            if hotkey_field(ui, more, name, second, capturing, alone, false).0 {
                                set = Some(more);
                            }
                        });
                    }
                    firsts.push(first);
                    seconds.push(second);
                }
                if let Some(row) = set {
                    let mut slots: Vec<&mut Option<String>> = firsts.into_iter().chain(seconds).collect();
                    take_from_others(&mut slots, row);
                }
            });
            ui.label(RichText::new(tr!("Funcionan aunque Tinycorder esté minimizado o en segundo plano.", "They work even when Tinycorder is minimized or in the background.")).small().color(TEXT_MUTED));
            #[cfg(target_os = "linux")]
            ui.label(
                RichText::new(tr!(
                    "El escritorio guarda los atajos: Tinycorder le propone estos, y se pueden cambiar en la configuración del sistema.",
                    "The desktop keeps the shortcuts: Tinycorder proposes these, and they can be changed in the system settings."
                ))
                .small()
                .color(TEXT_MUTED),
            );
        }
    }
}

/// The widest texture the window asks for. egui makes its font atlas as wide as the graphics card
/// allows (16384 on many): narrower, it wastes less of the rows it adds as it grows (about 1.5 MB
/// less memory). A preview wider than this is not asked for.
const MAX_TEXTURE_SIDE: usize = 4096;

/// Whether the window's close button hides the window in the tray instead of closing it: Close to
/// the system tray is on, there is a tray icon to come back from, and Exit was not picked (File ›
/// Exit, the tray's Exit, an update, or the exit dialog's Exit). Only Windows has the setting.
fn closes_to_tray(close_to_tray: bool, has_tray: bool, quitting: bool, exit_confirmed: bool) -> bool {
    cfg!(windows) && close_to_tray && has_tray && !quitting && !exit_confirmed
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        drop_requests_out_of_reach(ctx, &mut raw_input.events);
        raw_input.max_texture_side = Some(raw_input.max_texture_side.map_or(MAX_TEXTURE_SIDE, |side| side.min(MAX_TEXTURE_SIDE)));
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        self.ask_before_exit(ctx);
        self.save_changed_settings();
        // On Windows only: on Linux, a capture that starts again can ask for the screen again.
        if cfg!(windows) && ctx.input(|i| i.viewport().minimized) == Some(true) {
            self.rest();
        } else {
            self.wake(ctx, true);
        }
        let hidden = preview_hidden(ctx.input(|i| i.viewport().visible()), self.last_drawn.elapsed());
        // A disabled preview makes no pictures either, except while a region is being picked on it.
        let no_preview = hidden || (!self.config.preview && !self.picking_region);
        // Hidden whole by another window, the window is drawn but nothing of the preview shows:
        // the capture looks at each picture due, the camera and the refresh here at each pass (a
        // new screen picture, or within a second).
        #[cfg(windows)]
        let covered = self.native_window.is_some_and(crate::platform::capture::covered);
        #[cfg(not(windows))]
        let covered = false;
        if let Some(session) = self.active_session().or(self.preview.as_ref()) {
            session.shared.preview_hidden.store(no_preview, Ordering::Release);
            #[cfg(windows)]
            {
                session.shared.window.store(self.native_window.unwrap_or(0), Ordering::Relaxed);
                if !no_preview && !covered && (self.texture.is_some() || self.active_session().is_some()) {
                    session.refresh_preview_if_needed(preview_interval(self.config.preview_fps));
                }
            }
        }
        if let Some(camera) = &self.camera {
            // Recorded by itself, it is the session that wakes the window for its pictures.
            camera.shared.hidden.store(no_preview || covered || self.config.camera_only(), Ordering::Relaxed);
            camera.shared.set_preview_interval(preview_interval(self.config.preview_fps));
            // The camera wakes the window when its next picture is due, once per pass.
            camera.shared.want_picture_at((self.camera_texture.is_some()).then_some(self.camera_due));
        }
        // Shown again without a picture, as when the source was changed with the preview off: a
        // still source sends no new frame, so its capture starts again, which sends one.
        if self.preview_was_off && !no_preview && self.texture.is_none() {
            self.restart_preview(ctx);
        }
        self.preview_was_off = no_preview;
        // The meters fall only while drawn: hidden or covered, they would keep the window waking 15
        // times a second for nothing. They start again from silence when it shows (a covered
        // window is looked at again within a second).
        let meters_shown = !hidden && !covered;
        for input in [&self.system, &self.mic, &self.app_audio].into_iter().flatten() {
            input.shared.set_shown(meters_shown);
        }
        self.meters_shown = meters_shown;
        if !meters_shown {
            self.meters = [0.0; 3];
            self.meter_db = [[-60.0; 2]; 3];
            self.meter_peak_db = [[-60.0; 2]; 3];
            self.meter_peak_hold = [[0.0; 2]; 3];
        }
        self.show_time_in_title(ctx);
        ctx.request_repaint_after(repaint_interval(self.timer(), &self.meters));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.last_drawn = Instant::now();
        let ctx = ui.ctx().clone();
        let with_screen = self.update_texture(&ctx);
        self.update_camera_texture(&ctx, with_screen);
        // No lines between the parts of the window: the docks stand out by being lighter.
        let bar = egui::Frame::new().fill(GREY8).inner_margin(Margin::symmetric(8, 3));
        egui::Panel::top("menu").frame(bar).show_separator_line(false).show(ui, |ui| self.menu_bar(ui, frame));
        egui::Panel::bottom("status")
            .frame(bar.inner_margin(Margin::symmetric(10, 4)))
            .show_separator_line(false)
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::bottom("docks")
            .frame(egui::Frame::new().fill(GREY8).inner_margin(Margin::symmetric(4, 4)))
            .show_separator_line(false)
            .resizable(false)
            .exact_size(DOCK_HEIGHT)
            .show(ui, |ui| self.docks(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(GREY8).inner_margin(Margin::same(6)))
            .show(ui, |ui| self.preview_area(ui));
        self.settings_dialog(&ctx, frame);
        self.diagnostics_dialog(&ctx);
        self.update_dialog(&ctx);
        self.exit_dialog(&ctx);
        // The meters were just updated: a sound that woke the window keeps it drawing.
        ctx.request_repaint_after(repaint_interval(self.timer(), &self.meters));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        #[cfg(windows)]
        crate::platform::sys::stop_show_requests();
        if self.window_place.is_some() {
            self.config.window = self.window_place;
        }
        // Saved first, in case finishing the recording hangs.
        let _ = self.config.save();
        if let Some(path) = finish_on_exit(std::mem::replace(&mut self.rec, RecState::Idle)) {
            self.config.recording_finished(&path);
            let _ = self.config.save();
        }
        for job in self.jobs.drain(..) {
            let _ = job.join();
        }
        // The rest is repaired at the next start.
        if let Some(Ok((path, result))) = self.repairing.take().map(JoinHandle::join) {
            self.recording_repaired(path, result);
        }
    }
}

/// "01:02:03".
pub fn clock(time: Duration) -> String {
    let secs = time.as_secs();
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// The name alone: the status bar has links to the file, and its whole path often did not fit.
fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()
}

fn saved(text: String, file: PathBuf) -> Status {
    Status { text, file: Some(file), error: false }
}

/// `copied`: how copying it to the clipboard went, if it was to be copied.
fn screenshot_saved(path: PathBuf, copied: Option<Result<(), String>>) -> Status {
    let name = file_name(&path);
    let text = match copied {
        None => tr!("Captura guardada: {}", "Screenshot saved: {}", name),
        Some(Ok(())) => tr!("Captura copiada y guardada: {}", "Screenshot copied and saved: {}", name),
        Some(Err(e)) => tr!("Captura no copiada ({}), guardada: {}", "Screenshot not copied ({}), saved: {}", e, name),
    };
    saved(text, path)
}

fn failed(text: String) -> Status {
    Status { text, file: None, error: true }
}

/// Never leaves the MP4 half-written when the app closes mid-recording or mid-save. Returns the
/// recording if it was finished whole.
fn finish_on_exit(rec: RecState) -> Option<PathBuf> {
    match rec {
        RecState::Active { session, mixer, .. } => {
            drop(mixer);
            let (encoder, _) = session.stop();
            encoder?.finish()?.finish().ok()
        }
        // The saving thread owns the MP4 until it sends its result. Exiting on a separate
        // UI deadline could cut it short while the encoder or writer is still finishing.
        RecState::Saving(rx) => rx.recv().ok()?.ok(),
        RecState::Idle => None,
    }
}

impl DiskMeter {
    /// `dir`: the recordings' folder while recording, None otherwise.
    fn update(&mut self, dir: Option<&Path>) {
        let Some(dir) = dir else { return *self = Self::default() };
        if let Some(answer) = &self.asked {
            match answer.try_recv() {
                Ok(free) => self.free = free,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            self.asked = None;
        }
        if self.checked.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.checked = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.asked = Some(rx);
        let dir = dir.to_owned();
        thread::spawn(move || tx.send(crate::platform::sys::free_space(&dir)));
    }
}

/// A file or disk size as the system's file manager shows it: 1024-based, with a decimal only
/// below 10, so a recording of a still screen does not read 0 MB for its first seconds.
fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / (1u64 << 20) as f64;
    let gb = mb / 1024.0;
    if gb >= 1024.0 {
        format!("{:.1} TB", gb / 1024.0)
    } else if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

impl CpuMeter {
    fn update(&mut self) {
        let now = Instant::now();
        if self.last.is_some_and(|(at, _)| now.duration_since(at) < Duration::from_secs(1)) {
            return;
        }
        let Some(cpu) = crate::platform::sys::process_cpu_time() else { return };
        if let Some((at, before)) = self.last {
            let cores = thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            let wall = now.duration_since(at).as_secs_f64() * 1e7; // 100 ns units
            self.percent = (cpu.saturating_sub(before)) as f64 / wall / cores * 100.0;
        }
        self.last = Some((now, cpu));
    }
}

/// Whether the window is not shown, so the capture need not make preview pictures. Windows says
/// when the window is minimized (`visible`); Wayland never does, but there the compositor stops
/// asking for frames, so the window is not drawn. A shown window draws at least once a second
/// (`repaint_interval`).
fn preview_hidden(visible: Option<bool>, since_drawn: Duration) -> bool {
    visible == Some(false) || since_drawn > Duration::from_secs(3)
}

/// How soon to draw again. Meters move at 15 fps while there is sound. The recording timer, at
/// `timer` and counting, shows whole seconds: the window wakes just after the next one begins (if
/// the recording is a little behind then, it wakes again just after, so no second is skipped).
/// Otherwise only the CPU figure changes, once a second (an input that starts to make sound wakes
/// it at once, hotkeys and the tray wake it, and the preview and camera wake it for new pictures).
fn repaint_interval(timer: Option<Duration>, meters: &[f32]) -> Duration {
    if meters.iter().any(|m| *m > METER_FLOOR) {
        METER_FRAME
    } else if let Some(timer) = timer {
        Duration::from_secs(1) - Duration::from_nanos(timer.subsec_nanos().into()) + TIMER_LATE
    } else {
        Duration::from_secs(1)
    }
}

/// How long after the timer's next second the window wakes, so that the recording has reached it.
const TIMER_LATE: Duration = Duration::from_millis(20);

/// A camera picture as egui draws it, made in one go.
fn camera_image(frame: &CameraFrame) -> egui::ColorImage {
    let pixels = frame.bgra.as_chunks::<4>().0.iter().map(|&[b, g, r, a]| Color32::from_rgba_unmultiplied(r, g, b, a)).collect();
    egui::ColorImage::new([frame.width as usize, frame.height as usize], pixels)
}

/// How early a camera picture may go on screen: the window is woken for it at about the time due.
const CAMERA_EARLY: Duration = Duration::from_millis(4);

/// When the camera's next picture is due if one goes on screen `now`, or `None` if it waits
/// until `due` (`None`: none is on screen yet). A camera picture goes with each new picture of the
/// screen, which come at most at the preview's rate: the two share one pass of the window instead
/// of one each. Its own clock then waits half an interval more than one, so that it only comes due
/// while the screen sends no pictures (a still screen sends none).
fn camera_picture_now(due: Option<Instant>, now: Instant, with_screen: bool, interval: Duration) -> Option<Instant> {
    let Some(due) = due else { return Some(now + interval) };
    if with_screen {
        return Some(now + interval + interval / 2);
    }
    (now + CAMERA_EARLY >= due).then(|| next_camera_due(due, now, interval))
}

/// When the camera's picture after one shown `now` is due, one `interval` after the one that was
/// `due`, so that a late one does not lower the rate; after more than an interval late it starts
/// again from `now` instead of catching up.
fn next_camera_due(due: Instant, now: Instant, interval: Duration) -> Instant {
    if now < due + interval { due + interval } else { now + interval }
}

/// The time between two preview pictures.
fn preview_interval(fps: u32) -> Duration {
    Duration::from_secs(1) / fps.max(1)
}

fn waiting_for_the_folder() -> &'static str {
    tr!("Esperando a que responda la carpeta de grabaciones…", "Waiting for the recordings folder to answer…")
}

/// A local time (year, month, day, hour, minute, second) as file names show it:
/// `2026-10-18 17-43-13`.
fn time_stamp([year, month, day, hour, minute, second]: [u32; 6]) -> String {
    format!("{year:04}-{month:02}-{day:02} {hour:02}-{minute:02}-{second:02}")
}

/// `dir/stem.ext`, or `dir/stem (2).ext` and so on if that is taken: never one that exists or was
/// named before this run, since two saves can come in the same second and files are written
/// in the background.
fn unused_name(dir: &Path, stem: &str, ext: &str, named: &Mutex<HashSet<PathBuf>>) -> PathBuf {
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") }))
        // Not locked while the drive is asked: another save, in another folder, need not wait for it.
        .find(|p| !named.lock().unwrap().contains(p) && !p.exists() && named.lock().unwrap().insert(p.clone()))
        .expect("an unused name")
}

/// A typed recording path that is empty or relative would put recordings wherever Tinycorder was
/// started from: the previous folder is kept instead.
fn typed_output_dir(typed: PathBuf, previous: &Path) -> PathBuf {
    // Windows makes "D:\Videos " as "D:\Videos", and then finds nothing to save in under that name.
    let typed = match typed.to_str() {
        Some(text) if cfg!(windows) => PathBuf::from(text.trim()),
        _ => typed,
    };
    if typed.is_absolute() { typed } else { previous.to_owned() }
}

/// The volume sliders' handle, a little smaller than egui's (9.6 at this height).
const VOLUME_HANDLE_RADIUS: f32 = 7.0;

/// A mixer volume slider `width` wide: 100 % in the middle, up to +12 dB for a quiet source, with
/// a mark at 100 %. Drawn here rather than with egui's slider, which jumps to any click: this one
/// moves only when dragged by its handle, so a stray click changes nothing, and a double click
/// goes back to 100 %. Only the handle lights up, under the pointer or dragged; the cursor stays
/// the same. With focus (Tab) the arrow keys step it, and a screen reader, which calls it `name`,
/// can step or set it in percent. Whether it changed.
fn volume_slider(ui: &mut egui::Ui, name: &str, volume: &mut f32, muted: bool, width: f32) -> bool {
    const STEP: f32 = 0.05;
    let old = *volume;
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, ui.spacing().interact_size.y), egui::Sense::click_and_drag());
    let radius = VOLUME_HANDLE_RADIUS;
    let track = rect.left() + radius..=rect.right() - radius;
    let handle_x = |v: f32| egui::remap_clamp(v, 0.0..=MAX_VOLUME, track.clone());

    // Where the handle was taken, from its center, kept for the drag; none if taken beside it.
    let grab_id = response.id.with("grab");
    if response.drag_started() {
        let offset = ui.input(|i| i.pointer.press_origin()).map(|p| p.x - handle_x(old)).filter(|o| o.abs() <= radius + 2.0);
        ui.data_mut(|d| d.insert_temp(grab_id, offset));
    }
    let grab = ui.data(|d| d.get_temp::<Option<f32>>(grab_id)).flatten().filter(|_| response.dragged());
    if let (Some(offset), Some(p)) = (grab, response.interact_pointer_pos()) {
        *volume = egui::remap_clamp(p.x - offset, track.clone(), 0.0..=MAX_VOLUME);
    }
    if response.drag_stopped() {
        ui.data_mut(|d| d.remove::<Option<f32>>(grab_id));
    }
    if response.double_clicked() {
        *volume = 1.0;
    }
    let (mut steps, percent) = ui.input(|i| {
        use egui::accesskit::{Action, ActionData};
        let steps = i.num_accesskit_action_requests(response.id, Action::Increment) as f32 - i.num_accesskit_action_requests(response.id, Action::Decrement) as f32;
        let percent = i.accesskit_action_requests(response.id, Action::SetValue).filter_map(|request| match &request.data {
            Some(ActionData::NumericValue(percent)) => Some(*percent as f32),
            Some(ActionData::Value(text)) => text.trim_end_matches([' ', '%']).trim().parse().ok(),
            _ => None,
        });
        (steps, percent.filter(|percent: &f32| percent.is_finite()).last())
    });
    if let Some(percent) = percent {
        *volume = (percent / 100.0).clamp(0.0, MAX_VOLUME);
    }
    if response.has_focus() {
        // The arrows step the volume instead of moving the focus.
        let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        steps += ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
    }
    if steps != 0.0 {
        // On whole steps, so that 100 % stays exactly 100 %.
        *volume = ((*volume / STEP).round() + steps).clamp(0.0, MAX_VOLUME / STEP) * STEP;
    }
    if *volume != old {
        response.mark_changed();
    }
    let percent = f64::from(*volume * 100.0).round();
    response.widget_info(|| egui::WidgetInfo::slider(true, percent, name));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        use egui::accesskit::Action;
        node.set_value(format!("{percent} %"));
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(f64::from(MAX_VOLUME * 100.0));
        node.set_numeric_value_step(f64::from(STEP * 100.0));
        node.add_action(Action::SetValue);
        // A click by itself does nothing here.
        node.remove_action(Action::Click);
        if *volume < MAX_VOLUME {
            node.add_action(Action::Increment);
        }
        if *volume > 0.0 {
            node.add_action(Action::Decrement);
        }
    });

    let x = handle_x(*volume);
    let on_handle = response.hover_pos().is_some_and(|p| (p.x - x).abs() <= radius + 2.0);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let corner = ui.visuals().widgets.inactive.corner_radius;
        let y = rect.center().y;
        // The mark first, so it shows above and below the rail and the handle covers it.
        painter.line_segment([pos2(rect.center().x, y - radius), pos2(rect.center().x, y + radius)], Stroke::new(1.5, TEXT_MUTED));
        let rail_radius = ui.spacing().slider_rail_height / 2.0;
        let rail = Rect::from_min_max(pos2(rect.left(), y - rail_radius), pos2(rect.right(), y + rail_radius));
        painter.rect_filled(rail, corner, GREY7);
        painter.rect_filled(Rect::from_min_max(rail.min, pos2(x, rail.max.y)), corner, if muted { GREY3 } else { PRIMARY_LIGHT });
        let lit = grab.is_some() || on_handle || response.has_focus();
        painter.circle_filled(pos2(x, y), radius + if lit { 1.0 } else { 0.0 }, if lit { Color32::WHITE } else { TEXT_LIGHT });
    }
    *volume != old
}

/// Slider position (0..MAX_VOLUME) to linear gain; squared for a more natural loudness curve.
fn channel_gain(volume: f32, muted: bool) -> f32 {
    if muted { 0.0 } else { volume * volume }
}

/// The saved source: the one with the saved name, or else the only window of the same
/// application, as a window's title changes (Discord's shows the channel). With several, which
/// one was meant is not known. Store apps (ApplicationFrameHost.exe) and folders (explorer.exe)
/// share their executable with unrelated windows, so they need the same name.
fn saved_source<'a>(sources: &'a [Source], label: &str) -> Option<&'a Source> {
    let display = |s: &&Source| matches!(s.id, SourceId::Monitor(_)) && same_display(&s.label, label);
    sources.iter().find(|s| s.label == label).or_else(|| sources.iter().find(display)).or_else(|| {
        let app = window_app(label).filter(|app| !["ApplicationFrameHost.exe", "explorer.exe"].iter().any(|h| app.eq_ignore_ascii_case(h)))?;
        let mut same = sources
            .iter()
            .filter(|s| matches!(s.id, SourceId::Window(_)) && window_app(&s.label).is_some_and(|a| a.eq_ignore_ascii_case(app)));
        let only = same.next()?;
        same.next().is_none().then_some(only)
    })
}

/// Whether two names are of the same display.
fn same_display(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (display_name(a), display_name(b)) else { return false };
    // On Linux the monitor's name is its connector's (HDMI-1), which no other has; the number
    // changes with the main monitor.
    a == b || (cfg!(target_os = "linux") && !a.1.is_empty() && a.1 == b.1)
}

/// A display's number and its monitor's name, from "Display 1 (1920×1080) DELL": without the word,
/// which is another in each language, and the size, which another resolution or a rotation changes.
fn display_name(label: &str) -> Option<(&str, &str)> {
    // Chinese has brackets of its own, without the space. A monitor's own name may have some too.
    let (number, rest) = label.split_once(['(', '（'])?;
    let number = number.trim_end();
    let digits = &number[number.trim_end_matches(|c: char| c.is_ascii_digit()).len()..];
    (!digits.is_empty()).then_some((digits, rest.split_once([')', '）'])?.1.trim_start()))
}

/// The executable at the end of a window's name ("title — app.exe"); the title may contain " — ".
fn window_app(label: &str) -> Option<&str> {
    label.rsplit_once(" — ").map(|(_, app)| app).filter(|app| !app.is_empty())
}

/// `id` if it is one of `devices`.
fn connected<'a>(id: &'a Option<String>, devices: &[Device]) -> Option<&'a str> {
    id.as_deref().filter(|id| devices.iter().any(|d| d.id == *id))
}

/// Desktop audio leaves out the application captured on its own (`app`), which it would
/// otherwise repeat. Leaving a process out is not tied to an output device, so with a chosen
/// one (`system_device`) desktop audio stays that device's whole output.
fn system_kind(app: Option<InputKind>, system_device: Option<&str>) -> InputKind {
    match (app, system_device) {
        (Some(InputKind::Application(pid)), None) => InputKind::SystemExcept(pid),
        _ => InputKind::System,
    }
}

/// Where `region` of a `source`-sized image falls on the preview `canvas`.
fn region_rect(region: Region, canvas: Rect, source: (u32, u32)) -> Rect {
    let scale = vec2(canvas.width() / source.0 as f32, canvas.height() / source.1 as f32);
    let min = canvas.min + vec2(region.x as f32, region.y as f32) * scale;
    Rect::from_min_size(min, vec2(region.width as f32, region.height as f32) * scale)
}

/// The region a drag over the preview picked; one too short for a region (a mis-click) leaves
/// `previous` as it was.
fn picked_region(previous: Option<Region>, selection: Rect, canvas: Rect, source: (u32, u32)) -> Option<Region> {
    region_from_rect(selection, canvas, source).or(previous)
}

/// The source region under `selection` on the preview `canvas`.
fn region_from_rect(selection: Rect, canvas: Rect, source: (u32, u32)) -> Option<Region> {
    let scale = vec2(source.0 as f32 / canvas.width(), source.1 as f32 / canvas.height());
    let min = (selection.min - canvas.min) * scale;
    let size = selection.size() * scale;
    let px = |v: f32| v.round().max(0.0) as u32;
    Region { x: px(min.x), y: px(min.y), width: px(size.x), height: px(size.y) }.fit(source)
}

/// The largest 9:16 region of the source, centred on `at` of the preview `canvas` as far as it fits.
fn whole_vertical_region(at: egui::Pos2, canvas: Rect, source: (u32, u32)) -> Option<Region> {
    let height = source.1.min(source.0 * 16 / 9);
    let (width, height) = vertical_size(height, source.0);
    let at = (at - canvas.min) / canvas.size();
    let start = |at: f32, side: u32, whole: u32| (at * whole as f32 - side as f32 / 2.0).round().clamp(0.0, (whole - side) as f32) as u32;
    Region { x: start(at.x, width, source.0), y: start(at.y, height, source.1), width, height }.fit(source)
}

/// The 9:16 region a drag over the preview `canvas` draws from `start`; `None` for one so small
/// that it was a click.
fn drawn_vertical_region(start: egui::Pos2, end: egui::Pos2, canvas: Rect, source: (u32, u32)) -> Option<Region> {
    let scale = vec2(source.0 as f32, source.1 as f32) / canvas.size();
    let start = (canvas.clamp(start) - canvas.min) * scale;
    let drag = (end - canvas.min) * scale - start;
    // As big as the drag in the direction it went further, within the source.
    let room = |start: f32, drag: f32, whole: u32| if drag < 0.0 { start } else { whole as f32 - start };
    let height = drag.y.abs().max(drag.x.abs() * 16.0 / 9.0).min(room(start.y, drag.y, source.1)).min(room(start.x, drag.x, source.0) * 16.0 / 9.0);
    if height < 100.0 {
        return None;
    }
    let (width, height) = vertical_size(height as u32, source.0);
    let from = |start: f32, drag: f32, side: u32, whole: u32| {
        let at = if drag < 0.0 { start - side as f32 } else { start };
        (at.round().max(0.0) as u32).min(whole - side)
    };
    Region { x: from(start.x, drag.x, width, source.0), y: from(start.y, drag.y, height, source.1), width, height }.fit(source)
}

/// A 9:16 picture this tall or 1 pixel less, within a source `widest` wide: both sides even, as
/// H.264 needs, which leaves the width less than a pixel from 9:16.
fn vertical_size(height: u32, widest: u32) -> (u32, u32) {
    let height = height & !1;
    let width = (f64::from(height) * 9.0 / 32.0).round() as u32 * 2;
    (width.min(widest & !1), height)
}

/// Dims the preview outside `inner` and outlines it.
fn outline_region(painter: &egui::Painter, canvas: Rect, inner: Rect) {
    let shade = Color32::from_black_alpha(140);
    for part in [
        Rect::from_min_max(canvas.min, pos2(canvas.max.x, inner.min.y)),
        Rect::from_min_max(pos2(canvas.min.x, inner.max.y), canvas.max),
        Rect::from_min_max(pos2(canvas.min.x, inner.min.y), pos2(inner.min.x, inner.max.y)),
        Rect::from_min_max(pos2(inner.max.x, inner.min.y), pos2(canvas.max.x, inner.max.y)),
    ] {
        if part.is_positive() {
            painter.rect_filled(part, 0.0, shade);
        }
    }
    painter.rect_stroke(inner, 0.0, Stroke::new(1.5, PRIMARY_LIGHT), egui::StrokeKind::Inside);
}

/// Draws the webcam onto an RGBA screenshot where the recording would show it.
fn paste_camera(rgba: &mut [u8], width: u32, height: u32, frame: &CameraFrame, place: Place) {
    let (x, y, w, h) = camera::overlay_rect((width, height), (frame.width, frame.height), place);
    let scaled = camera::resize(&frame.bgra, (frame.width, frame.height), (w, h));
    // The overlay is at least 2×2: on a picture 1 pixel wide or high it is cut to the picture.
    let (cols, rows) = (w.min(width.saturating_sub(x)) as usize, h.min(height.saturating_sub(y)) as usize);
    if cols == 0 {
        return;
    }
    for (row, src) in scaled.chunks(w as usize * 4).enumerate().take(rows) {
        let start = ((y as usize + row) * width as usize + x as usize) * 4;
        for (dst, &[b, g, r, a]) in rgba[start..start + cols * 4].as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
            *dst = [r, g, b, a];
        }
    }
}

/// One of the three panels at the bottom, `size` big, set apart from the window by its lighter fill
/// and from its darker title strip. `beside` goes at the right of the title.
fn dock(ui: &mut egui::Ui, title: &str, size: Vec2, app: &mut App, beside: impl FnOnce(&mut App, &mut egui::Ui), content: impl FnOnce(&mut App, &mut egui::Ui)) {
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        egui::Frame::new().fill(DOCK).corner_radius(CORNER).show(ui, |ui| {
            ui.set_min_size(size);
            ui.set_max_width(size.x);
            ui.spacing_mut().item_spacing.y = 0.0;
            let round = CORNER as u8;
            let top = CornerRadius { nw: round, ne: round, sw: 0, se: 0 };
            egui::Frame::new().fill(GREY7).corner_radius(top).inner_margin(Margin { left: 8, right: 4, top: 0, bottom: 0 }).show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.label(title_text(ui, title, 13.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| beside(app, ui));
                });
            });
            egui::Frame::new().inner_margin(Margin::same(8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(ui.available_height());
                ui.spacing_mut().item_spacing.y = 4.0;
                content(app, ui);
            });
        });
    });
}

/// A row of the Sources list: an icon for what it is, its name, and `below` it the rest. `menu`: a
/// click opens its options, as the dots at its end say.
fn list_row(ui: &mut egui::Ui, icon: Icon, name: &str, below: &str, fill: Color32, menu: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, menu, name));
    describe(&response, below);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let painter = ui.painter();
    painter.rect_filled(rect, CORNER, if menu && (open || response.hovered()) { fill.lerp_to_gamma(PRIMARY_LIGHT, 0.25) } else { fill });
    focus_ring(painter, rect, &response);
    paint_icon(painter, icon, pos2(rect.left() + 20.0, rect.center().y), 8.0, TEXT_LIGHT);
    let left = rect.left() + 38.0;
    if menu {
        for x in [-5.0, 0.0, 5.0] {
            painter.circle_filled(pos2(rect.right() - 18.0 + x, rect.center().y), 1.6, if response.hovered() { Color32::WHITE } else { TEXT_SOFT });
        }
    }
    let room = rect.right() - if menu { 32.0 } else { 10.0 } - left;
    two_lines(ui, pos2(left, rect.center().y), room, name, below, TEXT_SOFT);
    if menu {
        response.on_hover_text(format!("{name}\n{below}\n{}", tr!("Haz clic para ver sus opciones", "Click for its options")))
    } else {
        response.on_hover_text(format!("{name}\n{below}"))
    }
}

/// The options of a row of the Sources list, opened next to it by a click or a right-click.
fn row_menu(row: &egui::Response, content: impl FnOnce(&mut egui::Ui)) {
    let open = (row.clicked() || row.secondary_clicked()).then_some(egui::SetOpenCommand::Toggle);
    egui::Popup::menu(row).open_memory(open).show(content);
}

/// A menu's entry that opens another, with an icon before its name.
fn icon_menu(ui: &mut egui::Ui, icon: Icon, text: &str, content: impl FnOnce(&mut egui::Ui)) {
    let place = egui::Atom::custom(egui::IdSalt::new("icon"), vec2(18.0, 14.0));
    let entry = ui.menu_button((place, text), content).response;
    paint_icon(ui.painter(), icon, pos2(entry.rect.left() + ui.spacing().button_padding.x + 6.0, entry.rect.center().y), 6.5, TEXT_LIGHT);
}

/// A text that does something when clicked, such as a link: it shows the pointing hand, as links
/// do, not the I-beam of a text that can be selected.
fn clickable_text(ui: &mut egui::Ui, label: egui::Label) -> egui::Response {
    let response = ui.add(label.selectable(false).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
    // A link to a screen reader too, which reads a link's name, not its value as a text's.
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::Role::Link);
        if let Some(text) = node.value().map(str::to_owned) {
            node.set_label(text);
            node.clear_value();
        }
    });
    response
}

/// Has a screen reader say this text when it appears or changes, wherever the focus is.
fn announced(text: &egui::Response) {
    text.ctx.accesskit_node_builder(text.id, |node| node.set_live(egui::accesskit::Live::Polite));
}

/// Gives a screen reader `hint` to say after the name of a control, instead of its tooltip.
fn describe(control: &egui::Response, hint: &str) {
    control.ctx.accesskit_node_builder(control.id, |node| if hint.is_empty() { node.clear_description() } else { node.set_description(hint) });
}

/// Has a screen reader call a button `name`, for one whose drawing or text does not say enough, with
/// `hint` after it. Its tooltip goes first: it would say the name twice.
fn called(button: egui::Response, name: impl FnOnce() -> String, hint: &str) -> egui::Response {
    button.ctx.accesskit_node_builder(button.id, |node| node.set_label(name()));
    describe(&button, hint);
    button
}

/// The name of a `setting`, for its control: both are only drawn there, so a screen reader is told.
#[derive(Clone, Copy)]
struct RowName<'a> {
    id: egui::Id,
    hint: &'a str,
}

impl RowName<'_> {
    /// Calls `control` as the row is called, with the row's hint.
    fn names(self, control: egui::Response) -> egui::Response {
        describe(&control, self.hint);
        control.labelled_by(self.id)
    }
}

/// Whether something reads the window: a screen reader, or another program that asks the system
/// what it shows.
fn read_aloud(ctx: &egui::Context) -> bool {
    ctx.has_accesskit_node(egui::accesskit_root_id())
}

/// Whether the dialog `id` opens now and is read aloud: a screen reader says nothing of it until the
/// focus is in it. Otherwise the focus stays out, as a control would light up for nothing.
fn opens_for_a_screen_reader(ctx: &egui::Context, id: &str) -> bool {
    let layer = egui::Modal::default_area(egui::Id::unique(id)).layer();
    read_aloud(ctx) && !ctx.memory(|m| m.areas().visible_last_frame(&layer))
}

/// Drops what a screen reader asks of the controls behind a dialog and of the disabled ones, which the
/// mouse and the keyboard cannot use either: egui lets it through, and it could stop a recording that
/// Exit asks about, or change a setting that is locked while recording. A disabled one can still be
/// scrolled to, to be read.
fn drop_requests_out_of_reach(ctx: &egui::Context, events: &mut Vec<egui::Event>) {
    events.retain(|event| {
        let egui::Event::AccessKitActionRequest(request) = event else { return true };
        let target = ctx.viewport(|v| {
            let mut widgets = v.prev_pass.widgets.layers().flat_map(|(_, widgets)| widgets);
            widgets.find(|w| w.id.accesskit_id() == request.target_node).map(|w| (w.layer_id, w.enabled))
        });
        target.is_none_or(|(layer, enabled)| {
            (enabled || request.action == egui::accesskit::Action::ScrollIntoView) && ctx.memory(|m| m.is_above_modal_layer(layer))
        })
    });
}

/// The title at the top of a dialog, which a screen reader calls the dialog by.
fn dialog_title(ui: &mut egui::Ui, text: &str) {
    let title = ui.label(title_text(ui, text, 17.0));
    if let Some(dialog) = ui.stack().iter().find(|ui| ui.kind() == Some(egui::UiKind::Modal)) {
        ui.ctx().accesskit_node_builder(dialog.unique_id, |node| node.push_labelled_by(title.id.accesskit_id()));
    }
}

/// The frame of the window's dialogs.
fn dialog_frame() -> egui::Frame {
    egui::Frame::new().fill(GREY7).stroke(Stroke::new(1.0, GREY4)).corner_radius(10).inner_margin(18)
}

/// One of the pages of Settings, on their list.
fn page_button(ui: &mut egui::Ui, icon: Icon, name: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name));
    let painter = ui.painter();
    let fill = if selected { PRIMARY } else if response.hovered() { DOCK } else { Color32::TRANSPARENT };
    painter.rect_filled(rect, CORNER, fill);
    focus_ring(painter, rect, &response);
    paint_icon(painter, icon, pos2(rect.left() + 19.0, rect.center().y), 7.0, TEXT_LIGHT);
    let galley = fitted(ui, name, [13.5, 12.5, 11.5], rect.width() - 44.0, Color32::WHITE);
    painter.galley(pos2(rect.left() + 36.0, rect.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
    response
}

/// A group of settings: its title, and its rows together on a lighter ground.
fn card(ui: &mut egui::Ui, title: &str, rows: impl FnOnce(&mut egui::Ui)) {
    ui.label(title_text(ui, title, 13.0).color(TEXT_SOFT));
    ui.add_space(2.0);
    egui::Frame::new().fill(DOCK).corner_radius(CORNER).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        rows(ui);
    });
    ui.add_space(10.0);
}

/// How far the rows of a `card` stay from its sides.
const ROW_MARGIN: f32 = 14.0;

fn row_height(hint: &str) -> f32 {
    if hint.is_empty() { 44.0 } else { 52.0 }
}

/// The line between a row of a `card` and the one above it.
fn row_line(ui: &egui::Ui) {
    if ui.min_rect().height() > 0.0 {
        let y = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, GREY7));
    }
}

/// A row of a `card`: `control` at its right, laid out from there, and `name` in the room left, with
/// `hint` below. A row without a name goes on with the one above.
fn setting(ui: &mut egui::Ui, name: &str, hint: &str, control: impl FnOnce(&mut egui::Ui, RowName)) {
    if !name.is_empty() {
        row_line(ui);
    }
    let size = vec2(ui.available_width(), if name.is_empty() { 34.0 } else { row_height(hint) });
    let (rect, row) = ui.allocate_exact_size(size, Sense::hover());
    if !name.is_empty() {
        row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
    }
    let inner = rect.shrink2(vec2(ROW_MARGIN, 0.0));
    let place = egui::UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(if name.is_empty() { Align::Min } else { Align::Center }));
    let mut place = ui.new_child(place);
    place.spacing_mut().item_spacing.x = 8.0;
    control(&mut place, RowName { id: row.id, hint });
    row_text(ui, inner.left_center(), place.min_rect().left() - 12.0 - inner.left(), name, hint);
}

/// A setting that is on or off: the whole row turns it.
fn setting_switch(ui: &mut egui::Ui, name: &str, hint: &str, on: &mut bool) -> egui::Response {
    row_line(ui);
    let (rect, mut response) = ui.allocate_exact_size(vec2(ui.available_width(), row_height(hint)), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, enabled, *on, name));
    describe(&response, hint);
    let inner = rect.shrink2(vec2(ROW_MARGIN, 0.0));
    let switch = Rect::from_center_size(pos2(inner.right() - SWITCH.x / 2.0, rect.center().y), SWITCH);
    if response.hovered() {
        ui.painter().rect_filled(rect.shrink(3.0), CORNER - 2.0, CARD);
    }
    focus_ring(ui.painter(), rect.shrink(2.0), &response);
    paint_switch(ui, response.id, switch, *on, enabled);
    row_text(ui, inner.left_center(), switch.left() - 12.0 - inner.left(), name, hint);
    response
}

fn row_text(ui: &egui::Ui, left: egui::Pos2, room: f32, name: &str, hint: &str) {
    if hint.is_empty() {
        let galley = fitted(ui, name, [13.5, 12.5, 11.5], room, Color32::WHITE);
        ui.painter().galley(pos2(left.x, left.y - galley.size().y / 2.0), galley, Color32::WHITE);
    } else {
        two_lines(ui, left, room, name, hint, TEXT_MUTED);
    }
}

/// How much data a recording with some settings makes, to say it beside them.
struct Rate {
    size: (u32, u32),
    fps: u32,
    audio_tracks: usize,
}

impl Rate {
    /// For what `c` records of a source of `source` pixels.
    fn new(c: &Config, source: (u32, u32)) -> Self {
        let area = match c.recorded_region().and_then(|r| r.fit(source)) {
            Some(region) => (region.width, region.height),
            None => crate::config::canvas_size(c.stretches(), source),
        };
        let size = c.resolution.apply(area);
        let inputs = [c.system_audio, c.mic, c.app_audio.is_some()].into_iter().filter(|on| *on).count();
        Self { size, fps: crate::config::fitting_fps(c.fps, size), audio_tracks: audio_tracks(inputs, c.separate_audio_tracks) }
    }

    /// In `seconds`, with its sound (192 kbit/s a track). It is an average the encoder keeps to:
    /// less is needed for a picture that hardly moves.
    fn bytes(&self, quality: Quality, seconds: u64) -> u64 {
        (u64::from(quality.bitrate(self.size.0, self.size.1, self.fps)) + 192_000 * self.audio_tracks as u64) * seconds / 8
    }
}

/// A title, in the semibold title font once the fonts are loaded.
fn title_text(ui: &egui::Ui, text: &str, size: f32) -> RichText {
    RichText::new(text).family(title_family(ui)).size(size).color(Color32::WHITE)
}

fn title_family(ui: &egui::Ui) -> egui::FontFamily {
    let family = egui::FontFamily::Name(TITLE_FONT.into());
    let loaded = ui.ctx().fonts(|f| f.definitions().families.contains_key(&family));
    if loaded { family } else { egui::FontFamily::Proportional }
}

/// Stereo volume meter: dual L/R bars with colour zones, peak hold, and dB scale.
/// `numbers`: under the scale's marks, the dB they stand for.
fn meter(ui: &mut egui::Ui, db: [f32; 2], peak_db: [f32; 2], muted: bool, numbers: bool) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, if numbers { 22.0 } else { 12.0 }), Sense::hover());
    let bars_top = rect.top();
    let bar_h = 4.0;
    let gap = 1.0;
    let bars_bottom = bars_top + bar_h * 2.0 + gap;
    let painter = ui.painter();
    let x_of = |db: f32| rect.left() + width * ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let zones = if muted {
        [
            (-60.0, -20.0, GREY4, GREY1),
            (-20.0, -9.0, GREY4, GREY1),
            (-9.0, 0.0, GREY4, GREY1),
        ]
    } else {
        [
            (-60.0, -20.0, GREEN_DIM, GREEN),
            (-20.0, -9.0, YELLOW_DIM, YELLOW),
            (-9.0, 0.0, RED_DIM, RED),
        ]
    };
    for ch in 0..2 {
        let y0 = bars_top + ch as f32 * (bar_h + gap);
        let bar = Rect::from_min_size(pos2(rect.left(), y0), vec2(width, bar_h));
        let level = x_of(db[ch]);
        for (from, to, dim, lit) in zones {
            let zone = Rect::from_x_y_ranges(x_of(from)..=x_of(to), bar.y_range());
            // The bar's two ends are round.
            let left = if from == -60.0 { 2 } else { 0 };
            let right = if to == 0.0 { 2 } else { 0 };
            painter.rect_filled(zone, CornerRadius { nw: left, sw: left, ne: right, se: right }, dim);
            if level > zone.left() {
                let right = if level >= bar.right() { right } else { 0 };
                painter.rect_filled(Rect::from_x_y_ranges(zone.left()..=level.min(zone.right()), bar.y_range()), CornerRadius { nw: left, sw: left, ne: right, se: right }, lit);
            }
        }
        if !muted && peak_db[ch] > -60.0 {
            let px = x_of(peak_db[ch]).clamp(bar.left() + 1.0, bar.right() - 1.0);
            let peak_color = if peak_db[ch] >= -9.0 {
                RED
            } else if peak_db[ch] >= -20.0 {
                YELLOW
            } else {
                GREEN
            };
            painter.line_segment([pos2(px, bar.top()), pos2(px, bar.bottom())], Stroke::new(2.0, peak_color));
        }
    }
    for tick in [-60, -50, -40, -30, -20, -10, 0] {
        let x = x_of(tick as f32);
        painter.line_segment([pos2(x, bars_bottom + 1.0), pos2(x, bars_bottom + 3.0)], Stroke::new(1.0, GREY1));
        let align = match tick {
            -60 => Align2::LEFT_TOP,
            0 => Align2::RIGHT_TOP,
            _ => Align2::CENTER_TOP,
        };
        if !numbers {
            continue;
        }
        painter.text(pos2(x, bars_bottom + 3.0), align, tick.to_string(), FontId::proportional(9.0), TEXT_MUTED);
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Record,
    Stop,
    Pause,
    Play,
    Save,
    Check,
    Display,
    Window,
    Camera,
    Speaker,
    Mic,
    Photo,
    Folder,
    Sliders,
    Keyboard,
}

/// Draws an icon centred on `c`; drawn with shapes because the bundled fonts lack these glyphs.
fn paint_icon(painter: &egui::Painter, icon: Icon, c: egui::Pos2, s: f32, color: Color32) {
    match icon {
        Icon::Record => {
            painter.circle_filled(c, s * 0.8, color);
        }
        Icon::Pause => {
            let bar = vec2(s * 0.55, s * 1.8);
            painter.rect_filled(Rect::from_center_size(c - vec2(s * 0.45, 0.0), bar), 1.0, color);
            painter.rect_filled(Rect::from_center_size(c + vec2(s * 0.45, 0.0), bar), 1.0, color);
        }
        Icon::Play => {
            let pts = vec![c + vec2(-s * 0.7, -s), c + vec2(-s * 0.7, s), c + vec2(s, 0.0)];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Stop => {
            painter.rect_filled(pixel_rect(painter, c, s, [-0.8, -0.8, 0.8, 0.8]), 1.0, color);
        }
        Icon::Check => {
            let pts = vec![c + vec2(-s * 0.8, 0.0), c + vec2(-s * 0.25, s * 0.6), c + vec2(s * 0.85, -s * 0.65)];
            painter.add(egui::Shape::line(pts, Stroke::new(1.8, color)));
        }
        // A screen on a stand. These icons are drawn on whole pixels, so their thin lines are sharp.
        Icon::Display => {
            let screen = pixel_rect(painter, c, s, [-1.0, -0.85, 1.0, 0.5]);
            painter.rect_stroke(screen, 1.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
            painter.rect_filled(pixel_rect(painter, c, s, [-0.17, 0.5, 0.17, 0.85]), 0.0, color);
            painter.rect_filled(pixel_rect(painter, c, s, [-0.5, 0.85, 0.5, 1.0]), 0.0, color);
        }
        // A window with its title bar.
        Icon::Window => {
            let window = pixel_rect(painter, c, s, [-1.0, -0.85, 1.0, 0.85]);
            painter.rect_stroke(window, 1.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
            let bar = pixel_rect(painter, c, s, [-1.0, -0.85, 1.0, -0.35]);
            painter.rect_filled(bar, CornerRadius { nw: 1, ne: 1, sw: 0, se: 0 }, color);
        }
        // A video camera: its body and lens.
        Icon::Camera => {
            let body = pixel_rect(painter, c, s, [-1.0, -0.67, 0.34, 0.67]);
            painter.rect_filled(body, 1.0, color);
            let lens = vec![c + vec2(s * 0.5, -s * 0.05), c + vec2(s, -s * 0.6), c + vec2(s, s * 0.6), c + vec2(s * 0.5, s * 0.05)];
            painter.add(egui::Shape::convex_polygon(lens, color, Stroke::NONE));
        }
        // A speaker and a sound wave.
        Icon::Speaker => {
            painter.rect_filled(Rect::from_min_max(c + vec2(-s, -s * 0.35), c + vec2(-s * 0.45, s * 0.35)), 0.5, color);
            let cone = vec![c + vec2(-s * 0.5, -s * 0.35), c + vec2(s * 0.15, -s * 0.9), c + vec2(s * 0.15, s * 0.9), c + vec2(-s * 0.5, s * 0.35)];
            painter.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));
            let arc: Vec<egui::Pos2> = (0..=8)
                .map(|i| {
                    let a = -0.8 + 1.6 * i as f32 / 8.0;
                    c + vec2(s * 0.15 + a.cos() * s * 0.75, a.sin() * s * 0.75)
                })
                .collect();
            painter.add(egui::Shape::line(arc, Stroke::new(1.2, color)));
        }
        // A microphone on its stand.
        Icon::Mic => {
            let line = Stroke::new(1.3, color);
            painter.rect_filled(Rect::from_center_size(c - vec2(0.0, s * 0.35), vec2(s * 0.7, s * 1.3)), s * 0.35, color);
            let holder: Vec<egui::Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 12.0;
                    c + vec2(a.cos() * s * 0.68, a.sin() * s * 0.6)
                })
                .collect();
            painter.add(egui::Shape::line(holder, line));
            painter.line_segment([c + vec2(0.0, s * 0.6), c + vec2(0.0, s)], line);
        }
        // A photo camera.
        Icon::Photo => {
            let line = Stroke::new(1.3, color);
            painter.rect_stroke(pixel_rect(painter, c, s, [-1.0, -0.6, 1.0, 0.8]), 2.0, line, egui::StrokeKind::Inside);
            painter.rect_filled(pixel_rect(painter, c, s, [-0.4, -0.85, 0.4, -0.55]), 1.0, color);
            painter.circle_stroke(c + vec2(0.0, s * 0.1), s * 0.36, line);
        }
        Icon::Folder => {
            let line = Stroke::new(1.3, color);
            let body = pixel_rect(painter, c, s, [-1.0, -0.5, 1.0, 0.8]);
            painter.rect_stroke(body, 1.5, line, egui::StrokeKind::Inside);
            painter.rect_filled(pixel_rect(painter, c, s, [-1.0, -0.8, -0.1, -0.4]), CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 }, color);
        }
        Icon::Keyboard => {
            painter.rect_stroke(pixel_rect(painter, c, s, [-1.0, -0.65, 1.0, 0.65]), 1.5, Stroke::new(1.3, color), egui::StrokeKind::Inside);
            for x in [-0.6, -0.15, 0.3] {
                painter.rect_filled(pixel_rect(painter, c, s, [x, -0.3, x + 0.25, -0.08]), 0.0, color);
            }
            painter.rect_filled(pixel_rect(painter, c, s, [-0.5, 0.12, 0.5, 0.34]), 0.0, color);
        }
        // Two sliders.
        Icon::Sliders => {
            let line = Stroke::new(1.3, color);
            for (y, x) in [(-0.45, 0.35), (0.45, -0.35)] {
                let (y, x) = (c.y + y * s, c.x + x * s);
                let gap = s * 0.3;
                painter.line_segment([pos2(c.x - s, y), pos2(x - gap, y)], line);
                painter.line_segment([pos2(x + gap, y), pos2(c.x + s, y)], line);
                painter.circle_stroke(pos2(x, y), gap, line);
            }
        }
        Icon::Save => {
            // A downward arrow onto a tray.
            let stroke = Stroke::new(1.6, color);
            painter.line_segment([c + vec2(0.0, -s), c + vec2(0.0, s * 0.35)], stroke);
            let head = vec![c + vec2(-s * 0.55, -s * 0.05), c + vec2(s * 0.55, -s * 0.05), c + vec2(0.0, s * 0.55)];
            painter.add(egui::Shape::convex_polygon(head, color, Stroke::NONE));
            painter.line_segment([c + vec2(-s, s), c + vec2(s, s)], stroke);
        }
    }
}

/// The rectangle of `[left, top, right, bottom]`, in units of `s` around `c`, on whole pixels.
fn pixel_rect(painter: &egui::Painter, c: egui::Pos2, s: f32, [left, top, right, bottom]: [f32; 4]) -> Rect {
    let ppp = painter.pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let (x, y) = (snap(c.x), snap(c.y));
    Rect::from_min_max(pos2(x + snap(left * s), y + snap(top * s)), pos2(x + snap(right * s), y + snap(bottom * s)))
}

/// The Controls dock's main button, `size` big: a drawn icon before its text, the two centred
/// together. The text is a little smaller when it would not fit.
fn main_button(ui: &mut egui::Ui, icon: Icon, text: &str, fill: Color32, size: Vec2) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let painter = ui.painter();
    painter.rect_filled(rect, CORNER, button_fill(fill, &response));
    focus_ring(painter, rect, &response);
    const ICON: f32 = 12.0;
    const GAP: f32 = 9.0;
    let galley = fitted_in(ui, title_family(ui), text, [14.5, 13.5, 12.5], size.x - ICON - GAP - 16.0, Color32::WHITE);
    let left = rect.center().x - (ICON + GAP + galley.size().x) / 2.0;
    paint_icon(painter, icon, pos2(left + ICON / 2.0, rect.center().y), 6.0, Color32::WHITE);
    painter.galley(pos2(left + ICON + GAP, rect.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
    response
}

/// A small button: an icon with its name below.
fn tile_button(ui: &mut egui::Ui, icon: Icon, text: &str, size: Vec2) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let painter = ui.painter();
    painter.rect_filled(rect, CORNER, button_fill(CARD, &response));
    focus_ring(painter, rect, &response);
    paint_icon(painter, icon, pos2(rect.center().x, rect.top() + 16.0), 8.0, TEXT_LIGHT);
    let galley = fitted(ui, text, [11.5, 11.0, 10.0], size.x - 6.0, TEXT_LIGHT);
    painter.galley(pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 34.0 - galley.size().y / 2.0), galley, TEXT_LIGHT);
    response
}

/// A square button with a drawn icon.
fn icon_button(ui: &mut egui::Ui, icon: Icon, size: Vec2, enabled: bool, fill: Color32) -> egui::Response {
    let response = ui.add_enabled(enabled, Button::new("").min_size(size).corner_radius(CORNER).fill(fill));
    let color = if enabled { Color32::WHITE } else { TEXT_MUTED };
    paint_icon(ui.painter(), icon, response.rect.center(), 6.0, color);
    response
}

/// `fill`, lighter under the pointer and darker while pressed.
fn button_fill(fill: Color32, response: &egui::Response) -> Color32 {
    if response.is_pointer_button_down_on() {
        fill.lerp_to_gamma(Color32::BLACK, 0.2)
    } else if response.hovered() {
        fill.lerp_to_gamma(Color32::WHITE, 0.1)
    } else {
        fill
    }
}

/// Shows which control the keyboard (Tab) is on.
fn focus_ring(painter: &egui::Painter, rect: Rect, response: &egui::Response) {
    if response.has_focus() {
        painter.rect_stroke(rect, CORNER, Stroke::new(1.5, LINK), egui::StrokeKind::Inside);
    }
}

/// `text` on one line in the largest of `sizes` that fits in `room`; cut with "…" if none does.
fn fitted<const N: usize>(ui: &egui::Ui, text: &str, sizes: [f32; N], room: f32, color: Color32) -> Arc<egui::Galley> {
    fitted_in(ui, egui::FontFamily::Proportional, text, sizes, room, color)
}

fn fitted_in<const N: usize>(ui: &egui::Ui, family: egui::FontFamily, text: &str, sizes: [f32; N], room: f32, color: Color32) -> Arc<egui::Galley> {
    let layout = |size: f32, wrap| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::new(size, family.clone()), color);
        job.wrap = wrap;
        ui.painter().layout_job(job)
    };
    let whole = sizes.iter().map(|&size| layout(size, Default::default())).find(|galley| galley.size().x <= room);
    whole.unwrap_or_else(|| layout(sizes[N - 1], egui::text::TextWrapping::truncate_at_width(room)))
}

/// A name with what is said of it below, the two centred on `left`'s height.
fn two_lines(ui: &egui::Ui, left: egui::Pos2, room: f32, name: &str, below: &str, color: Color32) {
    let name = fitted(ui, name, [13.5, 12.5, 11.5], room, Color32::WHITE);
    let below = fitted(ui, below, [11.5, 10.5], room, color);
    let top = left.y - (name.size().y + below.size().y) / 2.0;
    let second = top + name.size().y;
    ui.painter().galley(pos2(left.x, top), name, Color32::WHITE);
    ui.painter().galley(pos2(left.x, second), below, color);
}

/// A switch, on or off. It slides when it changes, the only moment it asks for drawing.
fn paint_switch(ui: &egui::Ui, id: egui::Id, rect: Rect, on: bool, enabled: bool) {
    let at = ui.ctx().animate_bool_with_time(id.with("switch"), on, 0.12);
    let (off, lit, knob) = if enabled { (GREY1, PRIMARY_LIGHT, Color32::WHITE) } else { (GREY4, ROW_HOVER, TEXT_MUTED) };
    let radius = rect.height() / 2.0;
    ui.painter().rect_filled(rect, radius, off.lerp_to_gamma(lit, at));
    let x = egui::lerp(rect.left() + radius..=rect.right() - radius, at);
    ui.painter().circle_filled(pos2(x, rect.center().y), radius - 3.0, knob);
}

/// What the microphone is called everywhere.
fn microphone() -> &'static str {
    tr!("Micrófono", "Microphone")
}

/// The microphone in the mixer while it is off: one line, with the switch that turns it on. Returns
/// whether it was pressed.
fn mic_off_row(ui: &mut egui::Ui, session_active: bool) -> bool {
    let pressed = ui.horizontal(|ui| {
        let (place, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
        paint_icon(ui.painter(), Icon::Mic, place.center(), 6.5, TEXT_MUTED);
        ui.label(RichText::new(microphone()).color(TEXT_MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let pressed = mic_switch(ui, false, session_active).clicked();
            ui.add_space(4.0);
            ui.label(RichText::new(tr!("Desactivado", "Off")).color(TEXT_MUTED));
            pressed
        })
        .inner
    });
    ui.add_space(8.0);
    pressed.inner
}

/// The switch of the microphone. A recording or the replay buffer keeps the sounds it started with.
fn mic_switch(ui: &mut egui::Ui, on: bool, session_active: bool) -> egui::Response {
    ui.add_enabled_ui(!session_active, |ui| {
        let (rect, response) = ui.allocate_exact_size(SWITCH, Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, !session_active, on, microphone()));
        // The same one on and off, wherever it is drawn: it slides from one to the other.
        paint_switch(ui, egui::Id::unique("microphone"), rect, on, !session_active);
        focus_ring(ui.painter(), rect.expand(3.0), &response);
        response
            .on_hover_text(tr!("Graba también el micrófono. Se cambia en Ajustes › Audio.", "Records the microphone too. Change it in Settings › Audio."))
            .on_disabled_hover_text(tr!("Detén la grabación y el búfer de repetición primero.", "Stop the recording and the replay buffer first."))
    })
    .inner
}

/// Speaker button that turns red with a cross when muted.
fn mute_button(ui: &mut egui::Ui, muted: bool) -> egui::Response {
    let response = ui.add(
        Button::new("")
            .min_size(vec2(28.0, 20.0))
            .corner_radius(CornerRadius::same(4))
            .fill(if muted { RED_DIM } else { GREY4 }),
    );
    let c = response.rect.center() - vec2(2.5, 0.0);
    let color = if muted { RED } else { TEXT_LIGHT };
    let painter = ui.painter();

    // Rounded speaker base + tapered cone.
    painter.rect_filled(Rect::from_min_max(c + vec2(-6.5, -2.8), c + vec2(-2.8, 2.8)), CornerRadius::same(1), color);
    let cone = vec![
        c + vec2(-3.2, -2.8),
        c + vec2(1.4, -6.2),
        c + vec2(2.0, -5.8),
        c + vec2(2.0, 5.8),
        c + vec2(1.4, 6.2),
        c + vec2(-3.2, 2.8),
    ];
    painter.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));

    if muted {
        let stroke = Stroke::new(1.8, color);
        painter.line_segment([c + vec2(5.0, -3.0), c + vec2(10.5, 3.0)], stroke);
        painter.line_segment([c + vec2(10.5, -3.0), c + vec2(5.0, 3.0)], stroke);
    } else {
        let stroke = Stroke::new(1.5, color);
        let arc_origin = c + vec2(2.2, 0.0);
        for (radius, max_angle) in [(3.6f32, 0.72f32), (6.6f32, 0.82f32)] {
            const STEPS: usize = 12;
            let pts: Vec<egui::Pos2> = (0..=STEPS)
                .map(|i| {
                    let t = i as f32 / STEPS as f32;
                    let a = -max_angle + 2.0 * max_angle * t;
                    arc_origin + vec2(a.cos() * radius, a.sin() * radius)
                })
                .collect();
            painter.add(egui::Shape::line(pts, stroke));
        }
    }
    response
}

fn combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    row: RowName,
    value: &mut T,
    options: &[T],
    label: impl Fn(T) -> String,
    width: f32,
) {
    let combo = ComboBox::from_id_salt(id).width(fit(ui, width, 0.0)).selected_text(label(*value)).show_ui(ui, |ui| {
        for &option in options {
            ui.selectable_value(value, option, label(option));
        }
    });
    row.names(combo.response);
}

/// `wanted` wide, or less when the row has no room for it and for `then` after it: a long label
/// in some languages must not widen the Settings dialog.
fn fit(ui: &egui::Ui, wanted: f32, then: f32) -> f32 {
    let room = ui.available_width() - if then > 0.0 { then + ui.spacing().item_spacing.x } else { 0.0 };
    wanted.min(room).max(0.0)
}

/// Device picker: "(Por defecto)", "Deshabilitado" or a specific device.
fn device_combo(ui: &mut egui::Ui, id: &str, row: RowName, enabled: &mut bool, device: &mut Option<String>, devices: &[Device]) {
    let default = tr!("(Por defecto)", "Default");
    let disabled = tr!("Deshabilitado", "Disabled");
    let current = if !*enabled {
        disabled.to_owned()
    } else {
        device
            .as_ref()
            .and_then(|id| devices.iter().find(|d| &d.id == id))
            .map_or(default.to_owned(), |d| d.name.clone())
    };
    let combo = ComboBox::from_id_salt(id).width(fit(ui, 270.0, 0.0)).truncate().selected_text(current).show_ui(ui, |ui| {
        if ui.selectable_label(*enabled && device.is_none(), default).clicked() {
            (*enabled, *device) = (true, None);
        }
        if ui.selectable_label(!*enabled, disabled).clicked() {
            *enabled = false;
        }
        for d in devices {
            let selected = *enabled && device.as_deref() == Some(d.id.as_str());
            if ui.selectable_label(selected, &d.name).clicked() {
                (*enabled, *device) = (true, Some(d.id.clone()));
            }
        }
    });
    row.names(combo.response);
}

/// The font in the program, for what the system's do not have. Not egui's own set: its font for
/// code, unused here, would be 0.3 MB of the program.
fn bundled_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::empty();
    fonts.font_data.insert("bundled".into(), Arc::new(egui::FontData::from_static(epaint_default_fonts::UBUNTU_LIGHT)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.insert(family, vec!["bundled".into()]);
    }
    fonts
}

/// Sets the interface language and the fonts it needs. The bundled fonts have no Chinese or
/// Japanese characters, so those take the system's; without one the text would be empty boxes,
/// so Tinycorder shows in English and says why.
/// `ui_fonts`: the system's interface font, regular and semibold, drawn before the bundled one.
fn apply_language(
    ctx: &egui::Context,
    choice: Option<Language>,
    ui_fonts: Option<[(egui::epaint::text::Blob, u32); 2]>,
    cjk_font: impl FnOnce(Language) -> Option<(egui::epaint::text::Blob, u32)>,
) -> Option<String> {
    let language = choice.unwrap_or_else(Language::system);
    let mut fonts = bundled_fonts();
    let mut titles = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Some([(regular, regular_index), (semibold, semibold_index)]) = ui_fonts {
        fonts.font_data.insert("ui".into(), Arc::new(egui::FontData::from_blob(regular, regular_index)));
        fonts.font_data.insert("ui semibold".into(), Arc::new(egui::FontData::from_blob(semibold, semibold_index)));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "ui".into());
        titles.insert(0, "ui semibold".into());
    }
    fonts.families.insert(egui::FontFamily::Name(TITLE_FONT.into()), titles);
    let font = if language.needs_cjk_font() { cjk_font(language) } else { None };
    let found = font.is_some() || !language.needs_cjk_font();
    if let Some((bytes, index)) = font {
        // fontconfig numbers the styles of a variable font in the upper half (Fedora's Noto is
        // one): taken as the face in the file, there was none, and Tinycorder closed at every start.
        let mut data = egui::FontData::from_blob(bytes, index & 0xFFFF);
        if index >> 16 != 0 {
            // Such a font starts at its thinnest.
            data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", 400.0)]);
        }
        fonts.font_data.insert("cjk".into(), Arc::new(data));
        for family in fonts.families.values_mut() {
            family.push("cjk".into());
        }
    }
    ctx.set_fonts(fonts);
    i18n::set(if found { language } else { Language::English });
    (!found).then(|| format!("No font with {} characters was found, so Tinycorder shows in English.", language.english_name()))
}

fn apply_theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = GREY7;
    v.window_fill = GREY7;
    v.window_stroke = Stroke::new(1.0, GREY4);
    v.extreme_bg_color = GREY8;
    v.faint_bg_color = GREY6;
    v.selection.bg_fill = PRIMARY;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = LINK;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, GREY4);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    for (w, fill) in [
        (&mut v.widgets.inactive, GREY4),
        (&mut v.widgets.hovered, GREY3),
        (&mut v.widgets.active, GREY7),
        (&mut v.widgets.open, GREY3),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.corner_radius = CornerRadius::same(4);
        w.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    }
    // Checkboxes, which would hardly stand out in a menu.
    v.widgets.inactive.bg_fill = GREY1;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, GREY1);
    v.widgets.active.bg_stroke = Stroke::new(1.0, PRIMARY);
    ctx.set_visuals(v);
    ctx.global_style_mut(|style| {
        // egui's small text is 9 px, hard to read in the status bar and the notes; body text is 12.5.
        style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.0));
        style.spacing.item_spacing = vec2(6.0, 4.0);
        style.spacing.button_padding = vec2(10.0, 4.0);
        style.spacing.interact_size.y = 24.0;
    });
    ctx.set_theme(egui::ThemePreference::Dark);
}

/// "(Ctrl+Alt+R)" or "(Ctrl+Alt+R, F9)" for tooltips, or nothing when unassigned.
fn hotkey_hint(first: &Option<String>, second: &Option<String>) -> String {
    let set: Vec<&str> = [first, second].into_iter().filter_map(|h| h.as_deref()).collect();
    if set.is_empty() { String::new() } else { format!("({})", set.join(", ")) }
}

/// A hotkey: click its field, then press the combination; Escape cancels, × clears, and
/// `add` shows a + that asks for a second combination. Whether a new combination was just set,
/// and whether + was clicked.
/// `alone`: a key that can be a hotkey by itself (Ctrl, Alt, Shift, Caps Lock), pressed and let go
/// alone, is taken too (push-to-talk). `name`: what it does, for a screen reader.
fn hotkey_field(ui: &mut egui::Ui, row: usize, name: &str, slot: &mut Option<String>, capturing: &mut Option<usize>, alone: bool, add: bool) -> (bool, bool) {
    let mut set = false;
    let mut added = false;
    // Right to left: the field in the same place in every row, then × and +.
    {
        let waiting = *capturing == Some(row);
        let waited_on = egui::Id::unique(KEYS_WAITED_ON);
        if !waiting && ui.data(|d| d.get_temp::<KeyWait>(waited_on)).is_some_and(|wait| wait.row == row) {
            ui.data_mut(|d| d.remove::<KeyWait>(waited_on));
        }
        ui.spacing_mut().item_spacing.x = 4.0;
        let field = key_button(ui, name, slot.as_deref(), waiting);
        if waiting && read_aloud(ui.ctx()) && ui.data(|d| d.get_temp::<KeyWait>(waited_on)).is_none_or(|wait| wait.row != row) {
            // It begins to wait: the focus comes from the + that asked for it, to hear here what to do.
            field.request_focus();
        }
        if field.clicked() {
            wait_for_key(ui, capturing, row);
        }
        let small = |text| Button::new(text).fill(Color32::TRANSPARENT).min_size(vec2(26.0, 28.0));
        let clear = tr!("Quitar", "Clear");
        if let Some(keys) = slot.as_deref()
            && called(ui.add(small("×")).on_hover_text(clear), || format!("{clear}: {name}: {keys}"), "").clicked()
        {
            *slot = None;
            if waiting {
                *capturing = None;
                ui.data_mut(|d| d.remove::<KeyWait>(waited_on));
            }
        }
        let another = tr!("Añadir otra combinación", "Add another combination");
        if add && called(ui.add(small("+")).on_hover_text(another), || format!("{another}: {name}"), "").clicked() {
            added = true;
        }
        if waiting && *capturing == Some(row) {
            let mut wait = match ui.data(|d| d.get_temp::<KeyWait>(waited_on)) {
                Some(wait) if wait.row == row => wait,
                _ => KeyWait { row, ..Default::default() },
            };
            let pressed = ui.input(|i| {
                // The window left: the keys it let go meanwhile (Alt of Alt+Tab, say) go unseen, or
                // are made-up releases that come with leaving. It starts over.
                if i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))) {
                    wait = KeyWait { row, ..Default::default() };
                    return None;
                }
                wait.frame(&i.events, alone, i.key_down(egui::Key::SuperLeft) || i.key_down(egui::Key::SuperRight))
            });
            // Taken from egui: Ctrl+Q, its own shortcut, closed Tinycorder and lost what was changed in
            // Settings, and Ctrl+0, + and - changed the size of the window's contents.
            ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { pressed: true, .. })));
            if pressed.is_some() {
                ui.data_mut(|d| d.remove::<KeyWait>(waited_on));
            } else {
                ui.data_mut(|d| d.insert_temp(waited_on, wait));
            }
            if let Some(text) = pressed {
                if text.is_some() {
                    *slot = text;
                    set = true;
                } else if read_aloud(ui.ctx()) {
                    // egui takes the focus away with Escape: a screen reader would be back at the start.
                    field.request_focus();
                }
                *capturing = None;
            }
        }
    }
    (set, added)
}

/// The field of a hotkey: its keys, each drawn as one, or what to do.
fn key_button(ui: &mut egui::Ui, name: &str, keys: Option<&str>, waiting: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(200.0, 30.0), Sense::click());
    let shown = if waiting { tr!("Pulsa una combinación…", "Press a combination…") } else { keys.unwrap_or(tr!("Asignar", "Set")) };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}: {shown}")));
    let painter = ui.painter();
    painter.rect_filled(rect, CORNER, button_fill(if waiting { PRIMARY } else { CARD }, &response));
    focus_ring(painter, rect, &response);
    let centered = |text: &str, color| {
        let galley = fitted(ui, text, [12.5, 11.5, 10.5], rect.width() - 12.0, color);
        painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    };
    if waiting {
        centered(shown, Color32::WHITE);
        return response;
    }
    let Some(keys) = keys else {
        centered(shown, TEXT_SOFT);
        return response;
    };
    const PADDING: f32 = 7.0;
    const GAP: f32 = 4.0;
    let caps: Vec<_> = keys.split('+').map(|key| fitted(ui, key, [12.0], f32::INFINITY, Color32::WHITE)).collect();
    let width = caps.iter().map(|cap| cap.size().x + 2.0 * PADDING + GAP).sum::<f32>() - GAP;
    if width > rect.width() - 8.0 {
        centered(keys, Color32::WHITE);
        return response;
    }
    let mut x = rect.center().x - width / 2.0;
    for cap in caps {
        let key = Rect::from_min_size(pos2(x, rect.center().y - 10.0), vec2(cap.size().x + 2.0 * PADDING, 20.0));
        painter.rect_filled(key.translate(vec2(0.0, 1.5)), 4.0, GREY8);
        painter.rect_filled(key, 4.0, GREY1);
        painter.galley(key.center() - cap.size() / 2.0, cap, Color32::WHITE);
        x = key.right() + GAP;
    }
    response
}

/// Where the waiting hotkey field keeps its `KeyWait`.
const KEYS_WAITED_ON: &str = "keys waited on";

/// Makes the hotkey field of `row` wait for a key, none pressed yet.
fn wait_for_key(ui: &egui::Ui, capturing: &mut Option<usize>, row: usize) {
    *capturing = Some(row);
    ui.data_mut(|d| d.remove::<KeyWait>(egui::Id::unique(KEYS_WAITED_ON)));
}

/// The keys a hotkey field has seen while it waits. Ctrl, Alt and Shift arrive as key presses of
/// their own before the actual key, so one let go is a key alone only if no other key was pressed
/// since all were last up: not after a combination that is refused (Shift+T) or that egui turns
/// into Copy, Cut or Paste. A key egui never tells of (Ctrl+V with nothing to paste, one another
/// application registered as a hotkey) counts when it is let go before the modifier or in the same
/// frame, and Windows is asked whether one is still down when the modifier goes first. One that a
/// keyboard hook swallows (AutoHotkey) cannot be seen at all. Keys are told apart by where
/// they are on the keyboard: one let go can be named after other modifiers than when pressed
/// (Shift+1 is "!" pressed and "1" let go if Shift goes first).
#[derive(Clone, Default)]
struct KeyWait {
    row: usize,
    /// Pressed during the wait and not let go yet.
    down: Vec<egui::Key>,
    /// Pressed since `down` was last empty; `Copy` for a press egui did not tell.
    pressed: Vec<egui::Key>,
    /// Already held when the wait began (seen as they repeat).
    before: Vec<egui::Key>,
}

impl KeyWait {
    /// What a frame's events end the wait with, if they do. A key alone is not taken when a key
    /// whose press went unseen is let go after it in the same frame: let go after the modifier,
    /// but before Windows could be asked whether it is down.
    fn frame(&mut self, events: &[egui::Event], alone: bool, super_down: bool) -> Option<Option<String>> {
        // egui's modifier flags omit Super on Windows/Linux. It may have been held before
        // the wait, or pressed and released in this pass: never save a key without it. Keep
        // reading the releases while refusing a combination, so the next one still works. On a
        // Mac, Super is Cmd, which the flags do have.
        let super_used = !cfg!(target_os = "macos") && (super_down || events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::SuperLeft | egui::Key::SuperRight, .. })));
        let place = |key: &egui::Key, physical_key: &Option<egui::Key>| physical_key.unwrap_or(*key);
        for (i, event) in events.iter().enumerate() {
            let Some(end) = self.event(event, alone) else { continue };
            if super_used && end.is_some() {
                continue;
            }
            let later = &events[i + 1..];
            let pressed_later: Vec<egui::Key> = later
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, physical_key, pressed: true, .. } => Some(place(key, physical_key)),
                    _ => None,
                })
                .collect();
            let unseen_let_go = later.iter().any(|e| {
                matches!(e, egui::Event::Key { key, physical_key, pressed: false, .. }
                    if !pressed_later.contains(&place(key, physical_key)) && !self.before.contains(&place(key, physical_key)))
            });
            if !(matches!(event, egui::Event::Key { pressed: false, .. }) && unseen_let_go) {
                return Some(end);
            }
        }
        None
    }

    /// What one event ends the wait with, if it does: a combination, a key alone (`alone`), or
    /// none (Escape).
    fn event(&mut self, event: &egui::Event, alone: bool) -> Option<Option<String>> {
        match event {
            egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => Some(None),
            egui::Event::Key { key, physical_key, pressed: true, repeat, modifiers } => {
                let place = physical_key.unwrap_or(*key);
                if self.down.contains(&place) || self.before.contains(&place) {
                    return None; // held down, repeating
                }
                if *repeat && self.down.is_empty() {
                    // Held since before the wait: egui saw it go down then.
                    self.before.push(place);
                    return None;
                }
                self.down.push(place);
                self.pressed.push(*key);
                #[cfg(target_os = "macos")]
                if crate::platform::hotkeys::named_after_another(*modifiers, *key, *physical_key) {
                    return None;
                }
                hotkeys::format(*modifiers, *key).map(Some)
            }
            egui::Event::Key { key, physical_key, pressed: false, .. } => {
                let place = physical_key.unwrap_or(*key);
                if let Some(i) = self.before.iter().position(|k| *k == place) {
                    self.before.remove(i);
                    return None;
                }
                let Some(i) = self.down.iter().position(|k| *k == place) else {
                    // Its press went elsewhere (Ctrl+V with nothing to paste, another
                    // application's hotkey): another key all the same.
                    if !self.down.is_empty() {
                        self.pressed.push(egui::Key::Copy);
                    }
                    return None;
                };
                self.down.remove(i);
                // A key egui never told of may still be down (see `other_key_down`); not in tests,
                // where the keys are made up.
                let others = || !cfg!(test) && crate::platform::hotkeys::other_key_down();
                let set = if alone { key_alone(&self.pressed, *key).filter(|_| !others()).and_then(hotkeys::format_alone) } else { None };
                if self.down.is_empty() {
                    self.pressed.clear();
                }
                set.map(Some)
            }
            egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) | egui::Event::PasteImage(_) => {
                if !self.down.is_empty() {
                    self.pressed.push(egui::Key::Copy);
                }
                None
            }
            _ => None,
        }
    }
}

/// The key alone that letting go of `key` gives, from the keys pressed since all were up: `key`,
/// if it was the only one. AltGr is Right Alt, also when Windows' made-up Left Ctrl that comes with it
/// gets through (a program with a keyboard hook can hold back the Right Alt it is told apart by),
/// as the hotkey then sees it.
fn key_alone(pressed: &[egui::Key], key: egui::Key) -> Option<egui::Key> {
    use egui::Key::{AltRight, ControlLeft};
    match pressed {
        [only] if *only == key => Some(key),
        [a, b] if cfg!(windows) && matches!((*a, *b), (ControlLeft, AltRight) | (AltRight, ControlLeft)) && [ControlLeft, AltRight].contains(&key) => Some(AltRight),
        _ => None,
    }
}

/// Where the preview picture goes in `rect`, with `ppp` pixels per point, and how many pixels
/// wide to ask for it. Its shape is the source's (`source`; before it is known, the `picture`'s,
/// else 16:9), never the picture's: that one's height is rounded down, so the width asked from its
/// shape changed the next picture's, which changed the width again, and the preview went back
/// and forth between two sizes, never drawn pixel for pixel. A picture as wide as asked is drawn
/// pixel for pixel, on whole pixels; another (the window was just resized, or the source is
/// smaller than the preview) is scaled to fit.
fn preview_canvas(rect: Rect, ppp: f32, source: Option<(u32, u32)>, picture: Option<[usize; 2]>) -> (Rect, usize) {
    let aspect = match (source, picture) {
        (Some((w, h)), _) if w > 0 && h > 0 => w as f32 / h as f32,
        (_, Some([w, h])) if w > 0 && h > 0 => w as f32 / h as f32,
        _ => 16.0 / 9.0,
    };
    let fitted = if rect.width() / rect.height() > aspect {
        vec2(rect.height() * aspect, rect.height())
    } else {
        vec2(rect.width(), rect.width() / aspect)
    };
    // Rounded down, so that it is never wider than drawn.
    let pixels = (fitted.x * ppp + 0.001).floor().max(1.0) as usize;
    match picture {
        Some([w, h]) if w == pixels && h as f32 <= fitted.y * ppp + 1.0 => {
            let size = vec2(w as f32, h as f32);
            let min = (rect.center() * ppp - size / 2.0).round() / ppp;
            (Rect::from_min_size(min, size / ppp), pixels)
        }
        _ => (Rect::from_center_size(rect.center(), fitted), pixels),
    }
}

/// A combination set for one action is taken from any other that had it: the system would
/// refuse the second registration, and blame another application.
fn take_from_others(slots: &mut [&mut Option<String>], row: usize) {
    let taken = slots[row].clone();
    for (i, slot) in slots.iter_mut().enumerate() {
        if i != row && **slot == taken {
            **slot = None;
        }
    }
}

/// Whether a failed start-up repair is not tried again: the file is gone from a folder that is
/// there, it is no recording the repair can read, or its index does not fit in it: it reached the
/// 4 GB a file can have on a FAT32 drive, which Windows calls a full disk.
fn repair_given_up(e: &std::io::Error, path: &Path) -> bool {
    use std::io::ErrorKind::{FileTooLarge, InvalidData, NotFound, StorageFull, UnexpectedEof};
    match e.kind() {
        NotFound => path.parent().is_some_and(Path::is_dir),
        FileTooLarge => true,
        // More than an index takes.
        StorageFull => path.parent().and_then(crate::platform::sys::free_space).is_some_and(|free| free > 256 << 20),
        kind => matches!(kind, InvalidData | UnexpectedEof),
    }
}

/// The window that takes the place of one that closed: with the same name, not there before
/// (`known`) and, when it is known, of the same process: another program's may have that name too.
#[cfg(not(target_os = "linux"))]
fn new_window(sources: &[Source], known: &[SourceId], label: Option<&str>, owner: Option<u32>, owner_of: impl Fn(isize) -> Option<u32>) -> Option<SourceId> {
    let same_owner = |window| owner.is_none() || owner_of(window) == owner;
    sources
        .iter()
        .find(|s| matches!(s.id, SourceId::Window(w) if !known.contains(&s.id) && Some(s.label.as_str()) == label && same_owner(w)))
        .map(|s| s.id)
}

/// What the status bar says while push-to-talk is off for want of a key (see `App::talk_keyless`).
fn talk_without_a_key() -> &'static str {
    tr!("Pulsar para hablar no tiene tecla en el escritorio: el micrófono se oye siempre", "Push-to-Talk has no key on the desktop: the microphone is always heard")
}

fn source_gone() -> &'static str {
    tr!("La fuente ya no está disponible. Añade otra con el botón +.", "The source is no longer available. Add another one with the + button.")
}

/// Whether a preview that ended with an error is started again: a display, or a window still open,
/// is there after the screen was rotated or the graphics driver restarted, which break off its
/// capture. Only if that was not just tried: one that cannot be captured is told.
fn retry_display(selected: Option<SourceId>, last: Option<Instant>) -> bool {
    let there = match selected {
        Some(SourceId::Monitor(_)) => true,
        #[cfg(not(target_os = "linux"))]
        Some(SourceId::Window(w)) => capture::window_open(w),
        _ => false,
    };
    there && not_just_tried(last)
}

fn not_just_tried(last: Option<Instant>) -> bool {
    last.is_none_or(|at| at.elapsed() >= Duration::from_secs(5))
}

/// An audio input that stopped with an error (its device was unplugged, say).
fn input_failed(input: &Option<Input>) -> bool {
    input.as_ref().is_some_and(|i| i.shared.error().is_some())
}

/// Whether an input runs on another device than `wanted` (`None`: the default one).
fn on_other_device(input: &Option<Input>, wanted: Option<&str>) -> bool {
    input.as_ref().is_some_and(|i| i.device.as_deref() != wanted)
}

/// Whether OK in Settings restarts an audio input: its device changed, or it failed (unplugged,
/// then plugged back in). Not while recording: the mixer reads the inputs it started with, so a
/// new one would move the meter while the recording stayed silent. Starting the next session
/// tries a failed input again.
fn restart_on_ok(changed: bool, failed: bool, session_active: bool) -> bool {
    !session_active && (changed || failed)
}

/// Whether the global hotkeys should be registered (see `App::sync_hotkeys`).
fn hotkeys_wanted(settings_open: bool, session_active: bool) -> bool {
    !settings_open || session_active
}

/// Whether the application's audio has to be captured again: the process captured is not the
/// one running now (the application started, restarted or exited since), or its capture failed.
fn app_audio_stale(captured: Option<u32>, running: Option<u32>, failed: bool) -> bool {
    captured != running || failed
}

/// How many audio tracks a recording of `inputs` sources has: none without sources, else the
/// mix, after each source on its own with `separate` (with one source the mix is it).
fn audio_tracks(inputs: usize, separate: bool) -> usize {
    match inputs {
        0 => 0,
        1 => 1,
        n if separate => n + 1,
        _ => 1,
    }
}

/// Why a recording session is stopped.
enum StopReason {
    /// The user stopped it.
    User,
    /// The capture ended by itself: the source went away, or it failed.
    Ended,
    /// The encoder failed.
    EncoderFailed(String),
}

/// What the status line says when a session stops, given the error the capture ended with
/// (if any) and whether a recording is being saved; `None` keeps the usual messages.
fn stop_message(why: &StopReason, capture_error: Option<&str>, recording: bool) -> Option<String> {
    match (why, capture_error) {
        // A recording being saved says what went wrong once it is saved.
        (StopReason::User, _) | (StopReason::EncoderFailed(_), _) if recording => None,
        (StopReason::User, _) => None,
        (StopReason::EncoderFailed(e), _) => Some(tr!("Búfer de repetición detenido: {}", "Replay buffer stopped: {}", e)),
        // E.g. the encoder could not be made for the first frame.
        (StopReason::Ended, Some(e)) if recording => Some(tr!("La captura se detuvo: {}; guardando…", "Capture stopped: {}; saving…", e)),
        (StopReason::Ended, Some(e)) => {
            Some(tr!("La captura se detuvo: {}; búfer de repetición detenido.", "Capture stopped: {}; replay buffer stopped.", e))
        }
        (StopReason::Ended, None) if recording => {
            Some(tr!("La fuente dejó de estar disponible; guardando…", "The source is no longer available; saving…").into())
        }
        (StopReason::Ended, None) => Some(
            tr!("La fuente dejó de estar disponible; búfer de repetición detenido.", "The source is no longer available; replay buffer stopped.")
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::config::Unfinished;

    /// The interface language is global; tests that depend on it take this lock.
    use crate::i18n::TEST_LOCK as LANGUAGE;

    /// With the program's own font: without one, egui draws boxes of another width.
    fn test_context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_fonts(bundled_fonts());
        ctx
    }

    fn test_app() -> App {
        let mut app = App {
            config: Config::default(),
            sources: Vec::new(),
            selected: None,
            system_devices: Vec::new(),
            mic_devices: Vec::new(),
            preview: None,
            rec: RecState::Idle,
            system: None,
            mic: None,
            app_audio: None,
            audio_apps: Vec::new(),
            cameras: Vec::new(),
            camera: None,
            camera_texture: None,
            camera_seq: None,
            camera_due: Instant::now(),
            saved_settings: String::new(),
            settings_checked: Instant::now(),
            settings_error: None,
            camera_ended_shown: false,
            audio_ended_shown: [false; 3],
            kept_replay: None,
            capture_error: None,
            meters: [0.0; 3],
            meter_db: [[-60.0; 2]; 3],
            meter_peak_db: [[-60.0; 2]; 3],
            meter_peak_hold: [[0.0; 2]; 3],
            meter_last: Instant::now(),
            meters_shown: true,
            ctx: test_context(),
            last_drawn: Instant::now(),
            texture: None,
            texture_seq: None,
            window_gone: None,
            #[cfg(target_os = "macos")]
            display_back: None,
            preview_after_saving: false,
            source_lost_said: None,
            #[cfg(not(target_os = "linux"))]
            display_gone: None,
            #[cfg(not(target_os = "linux"))]
            display_id: None,
            #[cfg(not(target_os = "linux"))]
            window_owner: None,
            #[cfg(target_os = "macos")]
            listing: 0,
            #[cfg(target_os = "macos")]
            pick_pending: false,
            #[cfg(target_os = "macos")]
            list_again: (None, 3),
            display_retried: None,
            picking_region: false,
            picking_vertical: false,
            preview_was_off: false,
            resting: false,
            region_drag: None,
            camera_drag: None,
            status: None,
            errors: Errors::default(),
            last_session: None,
            renderer: None,
            diagnostics: None,
            title: "Tinycorder".to_owned(),
            settings: None,
            cpu: CpuMeter { last: None, percent: 0.0 },
            disk: DiskMeter::default(),
            actions: Arc::new(Mutex::new(Vec::new())),
            hotkeys: None,
            hotkeys_bound: false,
            bound_actions: Arc::default(),
            push_to_talk: false,
            talk_keyless: false,
            talking: [false; 2],
            talk_bindings: Vec::new(),
            native_window: None,
            #[cfg(windows)]
            screen: None,
            window_place: None,
            tray: None,
            tray_commands: Arc::new(Mutex::new(Vec::new())),
            hidden: false,
            closed_to_tray: false,
            quitting: false,
            update: None,
            update_check: None,
            update_dialog: false,
            updating: Updating::No,
            exit_dialog: false,
            exit_confirmed: false,
            to_repair: VecDeque::new(),
            repairing: None,
            jobs: Vec::new(),
            folder_error: None,
            starting: None,
            named: Arc::default(),
        };
        // Tests leave the clipboard of whoever runs them alone.
        app.config.copy_screenshots = false;
        app
    }

    #[test]
    fn a_selection_on_the_preview_maps_to_source_pixels() {
        // A 200×100 preview of a 1920×960 source.
        let canvas = Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 100.0));
        let selection = Rect::from_min_max(pos2(150.0, 75.0), pos2(250.0, 125.0));
        let region = region_from_rect(selection, canvas, (1920, 960)).unwrap();
        assert_eq!(region, Region { x: 480, y: 240, width: 960, height: 480 });
        assert_eq!(region_rect(region, canvas, (1920, 960)), selection);
        // A click without a drag selects nothing.
        let click = Rect::from_min_max(pos2(150.0, 75.0), pos2(150.5, 75.5));
        assert_eq!(region_from_rect(click, canvas, (1920, 960)), None);
    }

    #[test]
    fn a_drag_too_short_for_a_region_keeps_the_one_there_was() {
        let canvas = Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 100.0));
        let previous = Some(Region { x: 0, y: 0, width: 800, height: 600 });
        // A mis-click while choosing another region lost it, and nothing said so.
        let click = Rect::from_min_max(pos2(150.0, 75.0), pos2(150.5, 75.5));
        assert_eq!(picked_region(previous, click, canvas, (1920, 960)), previous);
        let drag = Rect::from_min_max(pos2(150.0, 75.0), pos2(250.0, 125.0));
        assert_eq!(picked_region(previous, drag, canvas, (1920, 960)), Some(Region { x: 480, y: 240, width: 960, height: 480 }));
    }

    #[test]
    fn a_region_starts_where_the_mouse_was_pressed() {
        let ctx = test_context();
        let mut app = test_app();
        app.picking_region = true;
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 540.0));
        let mut frame = |events| {
            let input = egui::RawInput { screen_rect: Some(canvas), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                let response = ui.allocate_rect(canvas, Sense::click_and_drag());
                let painter = ui.painter().clone();
                app.pick_region(ui, &response, &painter, canvas, (1920, 1080));
            });
            output.textures_delta.clear();
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let start = pos2(100.0, 100.0);
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
        for n in 1..=100 {
            frame(vec![egui::Event::PointerMoved(start + vec2(3.0, 2.0) * n as f32)]);
        }
        frame(vec![button(start + vec2(300.0, 200.0), false)]);
        // It began 6 points further, where egui tells a drag from a click.
        assert_eq!(app.config.region, Some(Region { x: 200, y: 200, width: 600, height: 400 }));
    }

    #[test]
    fn a_vertical_region_is_9_by_16_inside_any_source() {
        for source in [(1920, 1080), (2560, 1440), (3840, 2160), (1366, 768), (1080, 1920), (500, 1300), (801, 601)] {
            let canvas = Rect::from_min_size(pos2(100.0, 50.0), vec2(source.0 as f32, source.1 as f32) * 0.3);
            let is_9_by_16 = |r: Region| {
                assert_eq!((r.width % 2, r.height % 2), (0, 0), "{source:?}: {r:?}");
                assert!((f64::from(r.width) - f64::from(r.height) * 9.0 / 16.0).abs() <= 1.0, "{source:?}: {r:?}");
                assert_eq!(r.fit(source), Some(r), "{source:?}: {r:?} is not inside it");
            };
            for at in [canvas.min, canvas.center(), canvas.max, canvas.max + vec2(500.0, 500.0)] {
                let region = whole_vertical_region(at, canvas, source).unwrap();
                is_9_by_16(region);
                assert!(region.height + 2 > source.1 || region.width + 2 > source.0, "{source:?}: {region:?} could be bigger");
            }
            // From the middle to each corner and past it, and from outside the picture.
            for corner in [canvas.left_top(), canvas.right_top(), canvas.left_bottom(), canvas.right_bottom()] {
                let past = corner + (corner - canvas.center());
                for (start, end) in [(canvas.center(), corner), (canvas.center(), past), (past, canvas.center())] {
                    is_9_by_16(drawn_vertical_region(start, end, canvas, source).unwrap());
                }
            }
            let click = canvas.center() + vec2(2.0, 1.0);
            assert_eq!(drawn_vertical_region(canvas.center(), click, canvas, source), None);
        }
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 540.0));
        assert_eq!(whole_vertical_region(canvas.center(), canvas, (1920, 1080)), Some(Region { x: 656, y: 0, width: 608, height: 1080 }));
        // Up and left from where the button went down, which stays its corner.
        let drawn = drawn_vertical_region(pos2(500.0, 500.0), pos2(490.0, 180.0), canvas, (1920, 1080));
        assert_eq!(drawn, Some(Region { x: 640, y: 360, width: 360, height: 640 }));
    }

    #[test]
    fn a_click_places_the_vertical_region() {
        let ctx = test_context();
        let mut app = test_app();
        (app.picking_region, app.picking_vertical) = (true, true);
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 540.0));
        let mut frame = |events| {
            let input = egui::RawInput { screen_rect: Some(canvas), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                let response = ui.allocate_rect(canvas, Sense::click_and_drag());
                let painter = ui.painter().clone();
                if app.picking_region {
                    app.pick_region(ui, &response, &painter, canvas, (1920, 1080));
                }
            });
            output.textures_delta.clear();
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let at = pos2(300.0, 100.0);
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(vec![button(at, true)]);
        frame(vec![button(at, false)]);
        assert_eq!(app.config.region, Some(Region { x: 296, y: 0, width: 608, height: 1080 }));
        assert!(!app.picking_region, "still choosing");
    }

    #[test]
    fn the_keyboard_places_the_vertical_region_and_otherwise_skips_the_preview() {
        let ctx = test_context();
        let mut app = test_app();
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 540.0));
        let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        for picking in [false, true] {
            (app.picking_region, app.picking_vertical) = (picking, picking);
            for events in [vec![], vec![press(egui::Key::Tab)], vec![press(egui::Key::Enter)]] {
                let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(canvas), events, ..Default::default() }, |ui| {
                    let response = ui.allocate_rect(canvas, app.preview_sense());
                    let painter = ui.painter().clone();
                    if app.picking_region {
                        app.pick_region(ui, &response, &painter, canvas, (1920, 1080));
                    }
                });
                output.textures_delta.clear();
            }
            assert_eq!(app.config.region.is_some(), picking);
            assert_eq!(ctx.memory(|m| m.focused()).is_some(), picking);
        }
        assert!(!app.picking_region, "still choosing");
    }

    #[test]
    fn exit_waits_for_the_screenshot_being_written() {
        let dir = std::env::temp_dir().join(format!("tinycorder-shot-{}", std::process::id()));
        let mut app = test_app();
        app.config.output_dir = dir.clone();
        app.save_screenshot(&test_context(), 2, 2, vec![255; 2 * 2 * 4]);
        // Exiting right after taking a screenshot left a PNG cut short: the thread writing it
        // was not one exit waits for.
        assert_eq!(app.jobs.len(), 1, "not a job exit waits for");
        let status = app.jobs.pop().unwrap().join().unwrap();
        let png = std::fs::read_dir(&dir).unwrap().next().expect("a screenshot").unwrap().path();
        let decoded = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&png).unwrap())).read_info();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!status.error, "{}", status.text);
        assert_eq!(status.file.as_deref(), Some(png.as_path()));
        assert_eq!(decoded.unwrap().info().width, 2);
    }

    /// Polls until no recording waits for its folder and nothing is being saved.
    fn poll_until_done(app: &mut App, ctx: &egui::Context) {
        let until = Instant::now() + Duration::from_secs(30);
        while app.starting.is_some() || !app.jobs.is_empty() {
            assert!(Instant::now() < until, "still waiting");
            thread::sleep(Duration::from_millis(5));
            app.poll(ctx);
        }
    }

    #[test]
    fn the_window_does_not_wait_for_a_folder_that_does_not_answer() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tinycorder-slow-{}", std::process::id()));
        let ctx = test_context();
        let mut app = test_app();
        app.config.output_dir = dir.clone();
        // While this is held, no file gets its name, as on a drive that does not answer.
        let named = app.named.clone();
        let (answer, answered) = mpsc::channel::<()>();
        let (held, is_held) = mpsc::channel();
        let drive = thread::spawn({
            let named = named.clone();
            move || {
                let _held = named.lock().unwrap();
                held.send(()).unwrap();
                let _ = answered.recv_timeout(Duration::from_secs(20));
            }
        });
        is_held.recv().unwrap();
        app.save_screenshot(&ctx, 2, 2, vec![255; 2 * 2 * 4]);
        // The first time too, a hotkey or the tray says why nothing started yet.
        for _ in 0..2 {
            let (text, on) = app.handle_hotkey(&ctx, Action::ToggleRecording).expect("nothing said");
            assert!(!on && text == waiting_for_the_folder(), "{text}");
            assert!(app.status.as_ref().is_some_and(|s| !s.error && s.text == text));
        }
        app.poll(&ctx);
        assert!(app.starting.is_some() && app.jobs.len() == 1, "the window waited");
        drop(answer);
        drive.join().unwrap();
        poll_until_done(&mut app, &ctx);
        let names = named.lock().unwrap().len();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, 2, "a recording and a screenshot");
    }

    #[test]
    fn a_recording_that_waited_for_its_folder_starts_only_as_it_should() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tinycorder-late-{}", std::process::id()));
        let ctx = test_context();
        let mut app = test_app();
        app.config.output_dir = dir.clone();
        let waiting = |app: &mut App, dir: &Path| {
            let (tx, rx) = mpsc::channel();
            app.starting = Some(Starting { dir: dir.to_owned(), file: rx });
            tx
        };
        // What the status bar says in the end. Without a source, a recording that may start says
        // that it needs one.
        let said = |app: &mut App| {
            poll_until_done(app, &ctx);
            assert!(matches!(app.rec, RecState::Idle));
            app.status.take().filter(|s| s.error).expect("nothing said").text
        };
        let file = || Ok(dir.join("1.mp4"));

        let answer = waiting(&mut app, &dir);
        app.poll(&ctx);
        assert!(app.starting.is_some(), "the folder has not answered yet");
        answer.send(file()).unwrap();
        assert!(said(&mut app).starts_with("Añade una fuente"));
        waiting(&mut app, &dir).send(Err(std::io::Error::other("no such server"))).unwrap();
        let text = said(&mut app);
        assert!(text.starts_with("No se puede usar la ruta") && text.contains("no such server"), "{text}");

        // Asked for again from the tray just as the folder answers: that did not stop it, nor
        // start another.
        waiting(&mut app, &dir).send(file()).unwrap();
        app.tray_commands.lock().unwrap().push(TrayCommand::ToggleRecording);
        assert!(said(&mut app).starts_with("Añade una fuente"));
        assert!(app.named.lock().unwrap().is_empty() && !dir.exists(), "started twice");

        // A file saved at the same moment does not hide why it did not start.
        waiting(&mut app, &dir).send(Err(std::io::Error::other("no such server"))).unwrap();
        app.spawn_job(&ctx, || saved("replay saved".into(), PathBuf::from("replay.mp4")));
        while !app.jobs.iter().all(JoinHandle::is_finished) {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(said(&mut app).contains("no such server"));

        // Settings would undo what a session started now changes in the config.
        app.open_settings();
        waiting(&mut app, &dir).send(file()).unwrap();
        assert!(said(&mut app).starts_with("Cierra los ajustes"));
        waiting(&mut app, &dir).send(Err(std::io::Error::other("no such server"))).unwrap();
        assert!(said(&mut app).contains("no such server"));
        app.settings = None;

        // Start Recording is being pressed again: let go, it would be Stop.
        waiting(&mut app, &dir).send(file()).unwrap();
        let pass = |app: &mut App, pressed: Option<bool>| {
            let button = |pressed| egui::Event::PointerButton { pos: pos2(5.0, 5.0), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let events = pressed.map(button).into_iter().collect();
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.poll(ui.ctx()));
            output.textures_delta.clear(); // No renderer in this test.
            app.starting.is_some()
        };
        assert!([Some(true), None, Some(false)].map(|pressed| pass(&mut app, pressed)) == [true; 3], "started while pressed");
        assert!(!pass(&mut app, None), "still waiting once let go");
        assert!(said(&mut app).starts_with("Añade una fuente"));

        // Another folder was chosen meanwhile: that one is asked, and the first no longer waited for.
        let _answer = waiting(&mut app, Path::new("elsewhere"));
        assert!(said(&mut app).starts_with("Añade una fuente"));
        assert!(std::fs::remove_dir(&dir).is_ok(), "the new folder was not asked");
    }

    #[test]
    fn exit_waits_for_the_recording_being_saved() {
        let (tx, rx) = mpsc::channel();
        let saved = Arc::new(AtomicBool::new(false));
        let saver = thread::spawn({
            let saved = saved.clone();
            move || {
                thread::sleep(Duration::from_millis(100));
                saved.store(true, Ordering::SeqCst);
                let _ = tx.send(Ok(PathBuf::from("rec.mp4")));
            }
        });
        assert_eq!(finish_on_exit(RecState::Saving(rx)), Some(PathBuf::from("rec.mp4")));
        assert!(saved.load(Ordering::SeqCst), "exited before the recording was finalized");
        saver.join().unwrap();
    }

    #[test]
    fn exit_waits_for_a_slow_recording_save() {
        let (tx, rx) = mpsc::channel();
        let saver = thread::spawn(move || {
            // The MP4 writer on Linux allows up to a minute to finish; the UI used to give up
            // after ten seconds and let the process exit while it was still writing.
            thread::sleep(Duration::from_secs(11));
            tx.send(Ok(PathBuf::from("slow.mp4")))
        });
        let finished = finish_on_exit(RecState::Saving(rx));
        let delivered = saver.join().unwrap();
        assert_eq!(finished, Some(PathBuf::from("slow.mp4")), "exited before the recording was finalized");
        assert!(delivered.is_ok(), "exit dropped the saving thread's receiver");
    }

    #[test]
    fn exit_handles_a_failed_or_disconnected_recording_save() {
        let (tx, rx) = mpsc::channel();
        tx.send(Err("could not finalize the MP4".into())).unwrap();
        assert_eq!(finish_on_exit(RecState::Saving(rx)), None);
        let (tx, rx) = mpsc::channel();
        drop(tx);
        assert_eq!(finish_on_exit(RecState::Saving(rx)), None);
    }

    #[test]
    fn a_volume_or_mute_change_is_saved_without_waiting_for_exit() {
        let _settings = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.saved_settings = serde_json::to_string(&app.config).unwrap();
        // Signing out or shutting down Windows ends Tinycorder without its exit, which saved them.
        app.config.mic_muted = true;
        app.config.system_volume = 0.25;
        app.settings_checked -= Duration::from_secs(2);
        app.save_changed_settings();
        let saved = Config::load();
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("tinycorder-test-{}", std::process::id())));
        assert!(saved.mic_muted && saved.system_volume == 0.25, "not saved");
    }

    #[test]
    fn a_failed_background_save_is_retried_without_another_edit() {
        let _settings = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tinycorder-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut app = test_app();
        app.config.save().unwrap();
        app.saved_settings = serde_json::to_string(&app.config).unwrap();
        app.config.system_volume = 0.25;
        // The settings disk is temporarily unwritable. Its old contents must remain.
        let blocked = path.with_extension(format!("{}.new", std::process::id()));
        std::fs::create_dir(&blocked).unwrap();
        app.settings_checked -= Duration::from_secs(2);
        app.save_changed_settings();
        let during_failure = Config::load().system_volume;
        std::fs::remove_dir(&blocked).unwrap();
        // No further slider movement: the once-a-second save must still try again.
        app.settings_checked -= Duration::from_secs(2);
        app.save_changed_settings();
        let after_retry = Config::load().system_volume;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(during_failure, 1.0);
        assert_eq!(after_retry, 0.25, "the failed write was marked saved and never retried");
    }

    #[test]
    fn applying_settings_reports_a_failed_write_and_the_new_choice_can_be_saved_later() {
        let _settings = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tinycorder-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut app = test_app();
        app.config.save().unwrap();
        let before = app.config.replay_seconds;
        app.saved_settings = serde_json::to_string(&app.config).unwrap();
        let blocked = path.with_extension(format!("{}.new", std::process::id()));
        std::fs::create_dir(&blocked).unwrap();

        let mut draft = app.config.clone();
        draft.replay_seconds = before + 5;
        app.apply_settings(draft);
        let reported = app.status.as_ref().is_some_and(|status| status.error);
        let during_failure = Config::load().replay_seconds;
        std::fs::remove_dir(&blocked).unwrap();

        app.settings_checked -= Duration::from_secs(2);
        app.save_changed_settings();
        let saved_later = Config::load().replay_seconds;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(during_failure, before, "the previous file should still be readable");
        assert_eq!(saved_later, before + 5, "the draft should still be retried after a failure");
        assert!(reported, "applying settings did not report the write failure");
        assert!(app.status.is_none(), "the error stayed after the retry saved the settings");
    }

    #[test]
    fn ok_in_settings_keeps_a_microphone_mute_changed_since_it_opened() {
        let _settings = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        // The dialog holds a copy while recording hotkeys remain active.
        let mut draft = app.config.clone();
        draft.notifications = true;
        app.handle(&test_context(), Action::ToggleMicMute);
        assert!(app.config.mic_muted);
        app.apply_settings(draft);
        assert!(app.config.mic_muted, "OK restored the old mute state");
        assert!(app.config.notifications, "the edited setting was not applied");
    }

    #[test]
    fn ok_in_settings_applies_the_preview_rate() {
        let _settings = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        assert_eq!(app.config.preview_fps, 5, "the default");
        // Restarting the preview forgets the picture shown.
        app.texture_seq = Some(1);
        app.apply_settings(app.config.clone());
        assert_eq!(app.texture_seq, Some(1), "restarted with the rate unchanged");
        let mut draft = app.config.clone();
        draft.preview_fps = 30;
        app.apply_settings(draft);
        assert_eq!((app.config.preview_fps, app.texture_seq), (30, None));
    }

    #[test]
    fn ok_in_settings_does_not_swap_an_input_the_recording_reads() {
        // The mixer reads the inputs it was started with: a new one would move the meter while
        // the recording stays silent. The device is tried again when the next session starts.
        assert!(!restart_on_ok(false, true, true));
        assert!(restart_on_ok(false, true, false), "an input that failed is tried again");
        assert!(restart_on_ok(true, false, false));
        assert!(!restart_on_ok(false, false, false));
    }

    #[test]
    fn dragging_the_webcam_moves_or_resizes_it() {
        let area = (1920, 1080);
        let from = camera::overlay_rect(area, (640, 480), Place::default());
        // Moved 600 pixels left and 300 up, the size kept.
        let drag = CameraDrag { from, resize: false, moved: egui::Vec2::ZERO };
        let moved = camera::overlay_rect(area, (640, 480), drag.place(area, egui::vec2(-600.0, -300.0)));
        assert_eq!((moved.0, moved.1, moved.2, moved.3), (from.0 - 600, from.1 - 300, from.2, from.3));
        // By its corner, 192 pixels wider: the top left stays, the aspect too.
        let drag = CameraDrag { from: (100, 100, 576, 432), resize: true, moved: egui::Vec2::ZERO };
        let resized = camera::overlay_rect(area, (640, 480), drag.place(area, egui::vec2(192.0, 144.0)));
        assert_eq!(resized, (100, 100, 768, 576));
        // Past the size that fits, it stays that size at the same place: it slid right, then jumped left.
        let fits = camera::overlay_rect(area, (640, 480), drag.place(area, egui::vec2(900.0, 675.0)));
        for more in [1000.0, 1500.0, 4000.0] {
            let resized = camera::overlay_rect(area, (640, 480), drag.place(area, egui::vec2(more, more * 0.75)));
            assert_eq!(resized, fits, "dragged {more} pixels");
        }
        assert!(fits.0.abs_diff(100) <= 2 && fits.3 >= 1030, "{fits:?}");
    }

    #[test]
    fn a_hotkey_that_starts_or_stops_something_says_so() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        // (recording, replay buffer) before and after the hotkey.
        assert_eq!(hotkey_notice((false, false), (true, false)), Some(("Recording started", true)));
        assert_eq!(hotkey_notice((true, true), (false, true)), Some(("Recording stopped", false)));
        assert_eq!(hotkey_notice((true, false), (true, true)), Some(("Replay buffer started", true)));
        assert_eq!(hotkey_notice((false, true), (false, false)), Some(("Replay buffer stopped", false)));
        // Nothing changed (a pause, a screenshot, a start that failed): nothing to say.
        assert_eq!(hotkey_notice((true, false), (true, false)), None);
        assert_eq!(hotkey_notice((false, false), (false, false)), None);
        i18n::set(Language::Spanish);
    }

    #[test]
    fn push_to_talk_acts_on_press_and_release_the_others_on_press() {
        assert!(matches!(hotkey_action(Action::Talk(0, false), true), Some(Action::Talk(0, true))));
        assert!(matches!(hotkey_action(Action::Talk(1, true), false), Some(Action::Talk(1, false))));
        assert!(matches!(hotkey_action(Action::ToggleRecording, true), Some(Action::ToggleRecording)));
        // Letting go of Start / Stop must not stop the recording it just started.
        assert!(hotkey_action(Action::ToggleRecording, false).is_none());
        assert!(hotkey_action(Action::ToggleMicMute, false).is_none());
    }

    #[test]
    fn push_to_talk_lets_the_mic_through_only_while_held() {
        let ctx = test_context();
        let mut app = test_app();
        app.config.mic_volume = 0.5;
        app.mic = Some(Input::idle(InputKind::Microphone));
        // What the mixer takes from the running input, and what a restarted input starts with.
        let mic_gain = |app: &App| {
            let live = app.mic.as_ref().unwrap().shared.gain();
            assert_eq!(live, app.channel(InputKind::Microphone).2);
            live
        };
        app.apply_mic_gain();
        assert_eq!(mic_gain(&app), 0.25, "without push-to-talk the mic is heard");
        app.set_push_to_talk(true);
        assert_eq!(mic_gain(&app), 0.0, "push-to-talk set and not held");
        app.handle(&ctx, Action::Talk(0, true));
        assert_eq!(mic_gain(&app), 0.25, "held");
        app.handle(&ctx, Action::Talk(0, false));
        assert_eq!(mic_gain(&app), 0.0, "let go");
        // Both combinations held: let go of one, the other still lets the mic through.
        app.handle(&ctx, Action::Talk(0, true));
        app.handle(&ctx, Action::Talk(1, true));
        app.handle(&ctx, Action::Talk(0, false));
        assert_eq!(mic_gain(&app), 0.25, "the second still held");
        app.handle(&ctx, Action::Talk(1, false));
        assert_eq!(mic_gain(&app), 0.0, "both let go");
        // Muted stays muted while held.
        app.config.mic_muted = true;
        app.handle(&ctx, Action::Talk(0, true));
        assert_eq!(mic_gain(&app), 0.0, "muted and held");
        app.config.mic_muted = false;
        // Hotkeys let go (Settings open) while held: the release never comes, so it is not
        // waited for, and push-to-talk starts again with the hotkey up.
        app.unbind_hotkeys();
        assert_eq!(mic_gain(&app), 0.25, "push-to-talk off while its hotkey is not registered");
        app.set_push_to_talk(true);
        assert_eq!(mic_gain(&app), 0.0, "on again, not held");
        // Off because the desktop said it has no key, which its first press proves wrong.
        app.set_push_to_talk(false);
        app.talk_keyless = true;
        app.set_status(talk_without_a_key(), None, true);
        app.handle_hotkey(&ctx, Action::Talk(0, true));
        assert_eq!(mic_gain(&app), 0.25, "held");
        assert!(app.status.is_none(), "still said to have no key");
        app.handle(&ctx, Action::Talk(0, false));
        assert_eq!(mic_gain(&app), 0.0, "let go");
    }

    #[test]
    fn push_to_talk_that_cannot_be_registered_does_not_silence_the_mic() {
        let registered = |first: Option<&str>, second: Option<&str>, failed: &[&str]| {
            let second = crate::config::SecondHotkeys { push_to_talk: second.map(Into::into), ..Default::default() };
            let hotkeys = Hotkeys { push_to_talk: first.map(Into::into), second, ..Default::default() };
            let (bindings, actions) = hotkey_bindings(&hotkeys);
            let failed: Vec<String> = failed.iter().map(|&f| f.into()).collect();
            !registered_talks(&bindings, &actions, &failed).is_empty()
        };
        assert!(registered(Some("F9"), None, &[]));
        assert!(registered(Some("F9"), None, &["Ctrl+Alt+R"]));
        // Taken by another application: nothing could ever let the mic through.
        assert!(!registered(Some("F9"), None, &["F9"]));
        assert!(!registered(None, None, &[]));
        // One of two taken: the other still works.
        assert!(registered(Some("F9"), Some("F10"), &["F9"]));
        assert!(!registered(Some("F9"), Some("F10"), &["F9", "F10"]));
        // The same as another action's: registered once, for that action.
        assert!(!registered(Some("Ctrl+Alt+R"), None, &[]));
        // Only the registered one counts, so a desktop that gives it no key turns push-to-talk off.
        let second = crate::config::SecondHotkeys { push_to_talk: Some("F10".into()), ..Default::default() };
        let hotkeys = Hotkeys { push_to_talk: Some("F9".into()), second, ..Default::default() };
        let (bindings, actions) = hotkey_bindings(&hotkeys);
        assert_eq!(registered_talks(&bindings, &actions, &["F9".into()]), [3], "Start / Stop, Pause, F9, F10");
        // Global hotkeys unavailable on this desktop.
        let mut app = test_app();
        app.config.hotkeys.push_to_talk = Some("F9".into());
        assert!(app.hotkeys.is_none());
        app.bind_hotkeys();
        assert_eq!(app.channel(InputKind::Microphone).2, 1.0);
    }

    #[test]
    fn hotkeys_stay_registered_while_settings_are_locked() {
        // Settings open while recording: everything there is locked, and Stop and Pause must
        // still work from a game.
        assert!(hotkeys_wanted(true, true));
        // Settings open otherwise: let go, so a combination can be typed there.
        assert!(!hotkeys_wanted(true, false));
        assert!(hotkeys_wanted(false, false));
        let mut app = test_app();
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::General, capturing: None });
        app.sync_hotkeys();
        assert!(!app.hotkeys_bound);
        app.settings = None;
        app.sync_hotkeys();
        assert!(app.hotkeys_bound);
    }

    #[test]
    fn the_camera_picture_is_put_on_screen_at_the_preview_rate() {
        let ctx = test_context();
        let mut app = test_app();
        assert_eq!(app.config.preview_fps, 5);
        let camera = Camera::start_with(
            |shared, _| {
                while !shared.stopped() {
                    thread::sleep(Duration::from_millis(1));
                }
                Ok(())
            },
            true,
            None,
        );
        let shared = camera.shared.clone();
        app.camera = Some(camera);
        let picture = || CameraFrame { width: 2, height: 2, bgra: [10, 20, 30, 255].repeat(4) };
        shared.deliver(picture(), None);
        app.update_camera_texture(&ctx, false);
        assert_eq!(app.camera_seq, Some(1), "the first picture is not shown at once");
        assert!(app.camera_texture.is_some(), "no camera picture");
        let image = camera_image(&picture());
        assert_eq!((image.resolution(), image.pixels()[3]), ([2, 2], Color32::from_rgb(30, 20, 10)), "BGRA read as another order");
        // The window drawn again before the next is due (the mouse, the meters): it waits.
        let due = app.camera_due;
        assert!(due > Instant::now() + Duration::from_millis(150), "the next picture is not due a preview interval later");
        app.camera_due = Instant::now() + Duration::from_secs(60);
        shared.deliver(picture(), None);
        app.update_camera_texture(&ctx, false);
        assert_eq!(app.camera_seq, Some(1), "camera pictures put on screen faster than the preview's");
        // Once due it goes.
        app.camera_due = Instant::now();
        app.update_camera_texture(&ctx, false);
        assert_eq!(app.camera_seq, Some(2), "the newer picture never shows");
        // A camera that stopped loses its picture at once.
        shared.deliver(picture(), None);
        *shared.latest.lock().unwrap() = None;
        app.update_camera_texture(&ctx, false);
        assert!(app.camera_texture.is_none(), "the stopped camera's last picture stays on screen");
    }

    #[test]
    fn the_camera_picture_goes_with_the_screen_picture() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let interval = ms(200);
        // The first goes at once.
        assert_eq!(camera_picture_now(None, t, false, interval), Some(t + interval));
        // With a new screen picture, though not due: its own clock then waits 1.5 intervals.
        assert_eq!(camera_picture_now(Some(t + ms(200)), t + ms(20), true, interval), Some(t + ms(320)));
        // Without one, on its own clock.
        assert_eq!(camera_picture_now(Some(t + ms(200)), t + ms(120), false, interval), None);
        assert_eq!(camera_picture_now(Some(t + ms(200)), t + ms(197), false, interval), Some(t + ms(400)));
        // Its own clock came due just before a screen picture: from then on it goes with the
        // screen's every time, and its own clock never comes due between them.
        let mut due = camera_picture_now(Some(t), t, false, interval).unwrap();
        let mut now = t + ms(10);
        for _ in 0..10 {
            due = camera_picture_now(Some(due), now, true, interval).expect("left for a pass of its own");
            assert!(due > now + interval, "its own clock comes due before the next screen picture");
            now += interval;
        }
    }

    #[test]
    fn the_camera_picture_keeps_the_preview_rate_on_its_own_clock() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        // Shown on time, or a little late: the next is one interval after the one due.
        assert_eq!(next_camera_due(t, t, ms(200)), t + ms(200));
        assert_eq!(next_camera_due(t, t + ms(60), ms(200)), t + ms(200));
        // Shown a little early (woken just before): still one interval after the one due.
        assert_eq!(next_camera_due(t + ms(3), t, ms(200)), t + ms(203));
        // After a long while without pictures, from now, without catching up.
        assert_eq!(next_camera_due(t, t + ms(900), ms(200)), t + ms(1100));
    }

    #[cfg(windows)]
    #[test]
    fn an_audio_input_that_fails_during_a_session_is_told() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        app.system = Some(Input::broken(InputKind::System, "no output"));
        app.mic = Some(Input::broken(InputKind::Microphone, "unplugged"));
        let start = Instant::now();
        while !(input_failed(&app.system) && input_failed(&app.mic)) && start.elapsed() < Duration::from_secs(1) {
            thread::sleep(Duration::from_millis(5));
        }
        app.audio_ended();
        assert!(app.status.is_none(), "nothing is recorded");
        // No such window: a session with nothing to capture.
        let opts = SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None };
        app.rec = RecState::Active { session: Session::start(opts, None).unwrap(), mixer: None, recording: None, replay: true };
        let told = |app: &mut App| {
            app.audio_ended();
            app.status.take().map(|s| s.text)
        };
        // There is no output on this computer to miss (`system_devices` is empty).
        assert_eq!(told(&mut app).as_deref(), Some("Sin sonido de Micrófono: unplugged"));
        assert_eq!(told(&mut app), None, "once");
        // A recording started while the replay buffer runs has no microphone either.
        assert!(app.start_session(&ctx));
        assert_eq!(told(&mut app).as_deref(), Some("Sin sonido de Micrófono: unplugged"));
        // Plugged in again.
        app.mic = Some(Input::idle(InputKind::Microphone));
        assert_eq!(told(&mut app).as_deref(), Some("Vuelve el sonido de Micrófono."));
        assert_eq!(told(&mut app), None, "once");
        // The only output is unplugged, and then Settings is opened, which lists the devices again.
        app.system_devices = vec![audio::Device { id: "usb".into(), name: "USB".into() }];
        assert_eq!(told(&mut app).as_deref(), Some("Sin sonido de Audio del escritorio: no output"));
        app.system_devices.clear();
        assert_eq!(told(&mut app), None, "it is not back");
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_replay_buffer_that_stopped_by_itself_can_still_be_saved() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        app.config.output_dir = std::env::temp_dir().join(format!("tinycorder-kept-replay-{}", std::process::id()));
        // A session with nothing to capture (no such window), with half a second in its replay buffer.
        let session = |app: &mut App| {
            let opts = SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None };
            let session = Session::start(opts, None).unwrap();
            let mut outputs = session.shared.outputs.lock().unwrap();
            outputs.set_replay(Some(10));
            for i in 0..15 {
                let packet = crate::media::Packet { data: vec![0; 8].into(), time: i * 333_333, duration: 333_333, key: i == 0, track: 0 };
                outputs.video(packet, || Ok(crate::fmp4::Format::Video { width: 64, height: 64, avcc: vec![1; 16] }));
            }
            drop(outputs);
            app.rec = RecState::Active { session, mixer: None, recording: None, replay: true };
        };
        // Stopped by the user: it is not wanted.
        session(&mut app);
        app.stop_replay(&ctx);
        assert!(!app.can_save_replay());
        assert!(!app.last_session.take().unwrap().by_itself);
        // The game crashed.
        session(&mut app);
        app.stop_session(&ctx, StopReason::Ended);
        assert!(app.last_session.take().unwrap().by_itself, "the diagnostics say so");
        assert!(!app.is_replaying() && app.can_save_replay());
        let status = app.status.take().expect("told").text;
        assert!(status.ends_with("Aún puedes guardar la repetición."), "{status}");
        // It cannot be saved there: it is not lost.
        let dir = std::mem::replace(&mut app.config.output_dir, std::env::current_exe().unwrap());
        let save = |app: &mut App| {
            app.save_replay(&ctx);
            let start = Instant::now();
            while app.status.is_none() && start.elapsed() < Duration::from_secs(5) {
                app.poll(&ctx);
                thread::sleep(Duration::from_millis(5));
            }
            app.status.take().expect("a status")
        };
        assert!(save(&mut app).error && app.can_save_replay());
        app.config.output_dir = dir;
        let status = save(&mut app);
        assert!(!status.error && status.file.is_some_and(|file| file.is_file()), "{}", status.text);
        assert!(!app.can_save_replay(), "its memory is not given back");
        std::fs::remove_dir_all(&app.config.output_dir).unwrap();
    }

    #[test]
    fn a_recording_the_capture_cut_short_says_why_once_saved() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        for (error, expected) in [(Some("the screen was rotated"), "La captura se detuvo: the screen was rotated. Grabación guardada: "), (None, "Grabación guardada: ")] {
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(PathBuf::from("rec.mp4"))).unwrap();
            (app.rec, app.capture_error) = (RecState::Saving(rx), error.map(str::to_owned));
            app.poll(&test_context());
            let status = app.status.take().expect("a status");
            assert!(status.text.starts_with(expected) && status.file.is_some(), "{}", status.text);
            // It is no error on the status bar, but the diagnostics have it, once and without the file.
            app.open_diagnostics(&test_context());
            let text = app.diagnostics.take().unwrap().text;
            assert_eq!(text.matches("the screen was rotated\n").count(), 1, "{text}");
            assert!(!text.contains("rec.mp4"), "{text}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn an_application_without_a_window_keeps_its_audio() {
        // This process has no window to list, as an application closed to the notification area.
        let ctx = test_context();
        let mut app = test_app();
        let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert!(!capture::list_audio_apps().iter().any(|a| a.exe == exe));
        app.config.app_audio = Some(exe);
        app.config.system_audio = false;
        let pid = std::process::id();
        app.app_audio = Some(Input::idle(InputKind::Application(pid)));
        // No such window: the session ends at once, but the inputs are looked at before.
        app.selected = Some(SourceId::Window(0));
        app.start_session(&ctx);
        assert_eq!(app.app_audio.as_ref().map(|a| a.kind), Some(InputKind::Application(pid)), "its channel was dropped");
        // Nor when its capture is started again, as after an error.
        app.restart_app_audio();
        assert_eq!(app.captured_app(), Some(pid), "dropped when started again");
        // Another program in that process id now: the application did exit.
        app.config.app_audio = Some("exited.exe".into());
        (app.rec, app.selected) = (RecState::Idle, Some(SourceId::Window(0)));
        app.start_session(&ctx);
        assert!(app.app_audio.is_none());
    }

    #[test]
    fn a_camera_that_stopped_is_left_out_and_the_user_told() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        app.config.camera = Some(CameraConfig { device: "cam".into(), name: "Cam".into(), place: Place { x: 1.0, y: 1.0, width: 0.2 }, only: false });
        app.camera = Some(Camera::start_with(|_, _| Err("unplugged".into()), true, None));
        let start = Instant::now();
        while !app.camera.as_ref().unwrap().shared.ended() && start.elapsed() < Duration::from_secs(1) {
            thread::sleep(Duration::from_millis(5));
        }
        app.poll(&ctx);
        assert!(app.overlay().is_none(), "screenshots and new recordings would still get the camera");
        let status = app.status.as_ref().expect("a status");
        assert!(status.text.contains("unplugged"), "status: {}", status.text);
        // Plugged in again: it sends pictures.
        app.camera.as_ref().unwrap().shared.deliver(CameraFrame { width: 2, height: 2, bgra: vec![0; 16] }, None);
        app.poll(&ctx);
        assert!(app.overlay().is_some());
        let status = app.status.as_ref().expect("a status");
        assert!(!status.error && status.text == "La cámara vuelve a funcionar.", "status: {}", status.text);
    }

    #[test]
    fn application_audio_follows_the_application_to_its_new_process() {
        // (process captured, process of that application running now, capture failed)
        assert!(app_audio_stale(None, Some(2), false), "started after tinycorder");
        assert!(app_audio_stale(Some(1), Some(2), false), "restarted: a new process");
        assert!(app_audio_stale(Some(1), None, false), "exited: desktop audio must take it back");
        assert!(app_audio_stale(Some(1), Some(1), true), "its capture failed");
        assert!(!app_audio_stale(Some(1), Some(1), false));
        assert!(!app_audio_stale(None, None, false));
    }

    #[test]
    fn opening_the_add_menu_does_not_pick_a_source() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.config.region = Some(Region { x: 100, y: 100, width: 800, height: 600 });
        app.source_lost("gone".into());
        // The + menu lists the sources again: the region drawn on the window that went away
        // must not end up recording another source the user never chose.
        app.refresh_source_list();
        assert!(app.selected.is_none(), "{:?} chosen without the user", app.selected);
        // Choosing one does away with what was said of the last (this one says something of its own).
        app.select_source(&test_context(), SourceId::Window(1));
        assert_ne!(app.status.map(|s| s.text).as_deref(), Some("gone"));
    }

    #[test]
    fn the_size_said_in_settings_counts_the_picture_and_every_audio_track() {
        // 12 Mbit/s at 1080p60 and 192 kbit/s of sound.
        let mut c = Config::default();
        (c.quality, c.fps, c.system_audio, c.mic) = (Quality::Medium, 60, true, false);
        let minute = |c: &Config| Rate::new(c, (1920, 1080)).bytes(c.quality, 60);
        assert_eq!(minute(&c), 91_440_000);
        (c.mic, c.separate_audio_tracks) = (true, true);
        assert_eq!(minute(&c), 94_320_000, "desktop, microphone and the mix");
        c.region = Some(Region { x: 0, y: 0, width: 960, height: 1080 });
        assert_eq!(minute(&c), 49_320_000, "half the picture");
        (c.system_audio, c.mic, c.region) = (false, false, None);
        assert_eq!(minute(&c), 90_000_000, "no sound");
    }

    #[test]
    fn separate_tracks_add_one_per_source_to_the_mix() {
        assert_eq!(audio_tracks(0, true), 0, "no sound, no track");
        assert_eq!(audio_tracks(1, true), 1, "one source is the mix");
        assert_eq!(audio_tracks(3, false), 1);
        assert_eq!(audio_tracks(3, true), 4);
    }

    #[test]
    fn a_recording_saved_whole_is_not_repaired_at_the_next_start() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        for (result, kept) in [(Ok(PathBuf::from("rec.mp4")), false), (Err("disk full".to_owned()), true)] {
            let mut app = test_app();
            app.config.recording_started(PathBuf::from("rec.mp4"));
            let (tx, rx) = mpsc::channel();
            tx.send(result).unwrap();
            app.rec = RecState::Saving(rx);
            app.poll(&ctx);
            assert_eq!(!app.config.unfinished.is_empty(), kept);
        }
    }

    #[test]
    fn a_session_that_ended_says_why() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let encoder = "could not start the H.264 encoder";
        for recording in [false, true] {
            // Without an error the source went away; with one, that error is what is shown.
            let gone = stop_message(&StopReason::Ended, None, recording).unwrap();
            let message = stop_message(&StopReason::Ended, Some(encoder), recording).unwrap();
            assert!(message.contains(encoder) && !message.contains(&gone[..gone.find(';').unwrap()]), "{message}");
        }
        let message = stop_message(&StopReason::EncoderFailed(encoder.into()), None, false).unwrap();
        assert!(message.contains(encoder), "{message}");
        assert!(stop_message(&StopReason::User, None, false).is_none());
    }

    #[test]
    fn a_saved_window_is_found_again_when_its_title_changed() {
        let window = |id, label: &str| Source { id: SourceId::Window(id), label: label.into() };
        let sources = vec![
            Source { id: SourceId::Monitor(1), label: "Display 1 (1920×1080)".into() },
            window(2, "#general | Server - Discord — Discord.exe"),
            window(3, "Page — Mozilla Firefox — firefox.exe"),
            window(4, "Mail — Mozilla Firefox — firefox.exe"),
            window(5, "Settings — ApplicationFrameHost.exe"),
            window(6, "Downloads — explorer.exe"),
            window(7, "Untitled — "),
        ];
        let found = |label| saved_source(&sources, label).map(|s| s.id);
        // The same name first, also with other windows of the application.
        assert_eq!(found("Mail — Mozilla Firefox — firefox.exe"), Some(SourceId::Window(4)));
        assert_eq!(found("Display 1 (1920×1080)"), Some(SourceId::Monitor(1)));
        // The same display, rotated since.
        assert_eq!(found("Display 1 (1080×1920)"), Some(SourceId::Monitor(1)));
        assert_eq!(found("Display 1 (1920×1080) DELL"), None);
        // Its title changed: the only window of the application.
        assert_eq!(found("#old | Server - Discord — discord.exe"), Some(SourceId::Window(2)));
        // Not which of several, nor a Store app or a folder (other applications): none.
        assert_eq!(found("Other — Mozilla Firefox — firefox.exe"), None);
        assert_eq!(found("Calculator — ApplicationFrameHost.exe"), None);
        assert_eq!(found("Pictures — explorer.exe"), None);
        // Not open, an application whose name could not be read, a display that is gone: none.
        assert_eq!(found("Chat — Slack.exe"), None);
        assert_eq!(found("Other — "), None);
        assert_eq!(found("Display 2 (1920×1080)"), None);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_closed_window_is_followed_only_to_a_new_one_of_its_process() {
        let sources: Vec<_> = [(1, "Game — game.exe"), (2, "Game — game.exe"), (3, "Game — game.exe"), (4, "Other — game.exe")]
            .map(|(id, label)| Source { id: SourceId::Window(id), label: label.into() })
            .into();
        let owner_of = |window| Some(if window == 2 { 20 } else { 10 });
        let found = |known: &[isize], owner| {
            let known: Vec<_> = known.iter().map(|&id| SourceId::Window(id)).collect();
            new_window(&sources, &known, Some("Game — game.exe"), owner, owner_of)
        };
        assert_eq!(found(&[1], Some(10)), Some(SourceId::Window(3)), "not the other process's");
        assert_eq!(found(&[1, 3], Some(10)), None);
        assert_eq!(found(&[1], None), Some(SourceId::Window(2)), "its process could not be read");
    }

    #[cfg(windows)]
    #[test]
    fn the_region_of_a_saved_source_that_is_not_there_waits_for_it() {
        let mut app = test_app();
        let region = Some(Region { x: 10, y: 10, width: 640, height: 360 });
        app.config.source_label = Some("Closed — closed.exe".into());
        app.config.region = region;
        app.pick_saved_source();
        assert_eq!((app.config.region, app.config.absent_region), (None, region), "recorded from another source");
        assert!(!app.on_saved_source(), "its name would be replaced by that of the one in its place");
        app.pick_saved_source();
        assert_eq!(app.config.absent_region, region, "forgotten at the second start without it");
        // It is there again: any source listed will do.
        let Some(label) = app.sources.first().map(|s| s.label.clone()) else { return };
        app.config.source_label = Some(label);
        app.pick_saved_source();
        assert_eq!((app.config.region, app.config.absent_region), (region, None));
        assert!(app.on_saved_source());
        // Another one chosen: it is no longer wanted.
        app.config.absent_region = region;
        app.select_source(&test_context(), SourceId::Window(0));
        assert_eq!((app.config.region, app.config.absent_region), (None, None));
    }

    #[test]
    fn saved_message_survives_a_source_that_is_gone() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        // The recorded window was closed: its handle no longer exists.
        app.selected = Some(SourceId::Window(0));
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(PathBuf::from("rec.mp4"))).unwrap();
        app.rec = RecState::Saving(rx);
        app.poll(&ctx);
        let status = app.status.as_ref().expect("status");
        assert!(status.text.starts_with("Grabación guardada"), "status: {}", status.text);
        assert_eq!(status.file.as_deref(), Some(std::path::Path::new("rec.mp4")));
        // A new window of the same name is looked for a moment (a game switching to full screen
        // opens one), then the closed window is no longer the source.
        #[cfg(not(target_os = "linux"))]
        {
            assert!(app.window_gone.is_some(), "a new window is not looked for");
            let now = Instant::now();
            app.window_gone = Some(WindowGone { until: now, next: now, known: Vec::new(), error: None });
            app.restart_preview(&ctx);
        }
        assert!(app.selected.is_none(), "the closed window is still shown as the source");
        let status = app.status.as_ref().expect("status");
        assert!(status.text.starts_with("Grabación guardada"), "status: {}", status.text);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_display_whose_capture_broke_off_is_tried_again_once() {
        let display = Some(SourceId::Monitor(1));
        assert!(retry_display(display, None));
        assert!(!retry_display(display, Some(Instant::now())), "over and over");
        assert!(retry_display(display, Instant::now().checked_sub(Duration::from_secs(6))), "the screen turned back later");
        assert!(!retry_display(Some(SourceId::Window(1)), None) && !retry_display(None, None), "a closed window");
        #[cfg(windows)]
        {
            let open = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
            assert!(retry_display(Some(SourceId::Window(open.0 as isize)), None), "the driver restarted");
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_display_back_with_another_handle_is_the_source_again() {
        use crate::platform::capture::{display_id, list_displays};
        // On macOS a real one can be number 1.
        const NO_DISPLAY: isize = 0x7fff_fff0;
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        let Some(screen) = list_displays().into_iter().next() else { return eprintln!("skipped, no screen") };
        let SourceId::Monitor(handle) = screen.id else { unreachable!() };
        let Some(id) = display_id(handle) else { return eprintln!("skipped, a screen with no monitor") };
        let region = Some(Region { x: 10, y: 10, width: 100, height: 100 });
        // By a handle from before it was disconnected; another one of the same name is connected.
        let old = Source { id: SourceId::Monitor(NO_DISPLAY), label: screen.label.clone() };
        app.sources = vec![old.clone()];
        (app.selected, app.config.region, app.config.source_label) = (Some(old.id), region, Some(old.label.clone()));
        app.display_id = Some("another of the same name".into());
        app.source_lost("gone".into());
        assert!(!app.find_display() && app.selected.is_none(), "another display was taken for it");
        assert!(app.display_gone.is_some(), "it is no longer looked for");
        app.display_gone.as_mut().unwrap().id = id.clone();
        assert!(app.find_display());
        assert_eq!((app.selected, app.config.region), (Some(screen.id), region));
        assert!(app.display_gone.is_none() && app.status.is_none(), "still said to be gone");
        // One that is there but cannot be captured is not looked for.
        app.source_lost("refused".into());
        assert!(app.display_gone.is_none());
        // One that stood in for the saved source, or was never chosen, comes back as that.
        for saved in [Some("Game — game.exe".to_owned()), None] {
            app.sources = vec![old.clone()];
            (app.selected, app.display_id, app.config.source_label) = (Some(old.id), Some(id.clone()), saved.clone());
            app.source_lost("gone".into());
            assert!(app.find_display());
            assert_eq!((app.selected, &app.config.source_label), (Some(screen.id), &saved));
        }
        // The saved display is there when the one that stood in for it goes.
        app.sources = vec![Source { id: SourceId::Monitor(NO_DISPLAY), label: "stand-in".into() }];
        (app.selected, app.display_id) = (Some(SourceId::Monitor(NO_DISPLAY)), Some("another".into()));
        (app.config.source_label, app.config.region, app.config.absent_region) = (Some(screen.label.clone()), None, region);
        app.source_lost("gone".into());
        assert!(app.find_display());
        assert_eq!((app.selected, app.config.region, app.config.absent_region), (Some(screen.id), region, None));
    }

    #[cfg(windows)]
    #[test]
    fn minimized_the_capture_and_desktop_audio_rest_until_needed() {
        use crate::platform::capture::{display_id, list_displays};
        const NO_DISPLAY: isize = 0x7fff_fff0;
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        let Some(screen) = list_displays().into_iter().next() else { return eprintln!("skipped, no screen") };
        let SourceId::Monitor(handle) = screen.id else { unreachable!() };
        app.sources = vec![screen.clone()];
        app.selected = Some(screen.id);
        app.restart_preview(&ctx);
        if app.preview.is_none() {
            return eprintln!("skipped, the screen cannot be captured");
        }
        app.system = Some(Input::idle(InputKind::System));
        app.mic = Some(Input::idle(InputKind::Microphone));
        app.rest();
        assert!(app.resting && app.preview.is_none() && app.system.is_none(), "still open");
        assert!(app.mic.is_some(), "a microphone can be slow to open again");
        app.wake(&ctx, true);
        assert!(!app.resting && app.preview.is_some() && app.system.is_some(), "not opened again");
        // A recording opens its own capture.
        app.rest();
        app.wake(&ctx, false);
        assert!(app.preview.is_none() && app.system.is_some());
        // With nothing to close there is nothing to open again: a source being looked for stays so.
        app.rest();
        assert!(!app.resting && app.system.is_some());
        // The display went and came back meanwhile, with another handle.
        let Some(id) = display_id(handle) else { return eprintln!("skipped, a screen with no monitor") };
        (app.selected, app.display_id, app.resting) = (Some(SourceId::Monitor(NO_DISPLAY)), Some(id), true);
        app.wake(&ctx, false);
        assert_eq!(app.selected, Some(screen.id), "a recording would not start");
        assert!(app.status.is_none(), "said to be gone");
    }

    #[test]
    fn a_saved_display_is_found_by_its_name_in_every_language() {
        let source = |id, label: &str| Source { id: SourceId::Monitor(id), label: label.into() };
        for labels in [["Display 1 (1920×1080) DELL", "Display 2 (2560×1440) LG", "Display 2 (1440×2560) LG"], ["显示器 1（1920×1080）DELL", "显示器 2（2560×1440）LG (HDMI)", "显示器 2（1440×2560）LG (HDMI)"]] {
            let sources = [source(1, labels[0]), source(2, labels[1])];
            let found = |label: &str| saved_source(&sources, label).map(|s| s.id);
            assert_eq!(found(labels[2]), Some(SourceId::Monitor(2)), "turned: {}", labels[2]);
            assert_eq!(found("Game — game.exe"), None, "a display was taken for a window in {}", labels[0]);
            assert_eq!(found("Game 2 (LG) — game.exe"), None, "a display was taken for a window in {}", labels[0]);
        }
        // Saved in one language and listed in another, at another size: Settings could not save its
        // new name when the language changed, as another display stood in for it.
        let sources = [source(1, "Display 1 (1920×1080) DELL"), source(2, "Display 2 (2560×1440) LG")];
        let found = |label: &str| saved_source(&sources, label).map(|s| s.id);
        assert_eq!(found("Pantalla 2 (1920×1080) LG"), Some(SourceId::Monitor(2)));
        assert_eq!(found("显示器 2（1920×1080）LG"), Some(SourceId::Monitor(2)));
        assert_eq!(found("Pantalla 3 (1920×1080) OTHER"), None);
        // Another main monitor changes the numbers; on Linux the name says which one it is.
        assert_eq!(found("Display 1 (2560×1440) LG"), cfg!(target_os = "linux").then_some(SourceId::Monitor(2)));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_recording_does_not_start_on_a_window_that_is_gone() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        app.config.system_audio = false;
        app.selected = Some(SourceId::Window(0));
        app.picking_region = true;
        // The recording was said to start, with nothing in it.
        let (text, on) = app.handle_hotkey(&ctx, Action::ToggleRecording).expect("nothing said");
        assert!(!on && text.starts_with("La fuente ya no"), "{text}");
        assert!(matches!(app.rec, RecState::Idle));
        assert!(app.window_gone.is_some(), "its new window is still looked for");
        assert!(!app.picking_region, "a region drawn from now on would not be recorded");
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_failed_save_is_still_said_once_its_window_is_gone() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        for failed_after in [true, false] {
            let mut app = test_app();
            app.selected = Some(SourceId::Window(0));
            app.set_status("old error", None, true);
            app.restart_preview(&ctx);
            if failed_after {
                app.set_status("disk full", None, true);
            }
            let gone = app.window_gone.as_mut().expect("a new window is looked for");
            (gone.until, gone.next) = (Instant::now(), Instant::now());
            app.restart_preview(&ctx);
            let text = &app.status.as_ref().unwrap().text;
            // An error from before the window closed gives way to what happened to the source.
            assert!(if failed_after { text == "disk full" } else { text.starts_with("La fuente ya no") }, "status: {text}");
        }
    }

    #[test]
    fn a_hotkey_that_cannot_start_says_why() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        // The recording just stopped is still being written: neither can start yet.
        let (_saving, rx) = mpsc::channel();
        app.rec = RecState::Saving(rx);
        for action in [Action::ToggleRecording, Action::ToggleReplay] {
            app.set_status("Guardando grabación…", None, false);
            let (text, on) = app.handle_hotkey(&ctx, action).expect("nothing said");
            assert!(text.starts_with("Espera a que se guarde") && !on, "{text}");
            assert_eq!(app.status.as_ref().unwrap().text, text, "the status bar says it too");
        }
        // No source, and no replay buffer to save; asked twice, said twice.
        app.rec = RecState::Idle;
        for action in [Action::ToggleRecording, Action::SaveReplay, Action::SaveReplay] {
            assert!(app.handle_hotkey(&ctx, action).is_some());
        }
        // One with nothing to say leaves the message there was, even an error.
        app.set_status("disk full", None, true);
        assert!(app.handle_hotkey(&ctx, Action::ToggleMicMute).is_none());
        assert_eq!(app.status.as_ref().unwrap().text, "disk full");
    }

    #[test]
    fn a_file_saved_at_the_same_moment_does_not_hide_a_failed_save() {
        let ctx = test_context();
        let mut app = test_app();
        app.spawn_job(&ctx, || failed("disk full".into()));
        app.spawn_job(&ctx, || saved("replay saved".into(), PathBuf::from("replay.mp4")));
        while !app.jobs.iter().all(JoinHandle::is_finished) {
            thread::sleep(Duration::from_millis(1));
        }
        app.poll(&ctx);
        assert_eq!(app.status.as_ref().unwrap().text, "disk full");
    }

    #[test]
    fn a_new_release_opens_the_dialog_unless_skipped() {
        let ctx = test_context();
        let release = Release { version: "9.0.0".into(), installer: None };
        for (skipped, dialog) in [(None, true), (Some("8.0.0"), true), (Some("9.0.0"), false)] {
            let mut app = test_app();
            app.config.skipped_version = skipped.map(str::to_owned);
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(Some(release.clone()))).unwrap();
            app.update_check = Some(UpdateCheck { result: rx, manual: false });
            app.poll(&ctx);
            assert_eq!(app.update_dialog, dialog, "skipped version: {skipped:?}");
            assert_eq!(app.update.as_ref(), Some(&release), "the status bar link is always shown");
        }
        let mut app = test_app();
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(None)).unwrap();
        app.update_check = Some(UpdateCheck { result: rx, manual: false });
        app.poll(&ctx);
        assert!(!app.update_dialog, "no newer release");
    }

    #[test]
    fn a_requested_update_check_reuses_a_pending_check_and_shows_a_skipped_release() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        app.config.check_updates = false;
        app.updating = Updating::Failed("previous download failed".into());
        app.config.skipped_version = Some("9.0.0".into());
        let (tx, rx) = mpsc::channel();
        app.update_check = Some(UpdateCheck { result: rx, manual: false });
        app.check_for_updates(&ctx, true);
        tx.send(Ok(Some(Release { version: "9.0.0".into(), installer: None }))).unwrap();
        app.poll(&ctx);
        assert!(app.update_dialog, "an explicit check shows even a skipped release");
        assert_eq!(app.update.unwrap().version, "9.0.0", "the pending request was reused");
        assert!(!app.config.check_updates, "the start-up preference is unchanged");
        assert_eq!(app.config.skipped_version.as_deref(), Some("9.0.0"));
        assert!(app.update_check.is_none());
        assert!(matches!(app.updating, Updating::No), "a fresh result clears an earlier download failure");
        assert!(app.status.is_none(), "the dialog and the status bar's link name the release, not the status too");
    }

    #[test]
    fn an_update_check_answering_during_a_download_keeps_the_release_being_installed() {
        let ctx = test_context();
        let mut app = test_app();
        let installing = Release { version: "9.0.0".into(), installer: None };
        (app.update, app.update_dialog) = (Some(installing.clone()), true);
        let (_download, downloading) = mpsc::channel();
        app.updating = Updating::Downloading(downloading);
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(None)).unwrap();
        app.update_check = Some(UpdateCheck { result: rx, manual: true });
        app.poll(&ctx);
        assert_eq!(app.update.as_ref(), Some(&installing));
        assert!(app.update_dialog, "the dialog shows the download");
        assert!(app.update_check.is_none(), "another check can be requested later");
    }

    #[test]
    fn a_requested_update_check_reports_success_failure_and_a_stopped_worker() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let ctx = test_context();
        for (result, expected, error) in [
            (Some(Ok(None)), "Tinycorder is up to date.", false),
            (Some(Err("offline".into())), "Could not check for updates: offline", true),
            (None, "Could not check for updates: The update check stopped.", true),
        ] {
            let mut app = test_app();
            app.update = Some(Release { version: "9.0.0".into(), installer: None });
            let (tx, rx) = mpsc::channel();
            app.update_check = Some(UpdateCheck { result: rx, manual: true });
            app.poll(&ctx);
            assert!(app.status.is_none(), "a pending check has no result yet");
            if let Some(result) = result {
                tx.send(result).unwrap();
            }
            drop(tx);
            app.poll(&ctx);
            let status = app.status.unwrap();
            assert_eq!(status.text, expected);
            assert_eq!(status.error, error);
            assert_eq!(app.update.is_some(), error, "a failed check keeps the known release; an up-to-date result clears it");
            assert!(app.update_check.is_none(), "another check can now be requested");
        }
        let mut app = test_app();
        let (tx, rx) = mpsc::channel();
        tx.send(Err("offline".into())).unwrap();
        app.update_check = Some(UpdateCheck { result: rx, manual: false });
        app.poll(&ctx);
        assert!(app.status.is_none(), "automatic checks remain quiet on failure");
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_failed_update_download_is_told() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let ctx = test_context();
        let mut app = test_app();
        let (tx, rx) = mpsc::channel();
        tx.send(Err("the file does not match its SHA-256".into())).unwrap();
        app.updating = Updating::Downloading(rx);
        app.poll(&ctx);
        match &app.updating {
            Updating::Failed(e) => assert_eq!(e, "Could not download the update: the file does not match its SHA-256"),
            _ => panic!("not failed"),
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn the_window_place_is_kept_while_shown_normally_and_not_while_minimized() {
        let mut app = test_app();
        let ctx = test_context();
        // A 1.5 screen scale: egui's points are the desktop's pixels / 1.5.
        // `outer` is None where the desktop does not tell where the window is (Wayland).
        let pass = |app: &mut App, minimized: bool, maximized: bool, outer: Option<Rect>, inner: Rect| {
            let info = egui::ViewportInfo {
                native_pixels_per_point: Some(1.5),
                outer_rect: outer,
                inner_rect: outer.map(|_| inner),
                minimized: Some(minimized),
                maximized: Some(maximized),
                fullscreen: Some(false),
                ..Default::default()
            };
            let mut input = egui::RawInput { screen_rect: Some(inner), ..Default::default() };
            input.viewports.insert(egui::ViewportId::ROOT, info);
            let mut output = ctx.run_ui(input, |ui| app.track_window_place(ui.ctx()));
            output.textures_delta.clear(); // no renderer
        };
        let normal = Rect::from_min_size(egui::pos2(200.0, 100.0), vec2(1000.0, 700.0));
        pass(&mut app, false, false, Some(normal), normal.shrink(5.0));
        let kept = WindowPlace { position: cfg!(windows).then_some([300, 150]), size: [990.0, 690.0], maximized: false };
        assert_eq!(app.window_place, Some(kept));
        // Maximized: the size and place to restore to stay.
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0));
        pass(&mut app, false, true, Some(screen), screen);
        assert_eq!(app.window_place, Some(WindowPlace { maximized: true, ..kept }));
        // Minimized (to the tray, say) it is not where it should open again.
        pass(&mut app, true, false, None, Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::ZERO));
        assert_eq!(app.window_place, Some(WindowPlace { maximized: true, ..kept }));
        // Where the window's position is not known, its size still is.
        pass(&mut app, false, false, None, Rect::from_min_size(egui::Pos2::ZERO, vec2(1100.0, 750.0)));
        assert_eq!(app.window_place.map(|w| (w.size, w.maximized)), Some(([1100.0, 750.0], false)));
    }

    #[test]
    fn settings_page_names_and_the_general_heading_are_translated() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::Russian);
        let mut app = test_app();
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::General, capturing: None });
        let ctx = test_context();
        let frame = eframe::Frame::_new_kittest();
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))), ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| app.settings_dialog(ui.ctx(), &frame));
            output.textures_delta.clear(); // no renderer
            shapes = output.shapes;
        }
        let mut texts = Vec::new();
        let mut pending: Vec<egui::Shape> = shapes.into_iter().map(|s| s.shape).collect();
        while let Some(shape) = pending.pop() {
            match shape {
                egui::Shape::Vec(inner) => pending.extend(inner),
                egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                _ => {}
            }
        }
        i18n::set(Language::Spanish);
        assert_eq!(texts.iter().filter(|s| *s == "Общие").count(), 2, "the page button and heading: {texts:?}");
        assert!(texts.iter().any(|s| s == "Аудио"), "the Audio page button: {texts:?}");
        assert!(!texts.iter().any(|s| s == "General" || s == "Audio"));
    }

    #[test]
    fn the_settings_dialog_keeps_its_width_on_every_page_in_every_language() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let pages = [SettingsPage::General, SettingsPage::Recording, SettingsPage::Audio, SettingsPage::Hotkeys];
        // The Hotkeys page also while its first and last rows wait for a key, and while a second
        // combination is being added (row 13: push-to-talk's).
        let cases = pages.map(|page| (page, None)).into_iter().chain([(SettingsPage::Hotkeys, Some(0)), (SettingsPage::Hotkeys, Some(6)), (SettingsPage::Hotkeys, Some(13))]);
        let cases: Vec<_> = cases.collect();
        for language in Language::ALL {
            i18n::set(language);
            let mut widths = Vec::new();
            for &(page, capturing) in &cases {
                let mut app = test_app();
                app.settings = Some(SettingsDialog { draft: Config::default(), page, capturing });
                let ctx = test_context();
                apply_theme(&ctx); // the spacing users see
                // And the fonts: Segoe UI on Windows.
                apply_language(&ctx, Some(language), crate::platform::sys::ui_fonts(), crate::platform::sys::cjk_font);
                let frame = eframe::Frame::_new_kittest();
                let mut shapes = Vec::new();
                // The first passes size the dialog.
                for _ in 0..4 {
                    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))), ..Default::default() };
                    let mut output = ctx.run_ui(input, |ui| app.settings_dialog(ui.ctx(), &frame));
                    output.textures_delta.clear(); // no renderer
                    shapes = output.shapes;
                }
                let rect = ctx.memory(|m| m.area_rect(egui::Id::unique("settings"))).expect("the dialog was shown");
                widths.push(rect.width());
                let mut pending: Vec<egui::Shape> = shapes.into_iter().map(|c| c.shape).collect();
                while let Some(shape) = pending.pop() {
                    match shape {
                        egui::Shape::Vec(inner) => pending.extend(inner),
                        egui::Shape::Text(t) => assert!(!t.galley.elided, "{language:?} {page:?}: {:?} is cut", t.galley.text()),
                        _ => {}
                    }
                }
            }
            assert!(widths.iter().all(|&w| w == widths[0]), "{language:?}: {widths:?}");
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_long_status_keeps_its_links_and_the_cpu_inside_the_window() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for language in Language::ALL {
            i18n::set(language);
            // The bundled font (Linux, macOS) and, on Windows, the system's.
            let fonts = if cfg!(windows) { vec![None, crate::platform::sys::ui_fonts()] } else { vec![None] };
            for (width, fonts) in [900.0, 1180.0].into_iter().flat_map(|w| fonts.iter().map(move |f| (w, f.clone()))) {
                for (update, saved_file) in [(false, false), (true, false), (false, true), (true, true)] {
                    let mut app = test_app();
                    let text = "A long save error or recording path ".repeat(30);
                    app.status = Some(if saved_file { saved(text, PathBuf::from("rec.mp4")) } else { failed(text) });
                    app.cpu.percent = 12.3;
                    if update {
                        app.update = Some(Release { version: "10.10.10".into(), installer: None });
                    }
                    let ctx = test_context();
                    apply_language(&ctx, Some(language), fonts.clone(), crate::platform::sys::cjk_font);
                    let mut output = None;
                    // The fonts change at the second pass.
                    for _ in 0..2 {
                        let input = egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 620.0))),
                            ..Default::default()
                        };
                        let mut pass = ctx.run_ui(input, |ui| {
                            egui::Panel::bottom("status")
                                .frame(egui::Frame::new().inner_margin(Margin::symmetric(10, 4)))
                                .show(ui, |ui| app.status_bar(ui));
                        });
                        pass.textures_delta.clear(); // No renderer in this test.
                        output = Some(pass);
                    }
                    let mut pending: Vec<_> = output.unwrap().shapes.into_iter().map(|s| s.shape).collect();
                    let mut cpu = None;
                    let mut link = None;
                    while let Some(shape) = pending.pop() {
                        match shape {
                            egui::Shape::Vec(inner) => pending.extend(inner),
                            egui::Shape::Text(t) => {
                                // egui lays labels out in whole points, so a text can overhang its place by a
                                // fraction of a point.
                                let rect = t.galley.rect.translate(t.pos.to_vec2()).shrink(0.5);
                                assert!(rect.left() >= 10.0 && rect.right() <= width - 10.0 && rect.top() >= 580.0 && rect.bottom() <= 616.0,
                                    "{language:?}, width {width}, update {update}: {} at {rect:?}", t.galley.text());
                                match t.galley.text() {
                                    "CPU: 12.3%" => cpu = Some(rect),
                                    text if text == tr!("Mostrar en la carpeta", "Show in folder") => link = Some(rect),
                                    _ => {}
                                }
                            }
                            _ => {}
                        }
                    }
                    let cpu = cpu.expect("CPU drawn");
                    // A saved file's link stays whole and in sight, left of the CPU.
                    assert_eq!(link.is_some(), saved_file, "{language:?}");
                    if let Some(link) = link {
                        assert!(link.right() < cpu.left(), "{language:?}, width {width}: {link:?} reaches the CPU at {cpu:?}");
                    }
                }
            }
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn the_controls_fit_in_every_language() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for language in Language::ALL {
            i18n::set(language);
            let fonts = if cfg!(windows) { vec![None, crate::platform::sys::ui_fonts()] } else { vec![None] };
            // The smallest window and the usual one.
            for (width, fonts) in [900.0, 1180.0].into_iter().flat_map(|w| fonts.iter().map(move |f| (w, f.clone()))) {
                let ctx = test_context();
                apply_theme(&ctx);
                apply_language(&ctx, Some(language), fonts, crate::platform::sys::cjk_font);
                let mut app = test_app();
                // Its save button takes room from the replay buffer's name.
                app.kept_replay = Some(KeptReplay { outputs: Arc::default(), saved: Arc::default() });
                let shapes = drawn(&ctx, vec2(width, DOCK_HEIGHT), |ui| {
                    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(Margin::same(4))).show(ui, |ui| app.docks(ui));
                });
                let mut drawn = 0;
                for shape in &shapes {
                    let egui::Shape::Text(t) = shape else { continue };
                    let rect = shape.visual_bounding_rect();
                    if t.galley.text().is_empty() {
                        continue; // a button with only an icon
                    }
                    assert!(!t.galley.elided, "{language:?}, width {width}: {:?} is cut", t.galley.text());
                    assert!(rect.right() <= width - 12.0 && rect.bottom() <= DOCK_HEIGHT - 12.0, "{language:?}, width {width}: {:?} at {rect:?}", t.galley.text());
                    drawn += usize::from([tr!("Iniciar Grabación", "Start Recording"), tr!("Búfer de repetición", "Replay Buffer"), tr!("Captura", "Screenshot")].contains(&t.galley.text()));
                }
                assert_eq!(drawn, 3, "{language:?}, width {width}");
            }
        }
        i18n::set(Language::Spanish);
    }

    /// The cursor with the pointer over `text`, drawn by `draw`.
    fn cursor_over(text: &str, mut draw: impl FnMut(&mut egui::Ui)) -> egui::CursorIcon {
        let ctx = test_context();
        apply_theme(&ctx);
        let screen = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1180.0, 800.0)));
        let mut place = None;
        // The first passes lay it out and say where the text is.
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: screen, ..Default::default() }, &mut draw);
            output.textures_delta.clear(); // No renderer in this test.
            let mut pending: Vec<_> = output.shapes.into_iter().map(|s| s.shape).collect();
            while let Some(shape) = pending.pop() {
                match shape {
                    egui::Shape::Vec(inner) => pending.extend(inner),
                    egui::Shape::Text(t) if t.galley.text() == text => place = Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
                    _ => {}
                }
            }
        }
        let at = place.unwrap_or_else(|| panic!("{text:?} is not drawn"));
        let input = egui::RawInput { screen_rect: screen, events: vec![egui::Event::PointerMoved(at)], ..Default::default() };
        let mut output = ctx.run_ui(input, &mut draw);
        output.textures_delta.clear();
        output.platform_output.cursor_icon
    }

    #[test]
    fn clickable_texts_show_the_pointing_hand() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        app.status = Some(saved("Recording saved: rec.mp4".into(), PathBuf::from("rec.mp4")));
        app.update = Some(Release { version: "10.10.10".into(), installer: None });
        app.cpu.percent = 12.3;
        let mut status_bar = |ui: &mut egui::Ui| {
            egui::Panel::bottom("status").show(ui, |ui| app.status_bar(ui));
        };
        for link in ["New version 10.10.10 available", "Open", "Show in folder"] {
            assert_eq!(cursor_over(link, &mut status_bar), egui::CursorIcon::PointingHand, "{link}");
        }
        // A text that does nothing does not look like a link (it can still be selected).
        assert_eq!(cursor_over("CPU: 12.3%", &mut status_bar), egui::CursorIcon::Text);

        let mut app = test_app();
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::General, capturing: None });
        let frame = eframe::Frame::_new_kittest();
        let cursor = cursor_over("Report a bug", |ui: &mut egui::Ui| app.settings_dialog(ui.ctx(), &frame));
        assert_eq!(cursor, egui::CursorIcon::PointingHand);
        i18n::set(Language::Spanish);
    }

    #[test]
    fn update_dialog_buttons_stay_inside_it_in_every_language() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let installer = crate::update::Installer { url: "https://example.com".into(), sha256: String::new() };
        let error = "Could not download the update: ".to_owned() + &"a long message from Windows ".repeat(8);
        let cases = |l| [(l, None, false), (l, Some(installer.clone()), false), (l, Some(installer.clone()), true)];
        for (language, installer, failed) in Language::ALL.into_iter().flat_map(cases) {
            i18n::set(language);
            let mut app = test_app();
            if failed {
                app.updating = Updating::Failed(error.clone());
            }
            let can_update = installer.is_some() && !failed;
            app.update = Some(Release { version: "10.10.10".into(), installer });
            app.update_dialog = true;
            let ctx = test_context();
            let flat = dialog_shapes(&ctx, |ctx| app.update_dialog(ctx));
            assert_dialog_fits(language, tr!("Nueva versión disponible", "New version available"), &flat);
            let update_now = tr!("Actualizar ahora", "Update now");
            let drawn = flat.iter().any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == update_now));
            assert_eq!(drawn, can_update, "{language:?}: Update now is offered only with an installer, and not after a failure");
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn the_exit_dialog_fits_in_every_language() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for language in Language::ALL {
            i18n::set(language);
            let mut app = test_app();
            app.exit_dialog = true;
            let flat = dialog_shapes(&test_context(), |ctx| app.exit_dialog(ctx));
            assert_dialog_fits(language, tr!("¿Salir mientras se graba?", "Exit while recording?"), &flat);
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn the_diagnostics_dialog_fits_in_every_language() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for language in Language::ALL {
            i18n::set(language);
            for copied in [false, true] {
                let mut app = test_app();
                let text = "a long line about the system ".repeat(12) + &"line\n".repeat(60);
                app.diagnostics = Some(DiagnosticsDialog { text, copied, opened: Instant::now() });
                // The smallest the window gets.
                let flat = drawn(&test_context(), vec2(900.0, 620.0), |ui| app.diagnostics_dialog(ui.ctx()));
                assert_dialog_fits(language, tr!("Diagnóstico", "Diagnostics"), &flat);
                let button = if copied { tr!("Copiado", "Copied") } else { tr!("Copiar", "Copy") };
                let bottom = flat.iter().find_map(|s| match s {
                    egui::Shape::Text(t) if t.galley.text() == button => Some(t.visual_bounding_rect().max.y),
                    _ => None,
                });
                assert!(bottom.is_some_and(|y| y < 610.0), "{language:?}: the button ends at {bottom:?}");
            }
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn report_a_bug_in_settings_shows_the_diagnostics_first() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let (mut app, ctx, frame) = (test_app(), test_context(), eframe::Frame::_new_kittest());
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::General, capturing: None });
        let pass = |app: &mut App, events| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                app.settings_dialog(ui.ctx(), &frame);
                app.diagnostics_dialog(ui.ctx());
            });
            output.textures_delta.clear(); // no renderer
        };
        for _ in 0..3 {
            pass(&mut app, Vec::new());
        }
        let flat = dialog_shapes(&ctx, |ctx| app.settings_dialog(ctx, &frame));
        let link = flat.iter().find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == "Report a bug" => Some(t.visual_bounding_rect().center()),
            _ => None,
        });
        let pos = link.expect("the link");
        for pressed in [true, false] {
            pass(&mut app, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        assert!(app.diagnostics.is_some() && app.settings.is_some(), "over Settings");
        pass(&mut app, Vec::new());
        // Escape closes the one on top, and the next one Settings.
        let escape = || vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        pass(&mut app, escape());
        assert!(app.diagnostics.is_none() && app.settings.is_some(), "only the diagnostics");
        pass(&mut app, Vec::new());
        pass(&mut app, escape());
        assert!(app.settings.is_none());
        i18n::set(Language::Spanish);
    }

    #[test]
    fn copy_takes_the_diagnostics_as_the_user_left_them() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let (mut app, ctx) = (test_app(), test_context());
        app.set_status("Could not start recording: no GPU", None, true);
        app.open_diagnostics(&ctx);
        let dialog = app.diagnostics.as_mut().unwrap();
        assert!(dialog.text.contains("Could not start recording: no GPU"), "{}", dialog.text);
        dialog.text = "what the user left".into();
        let flat = dialog_shapes(&ctx, |ctx| app.diagnostics_dialog(ctx));
        let button = |flat: &[egui::Shape], text: &str| {
            flat.iter().find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect().center()),
                _ => None,
            })
        };
        let at = button(&flat, "Copy").expect("the button");
        let mut copied = Vec::new();
        for pressed in [true, false] {
            let events = vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ];
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| app.diagnostics_dialog(ui.ctx()));
            output.textures_delta.clear(); // no renderer
            copied.extend(output.platform_output.commands);
        }
        assert!(matches!(&copied[..], [egui::OutputCommand::CopyText(text)] if text == "what the user left"), "{copied:?}");
        let flat = dialog_shapes(&ctx, |ctx| app.diagnostics_dialog(ctx));
        assert!(button(&flat, "Copied").is_some(), "it says so");
        // Changed by the user, it is no longer what was copied.
        let press = |app: &mut App, events| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| app.diagnostics_dialog(ui.ctx())).textures_delta.clear(); // no renderer
        };
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let field = button(&flat, "what the user left").expect("the text");
        for pressed in [true, false] {
            press(&mut app, vec![egui::Event::PointerMoved(field), egui::Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        press(&mut app, vec![egui::Event::Text("X".into())]);
        let dialog = app.diagnostics.as_ref().unwrap();
        assert!(dialog.text.contains('X') && !dialog.copied, "{}", dialog.text);
        press(&mut app, vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
        assert!(app.diagnostics.is_none(), "Escape closes it");
        assert!(egui::TextEdit::load_state(&ctx, egui::Id::unique("diagnostics text")).is_none(), "nothing of it stays");
        // Opened again, Ctrl+Z does not bring back what was there before.
        app.open_diagnostics(&ctx);
        app.diagnostics.as_mut().unwrap().text = "the next one".into();
        let flat = dialog_shapes(&ctx, |ctx| app.diagnostics_dialog(ctx));
        let field = button(&flat, "the next one").expect("the text");
        for pressed in [true, false] {
            press(&mut app, vec![egui::Event::PointerMoved(field), egui::Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        press(&mut app, vec![key(egui::Key::Z, egui::Modifiers::COMMAND)]);
        assert_eq!(app.diagnostics.as_ref().unwrap().text, "the next one");
        i18n::set(Language::Spanish);
    }

    #[test]
    fn errors_stay_in_the_diagnostics_once_the_status_bar_shows_something_else() {
        let mut app = test_app();
        app.config.app_audio = Some("Secret.exe".into());
        app.set_status("Sin sonido de Secret.exe: device gone", None, true);
        // The folder was changed while a file was being saved in the one before.
        let before = std::env::temp_dir().join("Secret folder");
        let file = unused_name(&before, "a", "mp4", &app.named);
        app.announce(failed(format!("disk full (it is in '{}')", file.parent().unwrap().display())));
        app.announce(saved("Recording saved: private name.mp4".into(), PathBuf::from("private name.mp4")));
        app.open_diagnostics(&test_context());
        let text = app.diagnostics.unwrap().text;
        assert!(text.contains("Sin sonido de <application>: device gone\n") && text.contains("disk full (it is in '<recordings folder>')\n"), "{text}");
        assert!(!text.contains("private name") && !text.contains("Secret"), "{text}");
    }

    /// A session with nothing to capture: no such window.
    #[cfg(windows)]
    #[test]
    fn the_diagnostics_tell_of_the_last_recording_once_it_has_ended() {
        let (mut app, ctx) = (test_app(), test_context());
        let opts = SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None };
        app.rec = RecState::Active { session: Session::start(opts, None).unwrap(), mixer: None, recording: None, replay: true };
        app.open_diagnostics(&ctx);
        assert!(app.diagnostics.take().unwrap().text.contains("Recording or replay buffer now:\n  Source: none\n  Encoder: none started\n"));
        app.stop_session(&ctx, StopReason::User);
        app.open_diagnostics(&ctx);
        let text = app.diagnostics.take().unwrap().text;
        assert!(text.contains("Last recording or replay buffer, ended at ") && text.contains("  Encoder: none started\n"), "{text}");
        // A recording that cannot be written stops by itself.
        let opts = SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None };
        let session = Session::start(opts, None).unwrap();
        {
            let mut outputs = session.shared.outputs.lock().unwrap();
            outputs.start_file(std::env::current_exe().unwrap().join("rec.mp4"));
            let packet = crate::media::Packet { data: vec![0; 8].into(), time: 0, duration: 333_333, key: true, track: 0 };
            outputs.video(packet, || Ok(crate::fmp4::Format::Video { width: 64, height: 64, avcc: vec![1; 16] }));
        }
        app.rec = RecState::Active { session, mixer: None, recording: Some(Recording), replay: false };
        app.poll(&ctx);
        app.open_diagnostics(&ctx);
        let text = app.diagnostics.take().unwrap().text;
        assert!(text.contains("Last recording or replay buffer, ended by itself at "), "{text}");
    }

    #[cfg(windows)]
    #[test]
    fn closing_the_window_while_recording_asks_first() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        // Closes the window as its button does; returns whether that was called off.
        let close = |app: &mut App| {
            let mut input = egui::RawInput::default();
            input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            let mut output = test_context().run_ui(input, |ui| app.ask_before_exit(ui.ctx()));
            output.textures_delta.clear(); // no renderer
            output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::CancelClose)
        };
        // No such window: a session with nothing to capture.
        let session = |recording| {
            let opts = SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None };
            RecState::Active { session: Session::start(opts, None).unwrap(), mixer: None, recording, replay: true }
        };
        assert!(!close(&mut app) && !app.exit_dialog, "nothing is recorded");
        app.rec = session(None);
        assert!(!close(&mut app) && !app.exit_dialog, "only the replay buffer runs");
        app.rec = session(Some(Recording));
        assert!(close(&mut app) && app.exit_dialog, "a recording is asked about");
        assert!(close(&mut app) && app.exit_dialog, "and again, not taken as a yes");
        app.exit_confirmed = true;
        assert!(!close(&mut app), "Exit was chosen");
        // It stops (a hotkey) with the question still open.
        app.exit_confirmed = false;
        assert!(close(&mut app));
        app.quitting = true; // Exit was picked
        app.rec = RecState::Idle;
        assert!(!close(&mut app) && !app.exit_dialog, "nothing left to ask");
        assert!(!app.quitting, "the close button hides the window in the tray again");
    }

    /// What a dialog draws, once the first passes have sized it.
    fn dialog_shapes(ctx: &egui::Context, mut dialog: impl FnMut(&egui::Context)) -> Vec<egui::Shape> {
        drawn(ctx, vec2(1280.0, 720.0), |ui| dialog(ui.ctx()))
    }

    /// What `draw` draws in a window of `size`, once the first passes have laid it out.
    fn drawn(ctx: &egui::Context, size: Vec2, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<egui::Shape> {
        let mut pending = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
            let mut output = ctx.run_ui(input, &mut draw);
            output.textures_delta.clear(); // no renderer
            pending = output.shapes.into_iter().map(|c| c.shape).collect();
        }
        let mut flat = Vec::new();
        while let Some(shape) = pending.pop() {
            match shape {
                egui::Shape::Vec(inner) => pending.extend(inner),
                shape => flat.push(shape),
            }
        }
        flat
    }

    /// Nothing in the dialog starts left of its title or sticks out of the width it is kept to.
    fn assert_dialog_fits(language: Language, title: &str, shapes: &[egui::Shape]) {
        let title = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == title => Some(t.pos),
                _ => None,
            })
            .expect("dialog title drawn");
        // All but the backdrop and the frame, the shapes around the title.
        for rect in shapes.iter().map(egui::Shape::visual_bounding_rect).filter(|r| r.is_positive() && !r.contains(title)) {
            assert!(rect.min.x >= title.x - 0.5, "{language:?}: something starts at x = {}, left of the title at {}", rect.min.x, title.x);
            let width = rect.max.x - title.x;
            assert!(width <= MAX_DIALOG_WIDTH + 0.5, "{language:?}: the dialog content is {width} wide");
        }
    }

    #[test]
    fn chinese_or_japanese_without_a_font_shows_in_english() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let warning = apply_language(&ctx, Some(Language::Japanese), None, |_| None);
        assert_eq!(i18n::current(), Language::English);
        assert!(warning.is_some_and(|w| w.contains("Japanese")));
        let warning = apply_language(&ctx, Some(Language::German), None, |_| panic!("German needs no extra font"));
        assert_eq!((warning, i18n::current()), (None, Language::German));
        i18n::set(Language::Spanish);
    }

    #[test]
    fn sizes_read_as_the_file_manager_shows_them() {
        assert_eq!(size_text(0), "0.0 MB");
        assert_eq!(size_text(400 << 10), "0.4 MB");
        assert_eq!(size_text(5_557_452), "5.3 MB");
        assert_eq!(size_text(300 << 20), "300 MB");
        assert_eq!(size_text((1 << 30) - (1 << 20)), "1023 MB");
        assert_eq!(size_text(1 << 30), "1.0 GB");
        assert_eq!(size_text(1_288_490_189), "1.2 GB");
        assert_eq!(size_text(85 << 30), "85 GB");
        assert_eq!(size_text(2 << 40), "2.0 TB");
    }

    #[test]
    fn titles_have_a_font_with_or_without_the_systems() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        // Windows always has Segoe UI; Linux and macOS keep the bundled font.
        assert_eq!(crate::platform::sys::ui_fonts().is_some(), cfg!(windows));
        for fonts in [None, crate::platform::sys::ui_fonts()] {
            let system = fonts.is_some();
            let ctx = test_context();
            apply_language(&ctx, Some(Language::Russian), fonts, |_| None);
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            let definitions = ctx.fonts(|f| f.definitions().clone());
            let first = |family: egui::FontFamily| definitions.families[&family][0].clone();
            assert_eq!(first(egui::FontFamily::Proportional) == "ui", system);
            assert_eq!(first(egui::FontFamily::Name(TITLE_FONT.into())) == "ui semibold", system);
            // Every language's own letters are in it (Russian here; Chinese and Japanese add their own font).
            let title = FontId::new(14.0, egui::FontFamily::Name(TITLE_FONT.into()));
            assert!(ctx.fonts_mut(|f| f.has_glyphs(&title, tr!("Ajustes", "Settings"))));
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn the_system_font_draws_chinese_and_japanese() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for language in [Language::Japanese, Language::ChineseSimplified, Language::ChineseTraditional] {
            // Not every machine has one; then the test above covers what happens.
            let Some((font, face)) = crate::platform::sys::cjk_font(language) else { continue };
            // Also with the number of a style, as fontconfig gives with a variable font.
            for index in [face, face | 4 << 16] {
                let ctx = test_context();
                assert_eq!(apply_language(&ctx, Some(language), None, |_| Some((font.clone(), index))), None);
                // Fonts change at the next pass.
                ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
                let font_id = FontId::proportional(14.0);
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&font_id, language.name())), "{language:?}");
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&font_id, tr!("Ajustes", "Settings"))), "{language:?}");
            }
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_recording_cut_short_is_repaired_at_start_up() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tinycorder-recover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cut.mp4");
        // Writing stopped inside the last fragment's data.
        let (mut file, _, _) = crate::mp4::tests::fragmented();
        file.truncate(file.len() - 42);
        std::fs::write(&path, file).unwrap();

        // Repairs it, as the first passes after a start.
        let start = |unfinished: &[PathBuf], tried: bool| {
            let mut app = test_app();
            app.config.unfinished = unfinished.iter().map(|path| Unfinished { path: path.clone(), tried }).collect();
            app.config.save().unwrap();
            app.to_repair = unfinished.iter().cloned().collect();
            app.repair_recordings();
            let on_disk = Config::load().unfinished;
            while app.repairing.is_some() {
                app.repair_recordings();
                thread::sleep(Duration::from_millis(1));
            }
            (app, on_disk)
        };
        let gone = dir.join("gone.mp4");
        let elsewhere = dir.join("unplugged").join("cut.mp4");
        let (app, on_disk) = start(&[path.clone(), gone.clone(), elsewhere.clone()], false);
        // Marked on disk before the repair: a file that crashed it would crash every start.
        assert_eq!(on_disk.iter().map(|u| u.tried).collect::<Vec<_>>(), [true, false, false]);
        let status = app.status.as_ref().expect("a status");
        assert!(status.text.starts_with("Se recuperó la grabación interrumpida"), "status: {}", status.text);
        assert_eq!(status.file.as_deref(), Some(path.as_path()));
        assert!(!crate::mp4::repair(&path).unwrap(), "now a regular MP4");
        // The one on a drive that is not plugged in now is tried again at the next start.
        assert_eq!(app.config.unfinished, [Unfinished { path: elsewhere.clone(), tried: false }]);
        assert_eq!(Config::load().unfinished, app.config.unfinished, "forgotten if Windows shuts down before the exit");

        // The repair did not end last time: once more, and no more if it does not end now either.
        let (app, on_disk) = start(std::slice::from_ref(&elsewhere), true);
        assert_eq!((on_disk, app.config.unfinished.len()), (Vec::new(), 1));
        // A recording that finished (so is regular), or that is gone: nothing to say.
        let (app, _) = start(&[path.clone(), gone], false);
        assert!(app.status.is_none() && app.config.unfinished.iter().all(|u| u.path == elsewhere));
        std::fs::remove_dir_all(&dir).unwrap();
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("tinycorder-test-{}", std::process::id())));
    }

    #[test]
    fn a_repair_with_no_room_for_the_index_is_not_tried_again() {
        use std::io::{Error, ErrorKind};
        let path = std::env::temp_dir().join("rec.mp4");
        assert!(repair_given_up(&ErrorKind::FileTooLarge.into(), &path));
        // Windows says so of a file at FAT32's limit, with the drive far from full.
        if crate::platform::sys::free_space(&std::env::temp_dir()).is_some_and(|free| free > 1 << 30) {
            assert!(repair_given_up(&Error::from(ErrorKind::StorageFull), &path));
        }
        assert!(!repair_given_up(&Error::from(ErrorKind::StorageFull), Path::new("/no such drive/rec.mp4")));
    }

    /// One pass of the settings dialog with `events` as input.
    fn settings_pass(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) {
        let frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.settings_dialog(ui.ctx(), &frame));
        output.textures_delta.clear();
    }

    /// One pass of the Sources dock with `events` as input; the texts drawn, and where.
    fn sources_pass(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
        let input = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| app.sources_dock(ui));
        output.textures_delta.clear();
        let mut texts = Vec::new();
        let mut pending: Vec<egui::Shape> = output.shapes.into_iter().map(|c| c.shape).collect();
        while let Some(shape) = pending.pop() {
            match shape {
                egui::Shape::Vec(inner) => pending.extend(inner),
                egui::Shape::Text(t) => texts.push((t.galley.text().to_owned(), t.visual_bounding_rect().center())),
                _ => {}
            }
        }
        texts
    }

    /// A click of `button` at `at`: pressed in one pass, released in the next.
    fn click(ctx: &egui::Context, app: &mut App, at: egui::Pos2, button: egui::PointerButton) -> Vec<(String, egui::Pos2)> {
        let event = |pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE };
        sources_pass(ctx, app, vec![egui::Event::PointerMoved(at), event(true)]);
        sources_pass(ctx, app, vec![event(false)]);
        sources_pass(ctx, app, Vec::new())
    }

    #[test]
    fn a_source_is_changed_by_right_clicking_it() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.sources = vec![Source { id: SourceId::Monitor(1), label: "Display 1".into() }];
        app.selected = Some(SourceId::Monitor(1));
        app.config.camera = Some(CameraConfig { device: "cam".into(), name: "Cam".into(), place: Place::default(), only: false });
        let ctx = test_context();
        sources_pass(&ctx, &mut app, Vec::new());
        let texts = sources_pass(&ctx, &mut app, Vec::new());
        let find = |texts: &[(String, egui::Pos2)], start: &str| texts.iter().find(|(t, _)| t.starts_with(start)).map(|(_, at)| *at);
        let remove = tr!("Quitar cámara", "Remove Camera");
        assert!(find(&texts, remove).is_none(), "no options before the right click");
        // Right-click the camera's row, then its option.
        let row = find(&texts, tr!("Dispositivo de captura de vídeo", "Video Capture Device")).expect("camera row drawn");
        let texts = click(&ctx, &mut app, row, egui::PointerButton::Secondary);
        let option = find(&texts, remove).expect("the camera's options open on a right click");
        assert!(find(&texts, tr!("Seleccionar región…", "Select Region…")).is_none(), "only the camera's options");
        click(&ctx, &mut app, option, egui::PointerButton::Primary);
        assert!(app.config.camera.is_none(), "the camera was not removed");
        // The screen's row has its own.
        let texts = sources_pass(&ctx, &mut app, Vec::new());
        let row = find(&texts, tr!("Captura de pantalla", "Display Capture")).expect("source row drawn");
        let texts = click(&ctx, &mut app, row, egui::PointerButton::Secondary);
        assert!(find(&texts, tr!("Seleccionar región…", "Select Region…")).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn the_camera_is_recorded_by_itself_until_a_screen_is_chosen() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.sources = vec![Source { id: SourceId::Monitor(1), label: "Display 1".into() }];
        app.selected = Some(SourceId::Monitor(1));
        let region = Region { x: 0, y: 0, width: 100, height: 100 };
        (app.config.region, app.config.stretch_16_9) = (Some(region), true);
        app.config.camera = Some(CameraConfig { device: "cam".into(), name: "Cam".into(), place: Place::default(), only: false });
        app.camera = Some(Camera::start_with(|_, _| Ok(()), true, None));
        let ctx = test_context();
        sources_pass(&ctx, &mut app, Vec::new());
        let find = |texts: &[(String, egui::Pos2)], start: &str| texts.iter().find(|(t, _)| t.starts_with(start)).map(|(_, at)| *at);
        let screen = tr!("Captura de pantalla", "Display Capture");
        let texts = sources_pass(&ctx, &mut app, Vec::new());
        assert!(find(&texts, screen).is_some());
        let row = find(&texts, "Cam").expect("camera row drawn");
        let texts = click(&ctx, &mut app, row, egui::PointerButton::Secondary);
        let option = find(&texts, tr!("Grabar solo la cámara", "Record Only the Camera")).expect("the option is in the camera's menu");
        app.window_gone = Some(WindowGone { until: Instant::now(), next: Instant::now(), known: Default::default(), error: None });
        let texts = click(&ctx, &mut app, option, egui::PointerButton::Primary);
        assert!(app.config.camera_only() && app.has_source());
        assert!(app.window_gone.is_none(), "a closed window is still looked for");
        assert!(find(&texts, screen).is_none(), "the screen is not recorded, but its row shows");
        // Nothing of the screen's applies, and the camera is not drawn over itself.
        assert!(app.config.recorded_region().is_none() && !app.config.stretches() && app.overlay().is_none());
        // What was chosen of the screen is kept for later, also when the camera cannot be captured.
        app.source_lost("no".into());
        assert!(app.selected == Some(SourceId::Monitor(1)) && app.config.region == Some(region));
        // A screen chosen from the + menu is what is recorded from then on, with the camera over it.
        app.select_source(&ctx, SourceId::Monitor(1));
        assert!(!app.config.camera_only() && app.config.camera.is_some());
    }

    #[test]
    fn escape_while_waiting_for_a_hotkey_keeps_the_dialog_open() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: Some(0) });
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let ctx = test_context();
        settings_pass(&ctx, &mut app, Vec::new());
        settings_pass(&ctx, &mut app, vec![escape.clone()]);
        let dialog = app.settings.as_ref().expect("still open");
        assert!(dialog.capturing.is_none(), "the wait for a hotkey ended");
        // Another Escape, with no wait, closes it.
        settings_pass(&ctx, &mut app, vec![escape]);
        assert!(app.settings.is_none());
    }

    #[test]
    fn a_key_alone_is_taken_only_for_push_to_talk() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        // Rows: Start / Stop Recording is the first, push-to-talk the last (6).
        // Each row's hotkey before, and the one wanted after.
        for (lone, row, before, wanted) in [
            (egui::Key::AltRight, 0, Some("Ctrl+Alt+R"), None),
            (egui::Key::ControlLeft, 0, Some("Ctrl+Alt+R"), None),
            (egui::Key::AltRight, 6, None, cfg!(windows).then_some("AltRight")),
            (egui::Key::ControlLeft, 6, None, cfg!(windows).then_some("ControlLeft")),
            (egui::Key::CapsLock, 6, None, cfg!(windows).then_some("CapsLock")),
        ] {
            let key = |pressed| egui::Event::Key { key: lone, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            let mut app = test_app();
            app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: Some(row) });
            settings_pass(&ctx, &mut app, Vec::new());
            settings_pass(&ctx, &mut app, vec![key(true)]);
            settings_pass(&ctx, &mut app, vec![key(false)]);
            let dialog = app.settings.as_ref().unwrap();
            let hotkeys = &dialog.draft.hotkeys;
            let set = if row == 0 { hotkeys.record.as_deref() } else { hotkeys.push_to_talk.as_deref() };
            if wanted.is_some() {
                assert_eq!(set, wanted);
                assert!(dialog.capturing.is_none(), "the wait ended");
            } else {
                assert_eq!(set, before, "a key alone was taken");
                assert_eq!(dialog.capturing, Some(row), "still waiting for a combination");
            }
        }
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn a_hotkey_with_super_is_not_saved_without_that_modifier() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for super_key in [egui::Key::SuperLeft, egui::Key::SuperRight] {
            for held_before in [false, true] {
                for key in [egui::Key::F9, egui::Key::R] {
                    let ctx = test_context();
                    let mut app = test_app();
                    app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: None });
                    let event = |key, pressed, modifiers| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
                    if held_before {
                        settings_pass(&ctx, &mut app, vec![event(super_key, true, egui::Modifiers::NONE)]);
                    }
                    app.settings.as_mut().unwrap().capturing = Some(0);
                    settings_pass(&ctx, &mut app, Vec::new());
                    if !held_before {
                        settings_pass(&ctx, &mut app, vec![event(super_key, true, egui::Modifiers::NONE)]);
                    }
                    // egui's modifier flags on Windows/Linux do not include Super.
                    settings_pass(&ctx, &mut app, vec![event(key, true, egui::Modifiers::CTRL)]);
                    let dialog = app.settings.as_ref().unwrap();
                    assert_eq!(dialog.draft.hotkeys.record.as_deref(), Some("Ctrl+Alt+R"), "{super_key:?}, held before: {held_before}, {key:?}");
                    assert_eq!(dialog.capturing, Some(0));
                    settings_pass(&ctx, &mut app, vec![event(key, false, egui::Modifiers::CTRL), event(super_key, false, egui::Modifiers::CTRL)]);
                    settings_pass(&ctx, &mut app, vec![event(key, true, egui::Modifiers::CTRL)]);
                    let expected = format!("Ctrl+{}", key.name());
                    assert_eq!(app.settings.as_ref().unwrap().draft.hotkeys.record.as_deref(), Some(expected.as_str()));
                    assert!(app.settings.as_ref().unwrap().capturing.is_none());
                }
            }
        }
        // Super and the actual key can be pressed and let go within one window pass.
        let mut wait = KeyWait::default();
        let event = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        assert_eq!(wait.frame(&[event(egui::Key::SuperLeft, true), event(egui::Key::F9, true), event(egui::Key::F9, false), event(egui::Key::SuperLeft, false)], false, false), None);
        assert_eq!(wait.frame(&[event(egui::Key::F9, true)], false, false), Some(Some("F9".into())));
    }

    #[test]
    fn choosing_a_hotkey_does_not_do_what_the_window_does_with_it() {
        use egui::Key::{Equals, Minus, Num0, Q};
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for (key, alt, shift) in [(Q, false, false), (Q, true, false), (Q, false, true), (Minus, false, false), (Equals, false, false), (Num0, true, false)] {
            let ctx = test_context();
            ctx.set_zoom_factor(1.2);
            let mut app = test_app();
            app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: Some(0) });
            settings_pass(&ctx, &mut app, Vec::new());
            // Cmd, on macOS, is the one these go with.
            let mac = cfg!(target_os = "macos");
            let modifiers = egui::Modifiers { ctrl: !mac, command: true, alt, shift, mac_cmd: mac };
            let events = vec![egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }];
            let frame = eframe::Frame::_new_kittest();
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.settings_dialog(ui.ctx(), &frame));
            output.textures_delta.clear();
            let closes = output.viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::Close));
            settings_pass(&ctx, &mut app, Vec::new());
            assert!(!closes && ctx.zoom_factor() == 1.2, "{key:?}, Alt {alt}, Shift {shift}: closes {closes}, zoom {}", ctx.zoom_factor());
            let dialog = app.settings.as_ref().unwrap();
            // Linux takes no hotkey with a sign: the field goes on waiting.
            let taken = hotkeys::format(modifiers, key).is_some();
            assert_eq!((dialog.capturing.is_none(), dialog.draft.hotkeys.record != Config::default().hotkeys.record), (taken, taken), "{key:?}");
        }
    }

    #[test]
    fn a_key_alone_is_one_let_go_with_no_other_pressed_since_the_wait_began() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        use egui::Key::{AltLeft, AltRight, C, ControlLeft, Exclamationmark, Num1, ShiftLeft, T, V};
        let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        // The key on the 1 key, named after the modifiers held.
        let one = |key, pressed| egui::Event::Key { key, physical_key: Some(Num1), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let shift_one = || vec![vec![key(ShiftLeft, true)], vec![one(Exclamationmark, true)], vec![key(ShiftLeft, false)], vec![one(Num1, false)]];
        let ctrl_alone = [vec![key(ControlLeft, true)], vec![key(ControlLeft, false)]];
        // Push-to-talk's hotkey (row 6) waits; each frame's keys, and what is set.
        for (frames, wanted) in [
            // Shift+T is refused: letting go of Shift afterwards does not make Shift alone.
            (vec![vec![key(ShiftLeft, true)], vec![key(T, true), key(T, false)], vec![key(ShiftLeft, false)]], None),
            // AltGr, with Windows' made-up Left Ctrl let go before Right Alt.
            (vec![vec![key(ControlLeft, true), key(AltRight, true)], vec![key(ControlLeft, false)], vec![key(AltRight, false)]], cfg!(windows).then_some("AltRight")),
            // A key held before the wait began, let go during it, then pressed and let go alone.
            (vec![vec![key(ShiftLeft, false)], vec![key(ShiftLeft, true)], vec![key(ShiftLeft, false)]], cfg!(windows).then_some("ShiftLeft")),
            // A refused key let go first, then a key alone.
            (vec![vec![key(T, true)], vec![key(T, false)], vec![key(ControlLeft, true)], vec![key(ControlLeft, false)]], cfg!(windows).then_some("ControlLeft")),
            // The window left with Alt down (Alt+Tab): the made-up release that comes with leaving
            // is not Alt alone; a key alone once back is.
            (vec![vec![key(AltLeft, true)], vec![key(AltLeft, false), egui::Event::WindowFocused(false)], vec![egui::Event::WindowFocused(true), key(ControlLeft, true)], vec![key(ControlLeft, false)]], cfg!(windows).then_some("ControlLeft")),
            // Ctrl+C, which egui turns into Copy, with Ctrl let go first.
            (vec![vec![key(ControlLeft, true)], vec![egui::Event::Copy], vec![key(ControlLeft, false)], vec![key(C, false)]], None),
            // Ctrl+V with nothing to paste: egui tells only the V let go.
            (vec![vec![key(ControlLeft, true)], vec![key(V, false)], vec![key(ControlLeft, false)]], None),
            // The same with Ctrl let go just before V, in one frame; then Shift alone is taken.
            (vec![vec![key(ControlLeft, true)], vec![key(ControlLeft, false), key(V, false)], vec![key(ShiftLeft, true)], vec![key(ShiftLeft, false)]], cfg!(windows).then_some("ShiftLeft")),
            // Ctrl alone, then T pressed and let go, all in one frame: Ctrl alone.
            (vec![vec![key(ControlLeft, true)], vec![key(ControlLeft, false), key(T, true), key(T, false)]], cfg!(windows).then_some("ControlLeft")),
            // Shift+1 with Shift let go first, so the key goes down as "!" and up as "1", twice
            // (egui then still thinks "!" is held), and then a key alone.
            (
                [shift_one(), shift_one(), ctrl_alone.to_vec()].concat(),
                cfg!(windows).then_some("ControlLeft"),
            ),
        ] {
            let ctx = test_context();
            let mut app = test_app();
            app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: Some(6) });
            settings_pass(&ctx, &mut app, Vec::new());
            for events in frames {
                settings_pass(&ctx, &mut app, events);
            }
            let dialog = app.settings.as_ref().unwrap();
            assert_eq!(dialog.draft.hotkeys.push_to_talk.as_deref(), wanted);
            assert_eq!(dialog.capturing, if wanted.is_some() { None } else { Some(6) });
        }
        // Shift pressed before the wait began, held until it repeats, then let go: not taken.
        let ctx = test_context();
        let mut app = test_app();
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: None });
        settings_pass(&ctx, &mut app, vec![key(ShiftLeft, true)]);
        app.settings.as_mut().unwrap().capturing = Some(6);
        settings_pass(&ctx, &mut app, vec![key(ShiftLeft, true)]);
        settings_pass(&ctx, &mut app, vec![key(ShiftLeft, false)]);
        let dialog = app.settings.as_ref().unwrap();
        assert_eq!((dialog.draft.hotkeys.push_to_talk.as_deref(), dialog.capturing), (None, Some(6)));
        // Pressed again during the wait and let go alone: taken.
        settings_pass(&ctx, &mut app, vec![key(ShiftLeft, true)]);
        settings_pass(&ctx, &mut app, vec![key(ShiftLeft, false)]);
        assert_eq!(app.settings.as_ref().unwrap().draft.hotkeys.push_to_talk.as_deref(), cfg!(windows).then_some("ShiftLeft"));
    }

    #[test]
    fn clearing_a_waiting_hotkey_cancels_key_capture() {
        // The names column, and so where the × is, follows the language other tests change.
        let _settings = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = test_context();
        let mut app = test_app();
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: Some(0) });
        let frame = eframe::Frame::_new_kittest();
        let mut clear_pos = None;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.settings_dialog(ui.ctx(), &frame));
            output.textures_delta.clear();
            let mut shapes: Vec<egui::Shape> = output.shapes.into_iter().map(|c: egui::epaint::ClippedShape| c.shape).collect();
            while let Some(shape) = shapes.pop() {
                match shape {
                    egui::Shape::Vec(inner) => shapes.extend(inner),
                    egui::Shape::Text(t) if t.galley.text() == "×" => {
                        let pos = t.pos + t.galley.rect.center().to_vec2();
                        if clear_pos.is_none_or(|current: egui::Pos2| pos.y < current.y) {
                            clear_pos = Some(pos);
                        }
                    }
                    _ => {}
                }
            }
        }
        let pos = clear_pos.expect("clear button visible");
        settings_pass(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
            ],
        );
        let dialog = app.settings.as_ref().unwrap();
        assert_eq!(dialog.draft.hotkeys.record, None);
        assert_eq!(dialog.capturing, None);
        assert!(ctx.data(|d| d.get_temp::<KeyWait>(egui::Id::unique(KEYS_WAITED_ON))).is_none());
    }

    #[test]
    fn the_preview_keeps_one_size_and_is_drawn_pixel_for_pixel() {
        // The capture's picture for a width asked (`preview_pixels`, `preview_due`).
        let picture = |(w, h): (u32, u32), asked: usize| {
            let (w, h) = (w as usize, h as usize);
            let pw = asked.clamp(64.min(w), w);
            [pw, (h * pw / w).max(1)]
        };
        for source in [(1920, 1080), (2560, 1440), (1366, 768), (1280, 1024)] {
            for ppp in [1.0, 1.25, 1.5] {
                for height in (300..700).step_by(7) {
                    // 490 points high in a 1168 point wide area went back and forth before.
                    for width in [1168.0, height as f32 * 1.2] {
                        let rect = Rect::from_min_size(pos2(4.0, 60.0), vec2(width, height as f32));
                        let (_, first) = preview_canvas(rect, ppp, Some(source), None);
                        let shown = picture(source, first);
                        let (canvas, again) = preview_canvas(rect, ppp, Some(source), Some(shown));
                        assert_eq!(again, first, "{source:?} at {ppp} in {width}x{height}");
                        assert!(rect.expand(0.01).contains_rect(canvas), "{source:?} at {ppp} in {width}x{height}: {canvas:?}");
                        if shown[0] == first {
                            // Pixel for pixel, on whole pixels.
                            let px = canvas.size() * ppp;
                            assert!((px.x - shown[0] as f32).abs() < 0.01 && (px.y - shown[1] as f32).abs() < 0.01, "{px:?} for {shown:?}");
                            let min = canvas.min * ppp;
                            assert!((min.x - min.x.round()).abs() < 0.01 && (min.y - min.y.round()).abs() < 0.01, "{min:?}");
                        }
                    }
                }
            }
        }
        // A source smaller than the preview: scaled up to fill it.
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1168.0, 490.0));
        let (canvas, asked) = preview_canvas(rect, 1.0, Some((640, 360)), Some([640, 360]));
        assert_eq!((asked, canvas.height()), (871, 490.0));
    }

    #[test]
    fn both_combinations_of_an_action_are_registered_once_each() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut hotkeys = Hotkeys::default();
        hotkeys.second.record = Some("F9".into());
        hotkeys.push_to_talk = Some("F10".into());
        hotkeys.second.push_to_talk = Some("ControlLeft".into());
        // Given twice by hand: registered for the first action only.
        hotkeys.second.pause = Some("Ctrl+Alt+R".into());
        let (bindings, actions) = hotkey_bindings(&hotkeys);
        let seen: Vec<(&str, &str, &str)> = bindings.iter().map(|b| (b.id, b.description.as_str(), b.text.as_str())).collect();
        assert_eq!(
            seen,
            [
                ("record", "Start / Stop Recording", "Ctrl+Alt+R"),
                ("record-2", "Start / Stop Recording (2)", "F9"),
                ("pause", "Pause / Resume Recording", "Ctrl+Alt+P"),
                ("push-to-talk", "Push-to-Talk", "F10"),
                ("push-to-talk-2", "Push-to-Talk (2)", "ControlLeft"),
            ]
        );
        assert!(matches!(actions[..], [Action::ToggleRecording, Action::ToggleRecording, Action::TogglePause, Action::Talk(0, _), Action::Talk(1, _)]));
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_second_combination_is_added_and_moves_up_when_the_first_is_cleared() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let ctx = test_context();
        let mut app = test_app();
        // + was clicked on the first row: its second combination waits for a key (row 7).
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::Hotkeys, capturing: Some(7) });
        settings_pass(&ctx, &mut app, Vec::new());
        settings_pass(&ctx, &mut app, vec![key(egui::Key::F9, true)]);
        let dialog = app.settings.as_ref().unwrap();
        assert_eq!((dialog.draft.hotkeys.record.as_deref(), dialog.draft.hotkeys.second.record.as_deref()), (Some("Ctrl+Alt+R"), Some("F9")));
        assert_eq!(dialog.capturing, None);
        // Pause's first combination given to Start / Stop's second: taken from Pause.
        app.settings.as_mut().unwrap().capturing = Some(7);
        settings_pass(&ctx, &mut app, Vec::new());
        let ctrl_alt = egui::Modifiers { alt: true, ctrl: true, ..Default::default() };
        settings_pass(&ctx, &mut app, vec![egui::Event::Key { key: egui::Key::P, physical_key: None, pressed: true, repeat: false, modifiers: ctrl_alt }]);
        let hotkeys = &app.settings.as_ref().unwrap().draft.hotkeys;
        assert_eq!((hotkeys.second.record.as_deref(), hotkeys.pause.as_deref()), (Some("Ctrl+Alt+P"), None));
        // The first cleared: the second moves up (not on Linux, see `SECONDS_MOVE_UP`).
        app.settings.as_mut().unwrap().draft.hotkeys.record = None;
        settings_pass(&ctx, &mut app, Vec::new());
        let hotkeys = &app.settings.as_ref().unwrap().draft.hotkeys;
        let wanted = if SECONDS_MOVE_UP { (Some("Ctrl+Alt+P"), None) } else { (None, Some("Ctrl+Alt+P")) };
        assert_eq!((hotkeys.record.as_deref(), hotkeys.second.record.as_deref()), wanted);
        // Adding one, then Escape: nothing changes.
        app.settings.as_mut().unwrap().capturing = Some(13);
        settings_pass(&ctx, &mut app, Vec::new());
        settings_pass(&ctx, &mut app, vec![key(egui::Key::Escape, true)]);
        let dialog = app.settings.as_ref().unwrap();
        assert_eq!((dialog.capturing, dialog.draft.hotkeys.second.push_to_talk.as_deref()), (None, None));
    }

    #[test]
    fn a_hotkey_set_for_one_action_is_taken_from_another() {
        // F9 was just set for the first action, and the second had it.
        let (mut a, mut b, mut c) = (Some("F9".to_owned()), Some("F9".to_owned()), None);
        take_from_others(&mut [&mut a, &mut b, &mut c], 0);
        assert_eq!((a.as_deref(), b, c), (Some("F9"), None, None));
    }

    #[test]
    fn the_tray_does_not_start_a_session_while_settings_is_open() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.settings = Some(SettingsDialog { draft: Config::default(), page: SettingsPage::General, capturing: None });
        app.tray_commands.lock().unwrap().push(TrayCommand::ToggleRecording);
        app.poll(&test_context());
        let status = app.status.as_ref().expect("a status");
        assert!(status.text.contains("ajustes"), "status: {}", status.text);
        assert!(matches!(app.rec, RecState::Idle));
    }

    #[test]
    fn a_missing_tray_keeps_the_minimized_window_on_the_taskbar() {
        let ctx = test_context();
        let mut app = test_app();
        app.config.minimize_to_tray = true;
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().minimized = Some(true);
        let mut output = ctx.run_ui(input, |ui| app.poll(ui.ctx()));
        output.textures_delta.clear(); // No renderer in this test.
        assert!(!app.hidden, "without a tray icon, minimizing must keep the taskbar button");
    }

    #[test]
    fn turning_off_minimize_to_tray_restores_a_hidden_taskbar_button() {
        let ctx = test_context();
        let mut app = test_app();
        app.config.minimize_to_tray = false;
        app.hidden = true;
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().minimized = Some(true);
        let mut output = ctx.run_ui(input, |ui| app.poll(ui.ctx()));
        output.textures_delta.clear(); // No renderer in this test.
        assert!(!app.hidden, "the taskbar button stays hidden after the option is turned off");
    }

    #[test]
    fn the_close_button_hides_the_window_only_when_close_to_tray_is_on() {
        assert_eq!(closes_to_tray(true, true, false, false), cfg!(windows), "on with a tray icon: the close button hides it");
        assert!(!closes_to_tray(false, true, false, false), "off: the close button quits");
        assert!(!closes_to_tray(true, false, false, false), "no tray icon to come back from: it quits");
        assert!(!closes_to_tray(true, true, true, false), "File › Exit, the tray's Exit and an update quit");
        assert!(!closes_to_tray(true, true, false, true), "Exit in the exit dialog quits");
    }

    #[cfg(windows)]
    #[test]
    fn closing_with_close_to_tray_and_no_tray_icon_still_asks_while_recording() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.config.close_to_tray = true;
        app.rec = RecState::Active {
            session: Session::start(SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None }, None).unwrap(),
            mixer: None,
            recording: Some(Recording),
            replay: true,
        };
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        let mut output = test_context().run_ui(input, |ui| app.ask_before_exit(ui.ctx()));
        output.textures_delta.clear(); // no renderer
        assert!(output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::CancelClose));
        assert!(app.exit_dialog, "without a tray icon the window must still ask before quitting");
        assert!(!app.closed_to_tray);
    }

    #[test]
    fn outputs_named_in_the_same_second_get_different_names() {
        let dir = std::env::temp_dir().join(format!("tinycorder-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = |n: &str| dir.join(n);
        let named = Mutex::default();
        assert_eq!(unused_name(&dir, "Replay 1", "mp4", &named), name("Replay 1.mp4"));
        // The first is still being written in the background: its name is taken anyway.
        assert_eq!(unused_name(&dir, "Replay 1", "mp4", &named), name("Replay 1 (2).mp4"));
        // Files from another run.
        std::fs::write(name("Replay 1.mp4"), b"").unwrap();
        std::fs::write(name("Replay 1 (2).mp4"), b"").unwrap();
        assert_eq!(unused_name(&dir, "Replay 1", "mp4", &Mutex::default()), name("Replay 1 (3).mp4"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_typed_recording_path_must_be_absolute() {
        let previous = Config::default().output_dir;
        assert_eq!(typed_output_dir(PathBuf::new(), &previous), previous);
        assert_eq!(typed_output_dir(PathBuf::from("Videos"), &previous), previous);
        let typed = std::env::temp_dir().join("recordings");
        assert_eq!(typed_output_dir(typed.clone(), &previous), typed);
        let spaced = PathBuf::from(format!("{} ", typed.display()));
        assert_eq!(typed_output_dir(spaced.clone(), &previous), if cfg!(windows) { typed } else { spaced });
    }

    #[test]
    fn the_free_space_is_asked_for_without_waiting() {
        let mut disk = DiskMeter::default();
        let dir = std::env::temp_dir();
        let started = Instant::now();
        disk.update(Some(&dir));
        while disk.free.is_none() && started.elapsed() < Duration::from_secs(10) {
            assert!(disk.asked.is_some(), "one question at a time");
            thread::sleep(Duration::from_millis(5));
            disk.update(Some(&dir));
        }
        assert!(disk.free.is_some());
        // Not asked again for five seconds, and forgotten once nothing is recorded.
        disk.update(Some(&dir));
        assert!(disk.asked.is_none());
        disk.update(None);
        assert!(disk.free.is_none() && disk.checked.is_none());
        // A drive that does not answer: the window goes on, with the last figure.
        let (_never, answer) = mpsc::channel();
        let mut disk = DiskMeter { checked: None, free: Some(7), asked: Some(answer) };
        disk.update(Some(&dir));
        assert_eq!((disk.free, disk.checked), (Some(7), None));
    }

    #[test]
    fn a_recordings_folder_that_cannot_be_opened_is_said() {
        let file = std::env::temp_dir().join(format!("tinycorder-not-a-folder-{}", std::process::id()));
        std::fs::write(&file, "").unwrap();
        let (mut app, ctx) = (test_app(), test_context());
        app.config.output_dir = file.join("Videos");
        app.show_recordings(&ctx);
        assert!(app.status.is_none(), "the window does not wait for the answer");
        let started = Instant::now();
        while app.status.is_none() && started.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(5));
            app.poll(&ctx);
        }
        std::fs::remove_file(&file).unwrap();
        assert!(app.status.is_some_and(|s| s.error));
    }

    #[test]
    fn the_microphone_is_turned_on_from_the_mixer() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        for language in Language::ALL {
            i18n::set(language);
            let ctx = test_context();
            let off = tr!("Desactivado", "Off");
            let texts = |app: &mut App, width: f32| {
                let shapes = dialog_shapes(&ctx, |ctx| {
                    egui::Area::new(egui::Id::unique("mixer")).fixed_pos(egui::Pos2::ZERO).show(ctx, |ui| {
                        ui.set_width(width);
                        app.mixer_channels(ui);
                    });
                });
                let texts = shapes.iter().filter_map(|s| match s {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), s.visual_bounding_rect())),
                    _ => None,
                });
                texts.collect::<Vec<_>>()
            };
            let mut app = test_app();
            // The dock's width in the smallest window (900 points), less its margins.
            let drawn = texts(&mut app, 370.0);
            let rect = |text: &str| drawn.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("{language:?}: {text} not drawn")).1;
            // Its name, "Off" and the switch, in the row's last 36 points.
            assert!(rect(microphone()).max.x < rect(off).min.x && rect(off).max.x < 370.0 - SWITCH.x, "{language:?}: the texts overlap");
            // On, it is a channel like the others, with the volume in dB instead.
            app.mic = Some(Input::idle(InputKind::Microphone));
            let drawn = texts(&mut app, 370.0);
            assert!(!drawn.iter().any(|(t, _)| t == off), "{language:?}: still said to be off");
            assert!(drawn.iter().any(|(t, _)| t == microphone()) && drawn.iter().any(|(t, _)| t == "0.0 dB"), "{language:?}: no channel");
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn three_channels_fit_in_the_mixer_without_scrolling() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = test_app();
        app.config.app_audio = Some("game.exe".into());
        (app.system, app.mic, app.app_audio) = (Some(Input::idle(InputKind::System)), Some(Input::idle(InputKind::Microphone)), Some(Input::idle(InputKind::Application(1))));
        let ctx = test_context();
        apply_theme(&ctx);
        apply_language(&ctx, None, crate::platform::sys::ui_fonts(), crate::platform::sys::cjk_font);
        let mut height = 0.0;
        drawn(&ctx, vec2(1180.0, DOCK_HEIGHT), |ui| {
            egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(Margin::same(4))).show(ui, |ui| {
                dock(ui, "Mixer", ui.available_size(), &mut app, |_, _| (), |app, ui| {
                    let room = ui.available_height();
                    app.mixer_channels(ui);
                    height = ui.min_rect().height() - room;
                });
            });
        });
        i18n::set(Language::Spanish);
        assert!(height <= 0.5, "{height} points too tall");
    }

    #[test]
    fn mute_silences_regardless_of_volume() {
        assert_eq!(channel_gain(1.0, true), 0.0);
        assert_eq!(channel_gain(0.5, true), 0.0);
    }

    #[test]
    fn no_preview_pictures_for_a_window_that_is_not_shown() {
        let just = Duration::from_millis(200);
        assert!(!preview_hidden(Some(true), just));
        assert!(!preview_hidden(None, just), "Wayland: drawn recently, so shown");
        assert!(preview_hidden(Some(false), just), "minimized");
        assert!(preview_hidden(None, Duration::from_secs(4)), "Wayland: no frames asked for");
        assert!(!preview_hidden(None, Duration::from_millis(1500)), "an idle window draws once a second");
    }

    #[test]
    fn a_silent_idle_window_repaints_rarely() {
        let fast = Duration::from_millis(66);
        let ms = Duration::from_millis;
        assert_eq!(repaint_interval(None, &[0.0, 0.0, 0.0]), Duration::from_secs(1));
        assert_eq!(repaint_interval(None, &[0.0, 0.2, 0.0]), fast, "a meter is moving");
        assert_eq!(repaint_interval(None, &[0.002, 0.0, 0.0]), fast, "a meter is still falling");
        // The recording timer: just after its next whole second.
        assert_eq!(repaint_interval(Some(ms(5_250)), &[0.0; 3]), ms(770));
        assert_eq!(repaint_interval(Some(ms(5_000)), &[0.0; 3]), ms(1_020));
        assert_eq!(repaint_interval(Some(ms(4_995)), &[0.0; 3]), ms(25), "the recording a little behind");
        assert_eq!(repaint_interval(Some(ms(5_250)), &[0.2, 0.0, 0.0]), fast, "a meter moves while recording");
    }

    #[test]
    fn the_window_asks_for_textures_at_most_4096_wide() {
        use eframe::App as _;
        let ctx = test_context();
        let mut app = test_app();
        for (card, asked) in [(Some(16384), 4096), (Some(2048), 2048), (None, 4096)] {
            let mut input = egui::RawInput { max_texture_side: card, ..Default::default() };
            app.raw_input_hook(&ctx, &mut input);
            assert_eq!(input.max_texture_side, Some(asked), "{card:?}");
        }
    }

    #[test]
    fn meters_out_of_sight_stay_at_silence() {
        let ctx = test_context();
        let mut app = test_app();
        app.mic = Some(Input::idle(InputKind::Microphone));
        app.mic.as_ref().unwrap().shared.deliver(vec![0.5; 960]);
        let pass = |app: &mut App| {
            ctx.run_ui(egui::RawInput::default(), |ui| app.mixer_channels(ui)).textures_delta.clear();
            app.meters[1]
        };
        app.meters_shown = false;
        assert_eq!(pass(&mut app), 0.0, "hidden or covered: no sound shown, so no 15 fps drawing");
        app.meters_shown = true;
        assert!(pass(&mut app) > METER_FLOOR, "in sight: the sound shows");
    }

    #[test]
    fn desktop_audio_leaves_out_the_application_captured_on_its_own() {
        assert_eq!(system_kind(Some(InputKind::Application(42)), None), InputKind::SystemExcept(42));
        assert_eq!(system_kind(None, None), InputKind::System, "no application captured");
        assert_eq!(system_kind(Some(InputKind::Application(42)), Some("speakers")), InputKind::System, "a chosen output device");
    }

    #[test]
    fn the_volume_slider_moves_only_when_dragged_by_its_handle() {
        let ctx = test_context();
        let mut time = 0.0;
        let mut volume = 1.0;
        // One frame with these events; returns where the slider is.
        let mut frame = |events: Vec<egui::Event>, volume: &mut f32| {
            time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 100.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut rect = Rect::NOTHING;
            let mut output = ctx.run_ui(input, |ui| {
                volume_slider(ui, "Microphone", volume, false, 200.0);
                rect = ui.min_rect();
            });
            output.textures_delta.clear(); // no renderer
            // Where the handle is drawn.
            let handle = output.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Circle(circle) => Some(circle.center.x),
                _ => None,
            });
            (rect, handle.unwrap_or(f32::NAN))
        };
        fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
        }
        fn click(frame: &mut impl FnMut(Vec<egui::Event>, &mut f32) -> (Rect, f32), pos: egui::Pos2, volume: &mut f32) {
            frame(vec![egui::Event::PointerMoved(pos)], volume);
            frame(vec![button(pos, true)], volume);
            frame(vec![button(pos, false)], volume);
        }

        let (rect, at_100) = frame(vec![], &mut volume);
        assert!((at_100 - rect.center().x).abs() < 0.5, "100 % is drawn in the middle");
        // A click on the rail beside the handle changes nothing, not even for a frame while held.
        let beside = pos2(rect.left() + rect.width() * 0.85, rect.center().y);
        frame(vec![egui::Event::PointerMoved(beside)], &mut volume);
        for (events, when) in [(vec![button(beside, true)], "pressed"), (vec![], "held"), (vec![button(beside, false)], "released")] {
            let (_, drawn) = frame(events, &mut volume);
            assert_eq!(volume, 1.0, "{when} beside the handle");
            assert_eq!(drawn, at_100, "{when} beside the handle, the handle is drawn where it was");
        }

        // Taken a little right of its center and dragged 50 points: it moves 50 points, no jump.
        let handle = rect.center() + vec2(3.0, 0.0);
        frame(vec![egui::Event::PointerMoved(handle)], &mut volume);
        frame(vec![button(handle, true)], &mut volume);
        frame(vec![egui::Event::PointerMoved(handle + vec2(20.0, 0.0))], &mut volume);
        frame(vec![egui::Event::PointerMoved(handle + vec2(50.0, 0.0))], &mut volume);
        frame(vec![button(handle + vec2(50.0, 0.0), false)], &mut volume);
        let track = rect.width() - 2.0 * VOLUME_HANDLE_RADIUS;
        let dragged = 1.0 + 50.0 / track * MAX_VOLUME;
        assert!((volume - dragged).abs() < 0.01, "dragged to {volume}, expected {dragged}");

        // Pressed beside the handle and dragged: nothing either.
        let start = pos2(rect.left() + rect.width() * 0.1, rect.center().y);
        frame(vec![egui::Event::PointerMoved(start)], &mut volume);
        frame(vec![button(start, true)], &mut volume);
        frame(vec![egui::Event::PointerMoved(start + vec2(40.0, 0.0))], &mut volume);
        frame(vec![button(start + vec2(40.0, 0.0), false)], &mut volume);
        assert!((volume - dragged).abs() < 0.01, "a drag from beside the handle moved it to {volume}");

        // A double click anywhere on it goes back to 100 %.
        click(&mut frame, start, &mut volume);
        click(&mut frame, start, &mut volume);
        assert_eq!(volume, 1.0, "a double click goes back to 100 %");

        // Reached with Tab, the right arrow steps it up.
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let right = key(egui::Key::ArrowRight);
        frame(vec![key(egui::Key::Tab)], &mut volume);
        frame(vec![right.clone()], &mut volume);
        frame(vec![right], &mut volume);
        assert!((volume - 1.1).abs() < 1e-4, "two steps up: {volume}");
        let left = key(egui::Key::ArrowLeft);
        frame(vec![left.clone()], &mut volume);
        frame(vec![left], &mut volume);
        assert_eq!(volume, 1.0, "two steps down again: exactly 100 %");
    }

    /// What a screen reader is told of what `draw` draws once it is laid out: each part, its name
    /// and the rest.
    fn read_out(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<(egui::accesskit::NodeId, String, egui::accesskit::Node)> {
        ctx.enable_accesskit();
        for _ in 0..3 {
            read_pass(ctx, vec![], &mut draw);
        }
        read_pass(ctx, vec![], &mut draw)
    }

    /// The same for one pass, which `events` come in.
    fn read_pass(ctx: &egui::Context, events: Vec<egui::Event>, draw: impl FnMut(&mut egui::Ui)) -> Vec<(egui::accesskit::NodeId, String, egui::accesskit::Node)> {
        let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1180.0, 800.0)));
        let mut output = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, draw);
        output.textures_delta.clear(); // no renderer
        let nodes = output.platform_output.accesskit_update.expect("a tree").nodes;
        let own = |node: &egui::accesskit::Node| node.label().or(node.value().filter(|_| node.role() == egui::Role::Label)).unwrap_or_default().to_owned();
        let name = |node: &egui::accesskit::Node| match node.labelled_by() {
            [] => own(node),
            by => nodes.iter().filter(|(id, _)| by.contains(id)).map(|(_, node)| own(node)).collect(),
        };
        nodes.iter().map(|(id, node)| (*id, name(node), node.clone())).collect()
    }

    /// The whole window as a screen reader is told of it.
    fn read_window(ctx: &egui::Context, app: &mut App) -> Vec<(egui::accesskit::NodeId, String, egui::accesskit::Node)> {
        let mut frame = eframe::Frame::_new_kittest();
        read_out(ctx, |ui| eframe::App::ui(app, ui, &mut frame))
    }

    /// What a screen reader asks of the control `name`, among those it `read`.
    fn request(
        read: &[(egui::accesskit::NodeId, String, egui::accesskit::Node)],
        action: egui::accesskit::Action,
        name: &str,
        data: Option<egui::accesskit::ActionData>,
    ) -> egui::Event {
        let target_node = read.iter().find(|(_, n, node)| n == name && node.role() != egui::Role::Label).expect(name).0;
        egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest { action, target_tree: egui::accesskit::TreeId::ROOT, target_node, data })
    }

    /// The window in the pass that gets `requests`, handed over as eframe does.
    fn ask_window(ctx: &egui::Context, app: &mut App, requests: Vec<egui::Event>) -> Vec<(egui::accesskit::NodeId, String, egui::accesskit::Node)> {
        let mut input = egui::RawInput { events: requests, ..Default::default() };
        eframe::App::raw_input_hook(app, ctx, &mut input);
        let mut frame = eframe::Frame::_new_kittest();
        read_pass(ctx, input.events, |ui| eframe::App::ui(app, ui, &mut frame))
    }

    fn settings_on(page: SettingsPage) -> Option<SettingsDialog> {
        Some(SettingsDialog { draft: Config::default(), page, capturing: None })
    }

    #[test]
    fn a_screen_reader_has_a_name_for_every_control() {
        use egui::accesskit::{Action, Live};
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut read = Vec::new();
        for page in [None, Some(SettingsPage::General), Some(SettingsPage::Recording), Some(SettingsPage::Audio), Some(SettingsPage::Hotkeys)] {
            let mut app = test_app();
            app.system = Some(Input::idle(InputKind::System));
            app.mic = Some(Input::idle(InputKind::Microphone));
            app.kept_replay = Some(KeptReplay { outputs: Arc::default(), saved: Arc::default() });
            app.status = Some(saved("Recording saved: rec.mp4".into(), PathBuf::from("rec.mp4")));
            app.settings = page.and_then(settings_on);
            if let Some(dialog) = &mut app.settings {
                dialog.draft.hotkeys.second.record = Some("F9".into());
                dialog.capturing = Some(3);
            }
            for (_, name, node) in read_window(&test_context(), &mut app) {
                if node.supports_action(Action::Focus) || node.supports_action(Action::Click) {
                    assert!(!name.trim().is_empty() && node.role() != egui::Role::Unknown, "{:?}: {node:?}", app.settings.as_ref().map(|s| s.page as u8));
                }
                assert!(node.description().is_none_or(|hint| hint != name), "said twice: {name:?}");
                read.push((name, node));
            }
        }
        let find = |role: egui::Role, name: &str| {
            let found = read.iter().find(|(n, node)| node.role() == role && n == name);
            &found.unwrap_or_else(|| panic!("no {role:?} {name:?} in {:?}", read.iter().map(|(n, node)| (node.role(), n)).collect::<Vec<_>>())).1
        };
        // Which of the two channels, which setting and which hotkey, not only what is drawn on them.
        assert_eq!(find(egui::Role::Slider, "Microphone").value(), Some("100 %"));
        assert_eq!(find(egui::Role::Button, "Mute: Desktop Audio").description(), None);
        find(egui::Role::Button, "Save Replay");
        assert_eq!(find(egui::Role::ComboBox, "Resolution").value(), Some("Native"));
        assert_eq!(find(egui::Role::ComboBox, "Preview FPS").description(), Some("More FPS use more CPU. The recording does not change."));
        find(egui::Role::SpinButton, "Maximum Replay Time");
        find(egui::Role::Button, "Start / Stop Recording: Ctrl+Alt+R");
        find(egui::Role::Button, "Clear: Start / Stop Recording: Ctrl+Alt+R");
        find(egui::Role::Button, "Clear: Start / Stop Recording: F9");
        find(egui::Role::Button, "Save Replay: Press a combination…");
        find(egui::Role::Link, "Show in folder");
        assert_eq!(find(egui::Role::Label, "Recording saved: rec.mp4").live(), Some(Live::Polite));
        i18n::set(Language::Spanish);
    }

    #[cfg(windows)]
    #[test]
    fn a_screen_reader_is_not_told_the_time_with_the_stop_button() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        // No such window: a session with nothing to capture.
        let opts = SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None };
        app.rec = RecState::Active { session: Session::start(opts, None).unwrap(), mixer: None, recording: Some(Recording), replay: false };
        let read = read_window(&test_context(), &mut app);
        for (name, hint) in [("Stop Recording", "(Ctrl+Alt+R)"), ("Pause Recording", "(Ctrl+Alt+P)")] {
            let button = read.iter().find(|(_, n, node)| n == name && node.role() == egui::Role::Button);
            assert_eq!(button.unwrap_or_else(|| panic!("no {name}")).2.description(), Some(hint));
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_status_is_announced_once_whatever_appears_beside_it() {
        use egui::accesskit::Live;
        let file = || saved("Screenshot saved: shot.png".into(), PathBuf::from("shot.png"));
        for status in [file(), Status { file: None, error: true, ..file() }] {
            let mut app = test_app();
            app.status = Some(status);
            let ctx = test_context();
            let live = |app: &mut App| {
                let read = read_out(&ctx, |ui| app.status_bar(ui));
                let live: Vec<_> = read.into_iter().filter(|(_, _, node)| node.live() == Some(Live::Polite)).map(|(id, name, _)| (id, name)).collect();
                assert!(matches!(&live[..], [(_, name)] if name == "Screenshot saved: shot.png"), "{live:?}");
                live
            };
            let before = live(&mut app);
            app.update = Some(update::Release { version: "99.0.0".into(), installer: None });
            assert_eq!(live(&mut app), before, "as new, it is said again");
        }
    }

    #[test]
    fn a_dialog_takes_the_focus_only_when_it_is_read_aloud() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        for (first, title) in [("Hotkeys", "Settings"), ("Close", "New version available"), ("Close", "Diagnostics"), ("Keep Recording", "Exit while recording?")] {
            let mut app = test_app();
            match first {
                "Hotkeys" => app.settings = settings_on(SettingsPage::Hotkeys),
                "Close" if title == "Diagnostics" => app.open_diagnostics(&test_context()),
                "Close" => (app.update, app.update_dialog) = (Some(update::Release { version: "99.0.0".into(), installer: None }), true),
                _ => app.exit_dialog = true,
            }
            let ctx = test_context();
            let read = read_window(&ctx, &mut app);
            let focused = ctx.memory(|m| m.focused()).expect("a focus").accesskit_id();
            assert!(read.iter().any(|(id, name, _)| *id == focused && name == first), "{first}");
            assert!(read.iter().any(|(_, name, node)| node.role() == egui::Role::Dialog && name == title), "{title}");

            let ctx = test_context();
            let mut frame = eframe::Frame::_new_kittest();
            drawn(&ctx, vec2(1180.0, 800.0), |ui| eframe::App::ui(&mut app, ui, &mut frame));
            assert_eq!(ctx.memory(|m| m.focused()), None, "{first}");
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_screen_reader_cannot_use_what_is_behind_a_dialog() {
        use egui::accesskit::{Action, ActionData};
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        app.system = Some(Input::idle(InputKind::System));
        let ctx = test_context();
        let read = read_window(&ctx, &mut app);
        let behind = [
            request(&read, Action::Click, "Mute: Desktop Audio", None),
            request(&read, Action::SetValue, "Desktop Audio", Some(ActionData::NumericValue(50.0))),
        ];
        for (settings, expected) in [(settings_on(SettingsPage::General), (false, 1.0)), (None, (true, 0.5))] {
            app.settings = settings;
            read_window(&ctx, &mut app);
            ask_window(&ctx, &mut app, behind.to_vec());
            assert_eq!((app.config.system_muted, app.config.system_volume), expected);
        }
        // What is in the dialog can be used.
        app.settings = settings_on(SettingsPage::General);
        let read = read_window(&ctx, &mut app);
        ask_window(&ctx, &mut app, vec![request(&read, Action::Click, "Recording", None)]);
        assert!(app.settings.as_ref().unwrap().page == SettingsPage::Recording);
        i18n::set(Language::Spanish);
    }

    #[cfg(windows)]
    #[test]
    fn a_screen_reader_cannot_change_a_setting_locked_while_recording() {
        use egui::accesskit::{Action, ActionData};
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        app.settings = settings_on(SettingsPage::Recording);
        let ctx = test_context();
        let opts = SessionOptions { source: SourceId::Window(0), fps: 30, cursor: false, preview_fps: 5, record: None };
        let recording = RecState::Active { session: Session::start(opts, None).unwrap(), mixer: None, recording: Some(Recording), replay: false };
        for (rec, expected) in [(recording, Config::default().replay_seconds), (RecState::Idle, 60)] {
            app.rec = rec;
            let read = read_window(&ctx, &mut app);
            ask_window(&ctx, &mut app, vec![request(&read, Action::SetValue, "Maximum Replay Time", Some(ActionData::NumericValue(60.0)))]);
            assert_eq!(app.settings.as_ref().unwrap().draft.replay_seconds, expected);
        }
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_screen_reader_is_told_that_an_update_downloads() {
        use egui::accesskit::Live;
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        let installer = Some(update::Installer { url: String::new(), sha256: String::new() });
        (app.update, app.update_dialog) = (Some(update::Release { version: "99.0.0".into(), installer }), true);
        let ctx = test_context();
        read_window(&ctx, &mut app);
        // The button that had the focus is disabled now.
        app.updating = Updating::Downloading(std::sync::mpsc::channel().1);
        let read = read_window(&ctx, &mut app);
        let button = &read.iter().find(|(_, name, _)| name == "Downloading…").expect("the button").2;
        assert_eq!(button.live(), Some(Live::Polite));
        i18n::set(Language::Spanish);
    }

    #[test]
    fn cancelling_a_hotkey_leaves_a_screen_reader_on_it() {
        use egui::accesskit::Action;
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        app.settings = settings_on(SettingsPage::Hotkeys);
        let ctx = test_context();
        let read = read_window(&ctx, &mut app);
        ask_window(&ctx, &mut app, vec![request(&read, Action::Click, "Start / Stop Recording: Ctrl+Alt+R", None)]);
        read_window(&ctx, &mut app);
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        ask_window(&ctx, &mut app, vec![escape]);
        let read = read_window(&ctx, &mut app);
        assert_eq!(app.settings.as_ref().unwrap().capturing, None);
        let focused = ctx.memory(|m| m.focused()).expect("a focus").accesskit_id();
        assert!(read.iter().any(|(id, name, _)| *id == focused && name == "Start / Stop Recording: Ctrl+Alt+R"));
        i18n::set(Language::Spanish);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_screen_reader_says_a_window_to_add_once() {
        use egui::accesskit::Action;
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        let ctx = test_context();
        let mut read = read_window(&ctx, &mut app);
        for menu in ["+  Add Source", "Window Capture"] {
            ask_window(&ctx, &mut app, vec![request(&read, Action::Click, menu, None)]);
            // Opening the menu lists the windows there are.
            app.sources = vec![Source { id: SourceId::Window(1), label: "Notes".into() }];
            read = read_window(&ctx, &mut app);
        }
        let window = &read.iter().find(|(_, name, _)| name == "Notes").expect("the window").2;
        assert_eq!(window.description(), None);
        i18n::set(Language::Spanish);
    }

    #[test]
    fn asking_for_another_hotkey_leaves_a_screen_reader_on_it() {
        use egui::accesskit::Action;
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        i18n::set(Language::English);
        let mut app = test_app();
        app.settings = settings_on(SettingsPage::Hotkeys);
        let ctx = test_context();
        let read = read_window(&ctx, &mut app);
        // Pressed by the screen reader, with the focus still on the page's button.
        let read = ask_window(&ctx, &mut app, vec![request(&read, Action::Click, "Add another combination: Start / Stop Recording", None)]);
        assert_eq!(app.settings.as_ref().unwrap().capturing, Some(HOTKEY_ACTIONS));
        let focused = ctx.memory(|m| m.focused()).expect("a focus").accesskit_id();
        assert!(read.iter().any(|(id, name, _)| *id == focused && name == "Start / Stop Recording: Press a combination…"));
        i18n::set(Language::Spanish);
    }

    #[test]
    fn a_screen_reader_steps_and_sets_the_volume() {
        use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
        let ctx = test_context();
        let (mut volume, mut id): (f32, Option<egui::Id>) = (1.0, None);
        let mut ask = |request: Option<(Action, Option<ActionData>)>| {
            let events = request.zip(id).map(|((action, data), id)| {
                egui::Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: id.accesskit_id(), data })
            });
            ctx.enable_accesskit();
            let read = read_pass(&ctx, events.into_iter().collect(), |ui| {
                id = Some(ui.next_auto_id());
                volume_slider(ui, "Microphone", &mut volume, false, 200.0);
            });
            let slider = read.into_iter().find(|(_, name, _)| name == "Microphone").expect("the slider").2;
            assert_eq!(slider.numeric_value(), Some(f64::from(volume * 100.0).round()));
            assert!(slider.supports_action(Action::SetValue) && !slider.supports_action(Action::Click));
            assert_eq!((slider.supports_action(Action::Decrement), slider.supports_action(Action::Increment)), (volume > 0.0, volume < MAX_VOLUME));
            (volume, slider.value().unwrap_or_default().to_owned())
        };
        assert_eq!(ask(None), (1.0, "100 %".to_owned()));
        assert_eq!(ask(Some((Action::Increment, None))).1, "105 %");
        assert_eq!(ask(Some((Action::Decrement, None))), (1.0, "100 %".to_owned()));
        assert_eq!(ask(Some((Action::SetValue, Some(ActionData::NumericValue(50.0))))), (0.5, "50 %".to_owned()));
        assert_eq!(ask(Some((Action::SetValue, Some(ActionData::NumericValue(900.0))))).0, MAX_VOLUME);
        assert_eq!(ask(Some((Action::SetValue, Some(ActionData::NumericValue(f64::NAN))))).0, MAX_VOLUME);
        // Typed: Windows has a way to set it as text too.
        for (text, expected) in [("50", 0.5), ("75 %", 0.75), ("loud", 0.75), ("NaN", 0.75), ("0", 0.0)] {
            assert_eq!(ask(Some((Action::SetValue, Some(ActionData::Value(text.into()))))).0, expected, "{text}");
        }
    }

    #[test]
    fn volume_uses_a_squared_curve() {
        assert_eq!(channel_gain(1.0, false), 1.0);
        assert_eq!(channel_gain(0.5, false), 0.25);
        assert_eq!(channel_gain(0.0, false), 0.0);
        // The slider's end boosts a quiet source by 12 dB.
        assert!((20.0 * channel_gain(MAX_VOLUME, false).log10() - 12.04).abs() < 0.01);
    }

    #[test]
    fn a_saved_screenshot_says_whether_it_was_copied() {
        let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        let said = |copied| screenshot_saved(PathBuf::from("a.png"), copied);
        for (copied, text) in [
            (None, "Captura guardada: a.png"),
            (Some(Ok(())), "Captura copiada y guardada: a.png"),
            (Some(Err("ocupado".into())), "Captura no copiada (ocupado), guardada: a.png"),
        ] {
            let status = said(copied);
            // Saved in any case: the link to the file stays.
            assert_eq!((status.text.as_str(), status.file.is_some(), status.error), (text, true, false));
        }
    }

    #[test]
    fn files_are_named_after_the_local_time() {
        assert_eq!(time_stamp([2026, 1, 2, 3, 4, 5]), "2026-01-02 03-04-05");
        assert_eq!(time_stamp([2026, 12, 31, 23, 59, 59]), "2026-12-31 23-59-59");
        let [year, month, day, hour, minute, second] = crate::platform::sys::local_time();
        assert!(year >= 2026, "{year}");
        assert!((1..=12).contains(&month) && (1..=31).contains(&day), "{month}-{day}");
        assert!(hour < 24 && minute < 60 && second <= 60, "{hour}:{minute}:{second}");
    }

    #[test]
    fn a_chosen_device_that_is_not_connected_stays_chosen() {
        let mut app = test_app();
        app.config.mic_device = Some("usb-mic".into());
        app.refresh_devices();
        assert_eq!(app.config.mic_device.as_deref(), Some("usb-mic"), "the choice was forgotten");
        assert_eq!(app.channel(InputKind::Microphone).1, None, "the default microphone is used meanwhile");
        // Plugged in again.
        app.mic_devices.push(Device { id: "usb-mic".into(), name: "USB".into() });
        assert_eq!(app.channel(InputKind::Microphone).1.as_deref(), Some("usb-mic"));
    }

    #[test]
    fn the_webcam_is_pasted_on_a_screenshot_of_any_size() {
        let frame = CameraFrame { width: 4, height: 3, bgra: [10, 20, 30, 255].repeat(12) };
        // A window 1 pixel wide or high crashed Tinycorder on the screenshot.
        for (width, height) in [(1, 1), (1, 500), (500, 1), (2, 2), (640, 360)] {
            let mut rgba = vec![0; width as usize * height as usize * 4];
            paste_camera(&mut rgba, width, height, &frame, Place::default());
            assert!(rgba.chunks(4).any(|p| p == [30, 20, 10, 255]), "{width}x{height}: no webcam");
        }
    }
}
