//! What a bug report needs: the link to a new one on GitHub, with the version, how Tinycorder was
//! installed and the system already filled in, and the diagnostics of *Help › Diagnostics…*.
//! Nothing is sent or saved: the browser shows the form, the dialog shows the diagnostics, and the
//! user decides what to share.

use std::collections::VecDeque;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::app::clock;
use crate::config::{Config, Quality, Resolution};

/// The most errors kept for the diagnostics: the last ones.
const MOST_ERRORS: usize = 20;

/// The errors shown since Tinycorder started, in memory only. A status bar message is gone with
/// the next one, before anybody has copied it.
pub struct Errors {
    started: Instant,
    seen: VecDeque<SeenError>,
}

struct SeenError {
    /// How long Tinycorder had been open.
    at: Duration,
    text: String,
    /// How many times in a row, and when the last one was.
    times: u32,
    last: Duration,
}

impl Default for Errors {
    fn default() -> Self {
        Self { started: Instant::now(), seen: VecDeque::new() }
    }
}

impl Errors {
    /// How long Tinycorder has been open.
    pub fn open_for(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn add(&mut self, text: String) {
        self.add_at(self.open_for(), text);
    }

    fn add_at(&mut self, at: Duration, text: String) {
        if let Some(last) = self.seen.back_mut().filter(|last| last.text == text) {
            (last.times, last.last) = (last.times + 1, at);
            return;
        }
        if self.seen.len() == MOST_ERRORS {
            self.seen.pop_front();
        }
        self.seen.push_back(SeenError { at, text, times: 1, last: at });
    }
}

/// How a recording or the replay buffer went.
pub struct SessionReport {
    /// What was captured, as in `Facts`.
    pub source: &'static str,
    /// Its frame, stretched if it is, and the one encoded, once the encoder started.
    pub sizes: Option<((u32, u32), (u32, u32))>,
    pub fps: u32,
    /// The encoder's name, the frames it was given and those skipped, if one started.
    pub encoder: Option<(String, u64, u64)>,
    /// Pictures the system gave: few on a still screen.
    pub captured: u64,
    /// How long Tinycorder had been open when it ended; `None` while it runs.
    pub ended: Option<Duration>,
    /// It ended without the user stopping it.
    pub by_itself: bool,
}

/// What the diagnostics are made from, besides the system.
pub struct Facts<'a> {
    pub config: &'a Config,
    /// What is captured and how big, without its name: a window's title can be private.
    pub source: &'static str,
    pub source_size: Option<(u32, u32)>,
    /// The graphics card and driver that draw the window.
    pub renderer: Option<&'a str>,
    /// Pixels per point of the screen Tinycorder's window is on.
    pub scale: Option<f32>,
    /// The recording or replay buffer that runs, or else the last one.
    pub session: Option<&'a SessionReport>,
    pub errors: &'a Errors,
}

/// The text of *Help › Diagnostics…*, in English whatever the language, as it is for the bug report;
/// only the errors are as they were shown.
pub fn diagnostics(facts: &Facts) -> String {
    let system = crate::platform::sys::system_name();
    #[cfg(windows)]
    let drivers = crate::platform::sys::graphics_drivers();
    #[cfg(not(windows))]
    let drivers = Vec::new();
    text(facts, &system, &drivers)
}

fn text(facts: &Facts, system: &str, drivers: &[String]) -> String {
    let c = facts.config;
    let on = |on: bool| if on { "on" } else { "off" };
    let heard = |on: bool, muted: bool| if on && muted { "muted" } else if on { "on" } else { "off" };
    let size = |(w, h): (u32, u32)| format!("{w}x{h}");
    let mut out = String::new();
    let mut line = |text: String| {
        let _ = writeln!(out, "{text}");
    };
    line(format!("Tinycorder {}, {}", env!("CARGO_PKG_VERSION"), install()));
    line(format!("System: {system}"));
    if !drivers.is_empty() {
        line(format!("Graphics drivers: {}", drivers.join(", ")));
    }
    if let Some(renderer) = facts.renderer {
        line(format!("Window drawn by: {renderer}"));
    }
    if let Some(scale) = facts.scale {
        line(format!("Scaling of the window's display: {:.0} %", scale * 100.0));
    }

    line(String::new());
    line("Settings now:".to_owned());
    line(match facts.source_size {
        Some(s) => format!("  Source: {}, {}", facts.source, size(s)),
        None => format!("  Source: {}, size not known", facts.source),
    });
    line(format!(
        "  Recording: {}, {} FPS, quality {}, region {}, stretch to 16:9 {}, cursor {}",
        resolution(c.resolution),
        c.fps,
        quality(c.quality),
        c.recorded_region().map_or("off".to_owned(), |r| size((r.width, r.height))),
        // Where it applies: not to a region, nor on macOS.
        on(c.stretches() && c.recorded_region().is_none() && !cfg!(target_os = "macos")),
        on(c.cursor)
    ));
    line(format!("  Preview: {}, {} FPS", on(c.preview), c.preview_fps));
    line(format!(
        "  Audio: desktop {}, microphone {}, application {}, noise suppression {}, separate tracks {}",
        heard(c.system_audio, c.system_muted),
        heard(c.mic, c.mic_muted),
        heard(c.app_audio.is_some(), c.app_muted),
        on(c.mic_denoise),
        on(c.separate_audio_tracks)
    ));
    line(format!("  Camera: {}", if c.camera_only() { "by itself" } else { on(c.camera.is_some()) }));

    line(String::new());
    match facts.session {
        Some(s) => {
            line(match s.ended {
                Some(at) => format!("Last recording or replay buffer, ended {}at {}:", if s.by_itself { "by itself " } else { "" }, clock(at)),
                None => "Recording or replay buffer now:".to_owned(),
            });
            line(format!("  Source: {}", s.source));
            if let Some((input, output)) = s.sizes {
                line(format!("  Frame: {} recorded as {}, {} FPS", size(input), size(output), s.fps));
            }
            line(match &s.encoder {
                Some((name, ..)) => format!("  Encoder: {name}"),
                None => "  Encoder: none started".to_owned(),
            });
            line(format!("  Pictures from the system: {}", s.captured));
            if let Some((_, encoded, dropped)) = s.encoder {
                let percent = dropped as f64 * 100.0 / (encoded + dropped).max(1) as f64;
                line(format!("  Frames: {encoded} to the encoder, {dropped} dropped ({percent:.1} %)"));
            }
        }
        None => line("Nothing recorded since Tinycorder started.".to_owned()),
    }

    line(String::new());
    let open = clock(facts.errors.open_for());
    if facts.errors.seen.is_empty() {
        line(format!("No errors in the {open} Tinycorder has been open."));
    } else {
        line(format!("Errors in the {open} Tinycorder has been open:"));
        for e in &facts.errors.seen {
            let times = if e.times > 1 { format!(" ({} times, the last at {})", e.times, clock(e.last)) } else { String::new() };
            line(format!("  {} {}{times}", clock(e.at), e.text));
        }
    }
    out
}

/// As Settings names it in English.
fn quality(quality: Quality) -> &'static str {
    match quality {
        Quality::Smaller => "Low",
        Quality::Low => "Standard",
        Quality::LowMedium => "Good",
        Quality::Medium => "High",
        Quality::MediumHigh => "Very High",
        Quality::High => "Indistinguishable",
    }
}

/// As Settings names it in English.
fn resolution(resolution: Resolution) -> &'static str {
    match resolution {
        Resolution::Native => "Native",
        Resolution::P1440 => "1440p",
        Resolution::P1080 => "1080p",
        Resolution::P720 => "720p",
    }
}

/// `text`, an error, without what it can tell about the user: the recordings' folder, the home
/// folder (its name is often the user's) and the program whose sound is recorded. `files` are the
/// ones named this run: the folder may have been changed while one was being saved.
pub fn without_names<'a>(text: &str, config: &'a Config, files: impl Iterator<Item = &'a Path>) -> String {
    let mut folders: Vec<PathBuf> = Vec::new();
    for folder in std::iter::once(config.output_dir.as_path()).chain(files.filter_map(Path::parent)) {
        if folders.iter().any(|known| known == folder) {
            continue;
        }
        // In the Flatpak the user, and so an error, knows the folder by another path with the same
        // last name. Looked up only for an error that has it, as the desktop can take a while.
        if folder.file_name().is_some_and(|name| text.contains(&*name.to_string_lossy())) {
            folders.push(crate::platform::sys::display_path(folder));
        }
        folders.push(folder.to_owned());
    }
    // One inside another goes first, or its own name would stay.
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.as_os_str().len()));
    replace_names(text, &folders, dirs::home_dir().as_deref(), config.app_audio.as_deref())
}

fn replace_names(text: &str, recordings: &[PathBuf], home: Option<&Path>, app: Option<&str>) -> String {
    let mut text = text.to_owned();
    // The recordings' folder first, as it is usually inside the home folder.
    for (path, instead) in recordings.iter().map(|path| (path.as_path(), "<recordings folder>")).chain(home.map(|home| (home, "~"))) {
        // Not "/" or ".", which are in every path.
        if path.is_absolute() && path.parent().is_some() {
            text = replace_name(&text, &shown(path), instead);
        }
    }
    match app {
        Some(app) => replace_name(&text, app, "<application>"),
        None => text,
    }
}

fn shown(path: &Path) -> String {
    let path = path.display().to_string();
    path.trim_end_matches(['/', '\\']).to_owned()
}

/// `text` with `instead` where `name` is a whole name, not part of a longer one. Upper and
/// lower case are the same, as they are in Windows' paths.
fn replace_name(text: &str, name: &str, instead: &str) -> String {
    if name.is_empty() {
        return text.to_owned();
    }
    // Only ASCII letters change, so every position is the same in both.
    let (low, name) = (text.to_ascii_lowercase(), name.to_ascii_lowercase());
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (at, _) in low.match_indices(&name) {
        let end = at + name.len();
        let longer = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
        if low[..at].ends_with(longer) || low[end..].starts_with(longer) {
            continue;
        }
        out.push_str(&text[done..at]);
        out.push_str(instead);
        done = end;
    }
    out + &text[done..]
}

/// The bug report form, filled in for this copy. Made only when the link is clicked.
pub fn bug_report_url() -> String {
    issue_url(env!("CARGO_PKG_VERSION"), install(), &crate::platform::sys::system_name())
}

/// How this copy was installed, as the form's list names it.
fn install() -> &'static str {
    if cfg!(windows) {
        if crate::update::installed() { "Windows installer (MSI)" } else { "Windows portable zip" }
    } else if cfg!(target_os = "linux") && std::path::Path::new("/.flatpak-info").exists() {
        "Linux Flatpak"
    } else {
        "Built from source"
    }
}

fn issue_url(version: &str, install: &str, system: &str) -> String {
    format!(
        "https://github.com/25Dark25/Tinycorder/issues/new?template=bug_report.yml&version={}&install={}&system={}",
        encode(version),
        encode(install),
        encode(system)
    )
}

/// `text` as a URL query value: anything but letters, digits and `-._~` as %XX of its UTF-8 bytes.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{CameraConfig, Place};

    #[test]
    fn the_link_fills_in_the_forms_fields() {
        let url = issue_url("0.9.11", "Windows installer (MSI)", "Windows 11 24H2 (build 26100), Intel UHD + NVIDIA RTX 4060");
        assert_eq!(
            url,
            "https://github.com/25Dark25/Tinycorder/issues/new?template=bug_report.yml&version=0.9.11\
             &install=Windows%20installer%20%28MSI%29\
             &system=Windows%2011%2024H2%20%28build%2026100%29%2C%20Intel%20UHD%20%2B%20NVIDIA%20RTX%204060"
        );
        // A system name in another script: each UTF-8 byte.
        assert_eq!(encode("Ubuntu 24.04 – Ä&="), "Ubuntu%2024.04%20%E2%80%93%20%C3%84%26%3D");
    }

    #[test]
    fn the_form_has_the_fields_and_names_every_install_kind() {
        let form = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/.github/ISSUE_TEMPLATE/bug_report.yml")).unwrap();
        // GitHub fills only text fields from the link, not a list to choose from.
        for field in ["version", "install", "system"] {
            let at = form.find(&format!("id: {field}")).unwrap_or_else(|| panic!("{field}"));
            assert!(form[..at].trim_end().ends_with("- type: input"), "{field} is not a text field");
        }
        let names = form.lines().find(|line| line.trim_start().starts_with("description: \"One of:")).unwrap();
        for kind in ["Windows installer (MSI)", "Windows portable zip", "Linux Flatpak", "Built from source"] {
            assert!(names.contains(kind), "{kind}");
        }
        assert!(names.contains(install()));
    }

    fn facts<'a>(config: &'a Config, errors: &'a Errors) -> Facts<'a> {
        Facts { config, source: "display", source_size: Some((2880, 1800)), renderer: None, scale: None, session: None, errors }
    }

    #[test]
    fn the_diagnostics_have_what_a_report_is_asked_for() {
        let mut config = Config::default();
        (config.resolution, config.mic, config.mic_muted) = (Resolution::P1080, true, true);
        let mut errors = Errors::default();
        errors.add_at(Duration::from_secs(65), "the graphics driver cannot convert the video (0x80004005)".into());
        let session = SessionReport {
            source: "window",
            ended: Some(Duration::from_secs(3661)),
            sizes: Some(((2880, 1800), (1728, 1080))),
            fps: 60,
            encoder: Some(("Intel® Quick Sync Video H.264 Encoder MFT".into(), 990, 10)),
            captured: 700,
            by_itself: true,
        };
        let facts = Facts { renderer: Some("Intel Iris Xe, OpenGL 4.6"), scale: Some(1.75), session: Some(&session), ..facts(&config, &errors) };
        let text = text(&facts, "Windows 11 26H2 (build 26300), Intel Iris Xe", &["Intel Iris Xe 30.0.101.1298".into()]);
        for line in [
            concat!("Tinycorder ", env!("CARGO_PKG_VERSION"), ", "),
            "System: Windows 11 26H2 (build 26300), Intel Iris Xe\n",
            "Graphics drivers: Intel Iris Xe 30.0.101.1298\n",
            "Window drawn by: Intel Iris Xe, OpenGL 4.6\n",
            "Scaling of the window's display: 175 %\n",
            "Settings now:\n  Source: display, 2880x1800\n  Recording: 1080p, 60 FPS, quality High, region off, stretch to 16:9 off, cursor on\n",
            "  Audio: desktop on, microphone muted, application off,",
            "Last recording or replay buffer, ended by itself at 01:01:01:\n  Source: window\n",
            "  Frame: 2880x1800 recorded as 1728x1080, 60 FPS\n",
            "  Encoder: Intel® Quick Sync Video H.264 Encoder MFT\n",
            "  Frames: 990 to the encoder, 10 dropped (1.0 %)\n",
            "  00:01:05 the graphics driver cannot convert the video (0x80004005)\n",
        ] {
            assert!(text.contains(line), "{line:?} is not in\n{text}");
        }
    }

    #[test]
    fn the_diagnostics_name_no_device_window_program_or_folder() {
        let mut config = Config::default();
        config.output_dir = "/secret/folder".into();
        config.app_audio = Some("secret.exe".into());
        config.system_device = Some("secret speakers".into());
        config.mic_device = Some("secret microphone".into());
        config.source_label = Some("secret window".into());
        config.camera = Some(CameraConfig { device: "secret id".into(), name: "secret camera".into(), place: Place::default(), only: false });
        let text = text(&facts(&config, &Errors::default()), "Windows 11", &[]);
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("application on"), "{text}");
        assert!(text.contains("Nothing recorded since Tinycorder started."), "{text}");
        assert!(text.contains("No errors in the "), "{text}");
    }

    #[test]
    fn a_session_whose_encoder_never_started_says_so() {
        let session = SessionReport { source: "display", sizes: None, fps: 60, encoder: None, captured: 0, ended: None, by_itself: false };
        let (config, errors) = (Config::default(), Errors::default());
        let text = text(&Facts { session: Some(&session), ..facts(&config, &errors) }, "Windows 11", &[]);
        assert!(text.contains("Recording or replay buffer now:\n  Source: display\n  Encoder: none started\n  Pictures from the system: 0\n"), "{text}");
    }

    #[test]
    fn repeated_errors_are_counted_and_only_the_last_ones_kept() {
        let mut errors = Errors::default();
        for at in [1, 2, 3] {
            errors.add_at(Duration::from_secs(at), "disk full".into());
        }
        assert_eq!((errors.seen.len(), errors.seen[0].times), (1, 3));
        let config = Config::default();
        assert!(text(&facts(&config, &errors), "Windows 11", &[]).contains("  00:00:01 disk full (3 times, the last at 00:00:03)\n"));
        for n in 0..MOST_ERRORS {
            errors.add(format!("error {n}"));
        }
        assert_eq!(errors.seen.len(), MOST_ERRORS);
        assert_eq!(errors.seen[0].text, "error 0", "the oldest one goes");
    }

    #[test]
    fn errors_lose_the_folders_and_the_program_in_them() {
        let (home, videos, host) = if cfg!(windows) {
            (r"C:\Users\ana", r"C:\Users\ana\Videos\Work", r"D:\Clients\Work")
        } else {
            ("/home/ana", "/home/ana/Videos/Work", "/run/media/ana/Clients/Work")
        };
        let folders = [videos.into(), host.into()];
        let clean = |text: &str| replace_names(text, &folders, Some(home.as_ref()), Some("Code.exe"));
        assert_eq!(clean(&format!("cannot write '{videos}'")), "cannot write '<recordings folder>'");
        assert_eq!(clean(&format!("cannot write {}: disk full", videos.to_ascii_uppercase())), "cannot write <recordings folder>: disk full");
        assert_eq!(clean(&format!("disk full (it is in '{host}')")), "disk full (it is in '<recordings folder>')", "as the Flatpak's user knows it");
        // Another folder whose name starts the same is inside the home folder all the same.
        assert_eq!(clean(&format!("{videos}-2")), format!("~{}-2", &videos[home.len()..]));
        assert_eq!(clean(&format!("{home}bel")), format!("{home}bel"), "somebody else's");
        assert_eq!(clean("No sound from Code.exe: gone"), "No sound from <application>: gone");
        assert_eq!(clean("Encode.exe and Code.exe2"), "Encode.exe and Code.exe2", "parts of other names");
        assert_eq!(clean("Ä 録画 (0x80004005)"), "Ä 録画 (0x80004005)");
        // A folder that is in every path is left.
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        assert_eq!(replace_names(videos, &[root.into()], Some(root.as_ref()), None), videos);
    }

    #[test]
    fn errors_lose_the_folder_a_file_was_saved_in_before_it_was_changed() {
        let (before, now) = if cfg!(windows) { (r"D:\Clients\Acme", r"D:\Clients") } else { ("/srv/clients/acme", "/srv/clients") };
        let mut config = Config::default();
        config.output_dir = now.into();
        let files = [Path::new(before).join("a.mp4"), Path::new(before).join("b.mp4")];
        let clean = |text: &str| without_names(text, &config, files.iter().map(PathBuf::as_path));
        assert_eq!(clean(&format!("disk full (it is in '{before}')")), "disk full (it is in '<recordings folder>')");
        assert_eq!(clean(&format!("cannot write '{now}'")), "cannot write '<recordings folder>'");
    }

    #[test]
    fn settings_are_named_as_in_the_english_interface() {
        let _language = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set(crate::i18n::Language::English);
        for q in Quality::ALL {
            assert_eq!(quality(q), q.label());
        }
        for r in Resolution::ALL {
            assert_eq!(resolution(r), r.label());
        }
        crate::i18n::set(crate::i18n::Language::Spanish);
    }
}
