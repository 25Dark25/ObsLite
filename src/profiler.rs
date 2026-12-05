use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::platform::sys;

static ENABLED: AtomicBool = AtomicBool::new(false);
static STATS: Mutex<BTreeMap<&'static str, Stat>> = Mutex::new(BTreeMap::new());

const TICKS_PER_SEC: f64 = 1e7;

#[derive(Clone, Copy, Default)]
struct Stat {
    calls: u64,
    total: Duration,
    max: Duration,
}

impl Stat {
    fn add(&mut self, other: &Stat) {
        self.calls += other.calls;
        self.total += other.total;
        self.max = self.max.max(other.max);
    }
}

#[must_use]
pub struct Scope {
    name: &'static str,
    start: Instant,
}

pub fn scope(name: &'static str) -> Option<Scope> {
    ENABLED.load(Ordering::Relaxed).then(|| Scope { name, start: Instant::now() })
}

impl Drop for Scope {
    fn drop(&mut self) {
        let took = self.start.elapsed();
        let mut stats = STATS.lock().unwrap_or_else(PoisonError::into_inner);
        let stat = stats.entry(self.name).or_default();
        stat.calls += 1;
        stat.total += took;
        stat.max = stat.max.max(took);
    }
}

fn take() -> BTreeMap<&'static str, Stat> {
    std::mem::take(&mut *STATS.lock().unwrap_or_else(PoisonError::into_inner))
}

#[derive(Default)]
struct Interval {
    wall: Duration,
    spans: BTreeMap<&'static str, Stat>,
    process: u64,
    threads: HashMap<String, u64>,
    gpu: HashMap<String, u64>,
    repaints: HashMap<String, u64>,
}

#[derive(Default)]
struct Counters {
    process: Option<u64>,
    threads: HashMap<u32, u64>,
    gpu: HashMap<String, u64>,
}

struct SpanRow {
    name: &'static str,
    core_percent: f64,
    calls_per_sec: f64,
    avg_ms: f64,
    max_ms: f64,
    max_ever_ms: f64,
    total_s: f64,
}

pub struct View {
    pub open: bool,
    window_secs: usize,
    since: Option<Instant>,
    last: Counters,
    gpu: Option<sys::GpuCounters>,
    intervals: VecDeque<Interval>,
    totals: BTreeMap<&'static str, Stat>,
    thread_totals: HashMap<String, u64>,
    process_percent: f64,
    ram: Option<u64>,
    gpu_memory: Vec<(String, u64)>,
    spans: Vec<SpanRow>,
    threads: Vec<(String, f64, f64)>,
    engines: Vec<(String, f64)>,
    pending_repaints: HashMap<String, u64>,
    repaints: Vec<(String, f64)>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            open: false,
            window_secs: 5,
            since: None,
            last: Counters::default(),
            gpu: None,
            intervals: VecDeque::new(),
            totals: BTreeMap::new(),
            thread_totals: HashMap::new(),
            process_percent: 0.0,
            ram: None,
            gpu_memory: Vec::new(),
            spans: Vec::new(),
            threads: Vec::new(),
            engines: Vec::new(),
            pending_repaints: HashMap::new(),
            repaints: Vec::new(),
        }
    }
}

fn delta<K: Clone + Eq + std::hash::Hash>(now: &[(K, u64)], before: &HashMap<K, u64>) -> Vec<(K, u64)> {
    now.iter().filter_map(|(key, value)| before.get(key).map(|b| (key.clone(), value.saturating_sub(*b)))).collect()
}

impl View {
    fn reset(&mut self) {
        take();
        self.since = Some(Instant::now());
        self.last = Counters::default();
        self.intervals.clear();
        self.totals.clear();
        self.thread_totals.clear();
        self.spans.clear();
        self.threads.clear();
        self.engines.clear();
        self.pending_repaints.clear();
        self.repaints.clear();
        self.read_counters();
    }

    fn read_counters(&mut self) -> Interval {
        let process = sys::process_cpu_time();
        let threads = sys::thread_cpu_times();
        let (engines, memory) = self.gpu.as_mut().map(sys::GpuCounters::sample).unwrap_or_default();
        let mut interval = Interval::default();
        if let (Some(now), Some(before)) = (process, self.last.process) {
            interval.process = now.saturating_sub(before);
        }
        let named: HashMap<u32, String> = threads.iter().map(|(tid, name, _)| (*tid, if name.is_empty() { format!("thread {tid}") } else { format!("{name} ({tid})") })).collect();
        let ticks: Vec<(u32, u64)> = threads.iter().map(|(tid, _, t)| (*tid, *t)).collect();
        interval.threads = delta(&ticks, &self.last.threads).into_iter().map(|(tid, d)| (named[&tid].clone(), d)).collect();
        interval.gpu = delta(&engines, &self.last.gpu).into_iter().collect();
        self.last = Counters { process, threads: ticks.into_iter().collect(), gpu: engines.into_iter().collect() };
        self.gpu_memory = memory.into_iter().filter(|(_, bytes)| *bytes > 0).collect();
        self.gpu_memory.sort();
        self.ram = sys::process_memory();
        interval
    }

    fn sample(&mut self) {
        let Some(since) = self.since else { return self.reset() };
        let elapsed = since.elapsed();
        if elapsed < Duration::from_secs(1) {
            return;
        }
        self.since = Some(Instant::now());
        let mut interval = self.read_counters();
        interval.wall = elapsed;
        interval.spans = take();
        interval.repaints = std::mem::take(&mut self.pending_repaints);
        for (name, stat) in &interval.spans {
            self.totals.entry(name).or_default().add(stat);
        }
        for (name, ticks) in &interval.threads {
            *self.thread_totals.entry(name.clone()).or_default() += ticks;
        }
        self.intervals.push_back(interval);
        while self.intervals.len() > self.window_secs {
            self.intervals.pop_front();
        }
        self.summarize();
    }

    fn summarize(&mut self) {
        let span = self.intervals.iter().map(|i| i.wall).sum::<Duration>().as_secs_f64().max(1e-9);
        let percent = |ticks: u64| ticks as f64 / TICKS_PER_SEC / span * 100.0;
        self.process_percent = percent(self.intervals.iter().map(|i| i.process).sum());

        let mut window: BTreeMap<&'static str, Stat> = BTreeMap::new();
        let (mut threads, mut gpu, mut repaints): (HashMap<String, u64>, HashMap<String, u64>, HashMap<String, u64>) = Default::default();
        for interval in &self.intervals {
            for (name, stat) in &interval.spans {
                window.entry(name).or_default().add(stat);
            }
            for (name, ticks) in &interval.threads {
                *threads.entry(name.clone()).or_default() += ticks;
            }
            for (name, ticks) in &interval.gpu {
                *gpu.entry(name.clone()).or_default() += ticks;
            }
            for (cause, count) in &interval.repaints {
                *repaints.entry(cause.clone()).or_default() += count;
            }
        }
        self.spans = self
            .totals
            .iter()
            .map(|(name, all)| {
                let w = window.get(name).copied().unwrap_or_default();
                SpanRow {
                    name,
                    core_percent: w.total.as_secs_f64() / span * 100.0,
                    calls_per_sec: w.calls as f64 / span,
                    avg_ms: if w.calls == 0 { 0.0 } else { w.total.as_secs_f64() * 1e3 / w.calls as f64 },
                    max_ms: w.max.as_secs_f64() * 1e3,
                    max_ever_ms: all.max.as_secs_f64() * 1e3,
                    total_s: all.total.as_secs_f64(),
                }
            })
            .collect();
        self.spans.sort_by(|a, b| b.core_percent.total_cmp(&a.core_percent).then(b.total_s.total_cmp(&a.total_s)));
        self.threads = self
            .thread_totals
            .iter()
            .map(|(name, total)| (name.clone(), percent(threads.get(name).copied().unwrap_or(0)), *total as f64 / TICKS_PER_SEC))
            .collect();
        self.threads.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.total_cmp(&a.2)));
        self.engines = gpu.into_iter().map(|(name, ticks)| (name, percent(ticks))).filter(|(_, p)| *p > 0.0).collect();
        self.engines.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.repaints = repaints.into_iter().map(|(cause, count)| (cause, count as f64 / span)).collect();
        self.repaints.sort_by(|a, b| b.1.total_cmp(&a.1));
    }

    fn summary(&self) -> String {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
        let mut text = format!(
            "CPU {:.1}% of one core ({:.2}% of {cores} cores)  ·  RAM {}",
            self.process_percent,
            self.process_percent / cores as f64,
            self.ram.map_or_else(|| "?".into(), |r| format!("{:.0} MB", mb(r)))
        );
        for (name, bytes) in &self.gpu_memory {
            let _ = write!(text, "  ·  GPU mem {name} {:.0} MB", mb(*bytes));
        }
        text
    }

    fn report(&self) -> String {
        let mut out = format!("Obs Lite profile, last {} s\n{}\n", self.window_secs, self.summary());
        let _ = writeln!(out, "\nGPU engines (% busy)");
        for (name, percent) in &self.engines {
            let _ = writeln!(out, "  {percent:>7.2}  {name}");
        }
        let _ = writeln!(out, "\nRepaint causes (per s)");
        for (cause, per_sec) in &self.repaints {
            let _ = writeln!(out, "  {per_sec:>7.1}  {cause}");
        }
        let _ = writeln!(out, "\nThreads (% of one core, total s)");
        for (name, percent, total) in &self.threads {
            let _ = writeln!(out, "  {percent:>7.2}  {total:>9.2}  {name}");
        }
        let _ = writeln!(out, "\nSections");
        let _ = writeln!(out, "  {:<28} {:>8} {:>9} {:>9} {:>9} {:>11} {:>9}", "section", "% core", "calls/s", "avg ms", "max ms", "max ever ms", "total s");
        for r in &self.spans {
            let _ = writeln!(
                out,
                "  {:<28} {:>8.2} {:>9.1} {:>9.3} {:>9.3} {:>11.3} {:>9.2}",
                r.name, r.core_percent, r.calls_per_sec, r.avg_ms, r.max_ms, r.max_ever_ms, r.total_s
            );
        }
        out
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        ENABLED.store(self.open, Ordering::Relaxed);
        if !self.open {
            self.since = None;
            self.gpu = None;
            return;
        }
        if self.gpu.is_none() {
            self.gpu = sys::GpuCounters::new();
            self.since = None;
        }
        let causes = ctx.repaint_causes();
        if causes.is_empty() {
            *self.pending_repaints.entry("input or window event".into()).or_default() += 1;
        }
        for cause in causes {
            *self.pending_repaints.entry(cause.to_string()).or_default() += 1;
        }
        self.sample();
        ctx.request_repaint_after(Duration::from_millis(500));
        let mut open = self.open;
        egui::Window::new("Profiler").open(&mut open).default_size([820.0, 640.0]).show(ctx, |ui| {
            ui.label(self.summary());
            ui.horizontal(|ui| {
                if ui.button("Reset").clicked() {
                    self.reset();
                }
                if ui.button("Copy report").clicked() {
                    ui.ctx().copy_text(self.report());
                }
                ui.add(egui::Slider::new(&mut self.window_secs, 1..=60).text("s averaged"));
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::CollapsingHeader::new(format!("GPU engines ({})", self.engines.len())).default_open(true).show(ui, |ui| {
                    if self.engines.is_empty() {
                        ui.label("No GPU use measured.");
                    }
                    bars(ui, "profiler-gpu", &["engine", "", "% busy"], self.engines.iter().map(|(name, p)| (name.as_str(), *p, vec![format!("{p:.2}")])));
                });
                egui::CollapsingHeader::new(format!("Repaint causes ({})", self.repaints.len())).default_open(true).show(ui, |ui| {
                    bars(ui, "profiler-repaints", &["cause", "", "per s"], self.repaints.iter().map(|(cause, n)| (cause.as_str(), *n, vec![format!("{n:.1}")])));
                });
                egui::CollapsingHeader::new(format!("Threads ({})", self.threads.len())).default_open(true).show(ui, |ui| {
                    bars(
                        ui,
                        "profiler-threads",
                        &["thread", "", "% core", "total s"],
                        self.threads.iter().map(|(name, p, total)| (name.as_str(), *p, vec![format!("{p:.2}"), format!("{total:.2}")])),
                    );
                });
                egui::CollapsingHeader::new(format!("Sections ({})", self.spans.len())).default_open(true).show(ui, |ui| {
                    if self.spans.is_empty() {
                        ui.label("Collecting… start the preview or a recording.");
                    }
                    bars(
                        ui,
                        "profiler-sections",
                        &["section", "", "% core", "calls/s", "avg ms", "max ms", "max ever ms", "total s"],
                        self.spans.iter().map(|r| {
                            let cells = [r.core_percent, r.calls_per_sec, r.avg_ms, r.max_ms, r.max_ever_ms, r.total_s];
                            (r.name, r.core_percent, cells.iter().zip([2, 1, 3, 3, 3, 2]).map(|(v, d)| format!("{v:.d$}")).collect())
                        }),
                    );
                });
            });
        });
        self.open = open;
    }
}

fn bars<'a>(ui: &mut egui::Ui, id: &str, headers: &[&str], rows: impl Iterator<Item = (&'a str, f64, Vec<String>)>) {
    let rows: Vec<_> = rows.collect();
    let top = rows.iter().map(|r| r.1).fold(0.0, f64::max).max(1e-9);
    egui::Grid::new(id).striped(true).num_columns(headers.len()).show(ui, |ui| {
        for h in headers {
            ui.strong(*h);
        }
        ui.end_row();
        for (name, value, cells) in rows {
            ui.monospace(name);
            ui.add(egui::ProgressBar::new((value / top) as f32).desired_width(90.0));
            for cell in cells {
                ui.monospace(cell);
            }
            ui.end_row();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_are_counted_only_while_enabled() {
        let mut view = View { open: true, ..Default::default() };
        ENABLED.store(false, Ordering::Relaxed);
        drop(scope("test/off"));
        ENABLED.store(true, Ordering::Relaxed);
        view.reset();
        for _ in 0..3 {
            let _s = scope("test/on");
            std::thread::sleep(Duration::from_millis(2));
        }
        view.since = Some(Instant::now() - Duration::from_secs(1));
        view.sample();
        ENABLED.store(false, Ordering::Relaxed);
        assert!(view.spans.iter().all(|r| r.name != "test/off"));
        let row = view.spans.iter().find(|r| r.name == "test/on").unwrap();
        assert!(row.calls_per_sec > 2.0 && row.calls_per_sec <= 3.0);
        assert!(row.avg_ms >= 2.0 && row.max_ever_ms >= row.avg_ms);
        assert!(view.threads.iter().any(|(name, ..)| name.starts_with("main (UI)")));
        assert!(view.ram.is_some_and(|bytes| bytes > 0));
        assert!(view.report().contains("test/on"));
    }
}
