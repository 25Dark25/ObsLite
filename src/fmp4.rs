//! Writes already encoded H.264 and AAC into a fragmented MP4, on Windows and macOS (Linux uses
//! GStreamer's): a file cut short (a crash, a power cut) still plays up to its last fragment,
//! and a finished one is made a regular MP4 by `crate::mp4::defragment`.
//!
//! Layout: `ftyp`, an empty `moov` describing the tracks (with `mvex`), then one `moof` + `mdat`
//! about every half second. Each fragment holds the video samples and the audio samples that came
//! with them, video first, then each audio track in order, in one `mdat`.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::audio::{CHANNELS, SAMPLE_RATE};
use crate::media::{Audio, Muxer, Packet, TICKS_PER_SECOND};

/// Video times are kept in packet units (100 ns), so no rounding drifts them.
const VIDEO_TIMESCALE: u32 = TICKS_PER_SECOND as u32;
const AUDIO_TIMESCALE: u32 = SAMPLE_RATE;
/// How much video a fragment holds before the next one starts.
const FRAGMENT: i64 = TICKS_PER_SECOND / 2;
const VIDEO_TRACK: u32 = 1;
/// The first audio track; the others follow it.
const AUDIO_TRACK: u32 = 2;
/// `sample_depends_on` = 2 (an independent sample).
const KEY_FLAGS: u32 = 0x0200_0000;
/// `sample_depends_on` = 1 and `sample_is_non_sync_sample`.
const DELTA_FLAGS: u32 = 0x0101_0000;

/// How a stream is described in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Format {
    /// H.264 at `width` × `height`, with its `avcC` (decoder configuration record). Its samples
    /// are NAL units each after its length in 4 bytes.
    Video { width: u32, height: u32, avcc: Vec<u8> },
    /// AAC with its AudioSpecificConfig, `bitrate` bits a second.
    Audio { config: Vec<u8>, bitrate: u32 },
}

impl Format {
    /// AAC-LC at `SAMPLE_RATE` (48 kHz) in stereo, what the encoders are set to make.
    pub fn aac(bitrate: u32) -> Self {
        Format::Audio { config: vec![0x11, 0x90], bitrate }
    }
}

struct Sample {
    /// Decoding time, in the track's timescale.
    time: u64,
    data: Arc<[u8]>,
    duration: u32,
    flags: u32,
}

/// A track's samples not written yet.
///
/// A regular MP4 (what `mp4::defragment` makes) places each sample by the durations of those
/// before it, so a sample lasts until the next one starts: a gap in the times (a pause) goes
/// into the sample before it rather than shifting every later one. The last sample waits for
/// the next one to know its duration, so it is written with the next fragment.
#[derive(Default)]
struct Track {
    pending: Vec<Sample>,
}

impl Track {
    fn push(&mut self, time: u64, data: Arc<[u8]>, duration: u32, flags: u32) {
        if let Some(previous) = self.pending.last_mut()
            && time > previous.time
        {
            previous.duration = u32::try_from(time - previous.time).unwrap_or(u32::MAX);
        }
        self.pending.push(Sample { time, data, duration, flags });
    }

    /// How many samples a fragment takes: all of them at the end of the file, else all but the
    /// last, whose duration is not known yet.
    fn ready(&self, last: bool) -> usize {
        if last { self.pending.len() } else { self.pending.len().saturating_sub(1) }
    }
}

pub struct Writer<W: Write = File> {
    out: W,
    /// Packet time the file starts at (a video keyframe).
    start: i64,
    sequence: u32,
    video: Track,
    /// The mix, then each source recorded apart; none without audio.
    audio: Vec<Track>,
    /// Packet time of the first video sample of the fragment being gathered.
    fragment_start: Option<i64>,
}

impl<W: Write> Writer<W> {
    /// Writes the file's header for `video` and, if there is any, `audio`; packets are shifted
    /// so the file starts at `start`.
    pub fn new(mut out: W, video: &Format, audio: Option<&Audio<Format>>, start: i64) -> std::io::Result<Self> {
        out.write_all(&ftyp())?;
        out.write_all(&init_moov(video, audio))?;
        out.flush()?;
        let audio = (0..audio.map_or(0, |a| a.tracks)).map(|_| Track::default()).collect();
        Ok(Self { out, start, sequence: 0, video: Track::default(), audio, fragment_start: None })
    }

    /// Adds a packet. Audio from before the start is left out; video starts a new fragment
    /// once the one being gathered holds half a second.
    pub fn write(&mut self, video: bool, packet: &Packet) -> std::io::Result<()> {
        let time = packet.time - self.start;
        if time < 0 {
            return Ok(());
        }
        if video {
            let due = self.fragment_start.is_some_and(|first| packet.time - first >= FRAGMENT);
            let flags = if packet.key { KEY_FLAGS } else { DELTA_FLAGS };
            let duration = packet.duration.clamp(0, u32::MAX as i64) as u32;
            // Pushed first: it gives the frame before it its duration.
            self.video.push(time as u64, packet.data.clone(), duration, flags);
            if due {
                self.flush(false)?;
            }
            self.fragment_start.get_or_insert(packet.time);
        } else if let Some(audio) = self.audio.get_mut(usize::from(packet.track)) {
            let duration = to_audio(packet.duration) as u32;
            audio.push(to_audio(time), packet.data.clone(), duration, KEY_FLAGS);
        }
        Ok(())
    }

    /// Writes what is gathered as one fragment; `last` at the end of the file.
    fn flush(&mut self, last: bool) -> std::io::Result<()> {
        self.fragment_start = None;
        let tracks: Vec<(u32, &mut Track, usize)> = std::iter::once((VIDEO_TRACK, &mut self.video))
            .chain((AUDIO_TRACK..).zip(&mut self.audio))
            .map(|(id, t)| {
                let count = t.ready(last);
                (id, t, count)
            })
            .filter(|(_, _, count)| *count > 0)
            .collect();
        if tracks.is_empty() {
            return Ok(());
        }
        self.sequence += 1;
        // The moof's size does not depend on the offsets written in it: build it once to measure.
        let moof = |offsets: &[u32]| {
            let mut body = full(b"mfhd", 0, 0, &self.sequence.to_be_bytes());
            for ((id, track, count), offset) in tracks.iter().zip(offsets) {
                body.extend(traf(*id, &track.pending[..*count], *offset));
            }
            bx(b"moof", &body)
        };
        let size = moof(&vec![0; tracks.len()]).len() as u32;
        let mut offsets = Vec::new();
        let mut at = size + 8;
        for (_, track, count) in &tracks {
            offsets.push(at);
            at += track.pending[..*count].iter().map(|s| s.data.len() as u32).sum::<u32>();
        }
        let moof = moof(&offsets);
        let mut out = Vec::with_capacity(at as usize);
        out.extend(moof);
        out.extend((at - size).to_be_bytes());
        out.extend(b"mdat");
        for (_, track, count) in tracks {
            for sample in track.pending.drain(..count) {
                out.extend_from_slice(&sample.data);
            }
        }
        self.out.write_all(&out)?;
        self.out.flush()
    }

    /// Goes on writing to what `out` makes of the file.
    fn through<V: Write>(self, out: impl FnOnce(W) -> std::io::Result<V>) -> std::io::Result<Writer<V>> {
        let Self { out: file, start, sequence, video, audio, fragment_start } = self;
        Ok(Writer { out: out(file)?, start, sequence, video, audio, fragment_start })
    }

    /// Writes the last fragment.
    pub fn finish(mut self) -> std::io::Result<W> {
        self.flush(true)?;
        Ok(self.out)
    }
}

/// Writes a file on a thread of its own, a fragment at a time: a drive that stops for a moment (one
/// that has to spin up, a network share) does not hold up the sound and the window.
struct Background {
    fragments: Option<SyncSender<Vec<u8>>>,
    /// None once it has told how it ended.
    thread: Option<JoinHandle<std::io::Result<()>>>,
}

/// Ten seconds of recording: with a drive slower than that for so long, the recording waits for it.
const MAX_WAITING: usize = 20;

impl Background {
    fn new(mut out: impl Write + Send + 'static) -> std::io::Result<Self> {
        let (fragments, waiting) = mpsc::sync_channel::<Vec<u8>>(MAX_WAITING);
        let thread = thread::Builder::new().name("file".into()).spawn(move || waiting.iter().try_for_each(|fragment| out.write_all(&fragment)))?;
        Ok(Self { fragments: Some(fragments), thread: Some(thread) })
    }

    /// Waits for what is left to be written; the file is closed then.
    fn finish(&mut self) -> std::io::Result<()> {
        self.fragments = None;
        let ended = self.thread.take().map(JoinHandle::join);
        ended.unwrap_or(Ok(Ok(()))).unwrap_or_else(|_| Err(std::io::Error::other("the file writer stopped")))
    }
}

impl Write for Background {
    /// An error is that of an earlier fragment.
    fn write(&mut self, fragment: &[u8]) -> std::io::Result<usize> {
        if self.fragments.as_ref().is_none_or(|f| f.send(fragment.to_vec()).is_err()) {
            self.finish()?;
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        Ok(fragment.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The MP4 writer for the shared outputs (`media`).
pub struct Mp4 {
    writer: Mutex<Option<Writer<Background>>>,
    path: PathBuf,
    /// Why writing failed, once it has: nothing more is written.
    failed: Mutex<Option<String>>,
}

impl Muxer for Mp4 {
    type Format = Format;

    fn create(path: &Path, video: &Format, audio: Option<&Audio<Format>>, start: i64) -> Result<Self, String> {
        // Locked while the file is written (see `mp4::repair`). On Windows, where a lock would
        // also keep others from reading it, the file is shared for reading only: being open for
        // writing is the sign there, and it cannot be renamed or deleted under the recording.
        #[cfg(windows)]
        let file = {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1); // FILE_SHARE_READ
            options.open(path)
        };
        #[cfg(not(windows))]
        let file = File::create_new(path).inspect(|file| {
            let _ = file.try_lock();
        });
        let file = file.map_err(|e| e.to_string())?;
        // A header that cannot be written leaves no empty file behind.
        let writer = Writer::new(file, video, audio, start).and_then(|w| w.through(Background::new)).map_err(|e| {
            let _ = std::fs::remove_file(path);
            e.to_string()
        })?;
        Ok(Self { writer: Mutex::new(Some(writer)), path: path.to_owned(), failed: Mutex::new(None) })
    }

    fn write(&self, video: bool, packet: &Packet) -> Result<(), String> {
        let mut failed = self.failed.lock().unwrap();
        if let Some(e) = failed.as_ref() {
            return Err(e.clone());
        }
        let mut writer = self.writer.lock().unwrap();
        let writer = writer.as_mut().ok_or("finished")?;
        writer.write(video, packet).map_err(|e| failed.insert(e.to_string()).clone())
    }

    fn finish(self) -> Result<(), String> {
        let writer = self.writer.into_inner().unwrap();
        // Closed (and unlocked) before it is made a regular MP4.
        let written = match (self.failed.into_inner().unwrap(), writer) {
            (Some(e), _) => Err(e),
            (None, Some(writer)) => writer.finish().and_then(|mut file| file.finish()).map_err(|e| e.to_string()),
            (None, None) => return Err("finished".into()),
        };
        match written {
            // If this fails the file stays fragmented, which still plays, and the error keeps it
            // to be repaired at the next start.
            Ok(()) => crate::mp4::defragment(&self.path).map_err(|e| e.to_string()),
            // Writing failed partway (a full disk): what was written whole is made a regular MP4
            // now if it can be, as the start-up repair would.
            Err(e) => {
                let _ = crate::mp4::repair(&self.path);
                Err(e)
            }
        }
    }
}

/// Packet units (100 ns) as audio samples, rounded.
fn to_audio(ticks: i64) -> u64 {
    ((ticks.max(0) as u128 * u128::from(AUDIO_TIMESCALE) + TICKS_PER_SECOND as u128 / 2) / TICKS_PER_SECOND as u128) as u64
}

fn traf(id: u32, samples: &[Sample], data_offset: u32) -> Vec<u8> {
    // Data positions are counted from the moof (`default-base-is-moof`).
    let tfhd = full(b"tfhd", 0, 0x02_0000, &id.to_be_bytes());
    let tfdt = full(b"tfdt", 1, 0, &samples[0].time.to_be_bytes());
    // Data offset, and each sample's duration, size and flags.
    let mut run = (samples.len() as u32).to_be_bytes().to_vec();
    run.extend(data_offset.to_be_bytes());
    for s in samples {
        run.extend(s.duration.to_be_bytes());
        run.extend((s.data.len() as u32).to_be_bytes());
        run.extend(s.flags.to_be_bytes());
    }
    let trun = full(b"trun", 0, 0x701, &run);
    bx(b"traf", &[tfhd, tfdt, trun].concat())
}

fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend(((body.len() + 8) as u32).to_be_bytes());
    out.extend(kind);
    out.extend(body);
    out
}

fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut data = (u32::from(version) << 24 | flags).to_be_bytes().to_vec();
    data.extend(body);
    bx(kind, &data)
}

fn ftyp() -> Vec<u8> {
    bx(b"ftyp", &[&b"isom"[..], &0x200u32.to_be_bytes(), b"isom", b"iso6", b"iso2", b"avc1", b"mp41"].concat())
}

/// The identity matrix of `mvhd` and `tkhd`.
fn matrix() -> Vec<u8> {
    [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000].iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn init_moov(video: &Format, audio: Option<&Audio<Format>>) -> Vec<u8> {
    let tracks = audio.map_or(0, |a| a.tracks) as u32;
    let mut mvhd = vec![0; 8]; // creation and modification times
    mvhd.extend(1000u32.to_be_bytes());
    mvhd.extend(0u32.to_be_bytes()); // duration, set by `defragment`
    mvhd.extend(0x0001_0000u32.to_be_bytes()); // rate
    mvhd.extend(0x0100u16.to_be_bytes()); // volume
    mvhd.extend([0; 10]);
    mvhd.extend(matrix());
    mvhd.extend([0; 24]);
    mvhd.extend((AUDIO_TRACK + tracks).to_be_bytes()); // the next track's id
    let mut moov = full(b"mvhd", 0, 0, &mvhd);
    moov.extend(trak(VIDEO_TRACK, video));
    let mut mvex = trex(VIDEO_TRACK);
    if let Some(audio) = audio {
        for id in (AUDIO_TRACK..).take(tracks as usize) {
            moov.extend(trak(id, &audio.format));
            mvex.extend(trex(id));
        }
    }
    moov.extend(bx(b"mvex", &mvex));
    bx(b"moov", &moov)
}

fn trex(id: u32) -> Vec<u8> {
    full(b"trex", 0, 0, &[id, 1, 0, 0, 0].iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>())
}

fn trak(id: u32, format: &Format) -> Vec<u8> {
    let (is_video, (width, height), timescale) = match format {
        Format::Video { width, height, .. } => (true, (*width, *height), VIDEO_TIMESCALE),
        Format::Audio { .. } => (false, (0, 0), AUDIO_TIMESCALE),
    };
    let mut tkhd = vec![0; 8];
    tkhd.extend(id.to_be_bytes());
    tkhd.extend([0; 4]); // reserved
    tkhd.extend([0; 4]); // duration
    tkhd.extend([0; 8]);
    tkhd.extend([0; 4]); // layer, alternate group
    tkhd.extend((if is_video { 0u16 } else { 0x0100 }).to_be_bytes());
    tkhd.extend([0; 2]);
    tkhd.extend(matrix());
    tkhd.extend((width << 16).to_be_bytes());
    tkhd.extend((height << 16).to_be_bytes());
    let tkhd = full(b"tkhd", 0, 3, &tkhd);

    let mut mdhd = vec![0; 8];
    mdhd.extend(timescale.to_be_bytes());
    mdhd.extend([0; 4]);
    mdhd.extend(0x55C4u16.to_be_bytes()); // "und"
    mdhd.extend([0; 2]);
    let mdhd = full(b"mdhd", 0, 0, &mdhd);
    let (handler, name): (&[u8; 4], &[u8]) = if is_video { (b"vide", b"VideoHandler\0") } else { (b"soun", b"SoundHandler\0") };
    let hdlr = full(b"hdlr", 0, 0, &[&[0u8; 4][..], handler, &[0; 12], name].concat());

    let header = if is_video { full(b"vmhd", 0, 1, &[0; 8]) } else { full(b"smhd", 0, 0, &[0; 4]) };
    let dinf = bx(b"dinf", &full(b"dref", 0, 0, &[1u32.to_be_bytes().to_vec(), full(b"url ", 0, 1, &[])].concat()));
    let stsd = full(b"stsd", 0, 0, &[1u32.to_be_bytes().to_vec(), sample_entry(format)].concat());
    let empty = |kind: &[u8; 4], words: usize| full(kind, 0, 0, &vec![0; words * 4]);
    let stbl = bx(b"stbl", &[stsd, empty(b"stts", 1), empty(b"stsc", 1), empty(b"stsz", 2), empty(b"stco", 1)].concat());
    let minf = bx(b"minf", &[header, dinf, stbl].concat());
    let mdia = bx(b"mdia", &[mdhd, hdlr, minf].concat());
    bx(b"trak", &[tkhd, mdia].concat())
}

fn sample_entry(format: &Format) -> Vec<u8> {
    let mut entry = vec![0; 6];
    entry.extend(1u16.to_be_bytes()); // data reference index
    match format {
        Format::Video { width, height, avcc } => {
            entry.extend([0; 16]);
            entry.extend((*width as u16).to_be_bytes());
            entry.extend((*height as u16).to_be_bytes());
            entry.extend(0x0048_0000u32.to_be_bytes()); // 72 dpi
            entry.extend(0x0048_0000u32.to_be_bytes());
            entry.extend([0; 4]);
            entry.extend(1u16.to_be_bytes()); // frames per sample
            entry.extend([0; 32]); // compressor name
            entry.extend(0x0018u16.to_be_bytes()); // depth
            entry.extend((-1i16).to_be_bytes());
            entry.extend(bx(b"avcC", avcc));
            // BT.709, limited range: what the encoder is set to.
            entry.extend(bx(b"colr", &[&b"nclx"[..], &1u16.to_be_bytes(), &1u16.to_be_bytes(), &1u16.to_be_bytes(), &[0]].concat()));
            bx(b"avc1", &entry)
        }
        Format::Audio { config, bitrate } => {
            entry.extend([0; 8]);
            entry.extend((CHANNELS as u16).to_be_bytes());
            entry.extend(16u16.to_be_bytes()); // sample size
            entry.extend([0; 4]);
            entry.extend((SAMPLE_RATE << 16).to_be_bytes());
            entry.extend(esds(config, *bitrate));
            bx(b"mp4a", &entry)
        }
    }
}

/// The MPEG-4 elementary stream descriptor for AAC with `config` (AudioSpecificConfig).
fn esds(config: &[u8], bitrate: u32) -> Vec<u8> {
    let descriptor = |tag: u8, body: &[u8]| [&[tag, body.len() as u8][..], body].concat();
    let specific = descriptor(0x05, config);
    let mut decoder = vec![0x40, 0x15, 0, 0, 0]; // MPEG-4 audio, an audio stream, no buffer size
    decoder.extend(bitrate.to_be_bytes()); // maximum
    decoder.extend(bitrate.to_be_bytes()); // average
    decoder.extend(specific);
    let decoder = descriptor(0x04, &decoder);
    let sl = descriptor(0x06, &[0x02]);
    let es = descriptor(0x03, &[&[0, 0, 0][..], &decoder, &sl].concat()); // ES id 0, no flags
    full(b"esds", 0, 0, &es)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(time: i64, duration: i64, key: bool, byte: u8, len: usize) -> Packet {
        Packet { data: vec![byte; len].into(), time, duration, key, track: 0 }
    }

    /// Top-level boxes of a file: (kind, size).
    fn boxes(file: &[u8]) -> Vec<([u8; 4], usize)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at + 8 <= file.len() {
            let size = match u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) {
                1 => u64::from_be_bytes(file[at + 8..at + 16].try_into().unwrap()) as usize,
                size => size as usize,
            };
            out.push((file[at + 4..at + 8].try_into().unwrap(), size));
            at += size;
        }
        assert_eq!(at, file.len(), "boxes run past the end");
        out
    }

    fn formats() -> (Format, Audio<Format>) {
        let video = Format::Video { width: 640, height: 360, avcc: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0] };
        let audio = Format::Audio { config: vec![0x11, 0x90], bitrate: 192_000 };
        (video, Audio { format: audio, tracks: 1 })
    }

    #[test]
    fn a_recording_that_cannot_be_made_regular_says_so() {
        // Finished whole, but it cannot be opened again to be converted (another program holds
        // it, a disk full for the index): it stays fragmented, which still plays, and the error
        // keeps it to be repaired at the next start instead of saying it was saved.
        let (video, audio) = formats();
        let dir = std::env::temp_dir().join(format!("tinycorder-fmp4-readonly-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.mp4");
        let frame = TICKS_PER_SECOND / 60;
        let mp4 = Mp4::create(&path, &video, Some(&audio), 0).unwrap();
        for n in 0..90 {
            mp4.write(true, &packet(n * frame, frame, n == 0, 1, 50)).unwrap();
        }
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        let finished = mp4.finish();
        let file = std::fs::read(&path).unwrap();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(finished.is_err(), "reported as saved");
        assert!(file.windows(4).any(|w| w == b"moof"), "still fragmented");
    }

    #[test]
    fn a_muxer_does_not_overwrite_a_file_created_after_naming() {
        let dir = std::env::temp_dir().join(format!("tinycorder-fmp4-existing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.mp4");
        let original = b"existing recording";
        std::fs::write(&path, original).unwrap();
        let (video, audio) = formats();
        assert!(Mp4::create(&path, &video, Some(&audio), 0).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn half_a_second_of_video_goes_in_each_fragment() {
        let (video, audio) = formats();
        let frame = TICKS_PER_SECOND / 30;
        let mut writer = Writer::new(Vec::new(), &video, Some(&audio), 1000).unwrap();
        for n in 0..60 {
            writer.write(true, &packet(1000 + n * frame, frame, n % 30 == 0, 1, 100)).unwrap();
            writer.write(false, &packet(1000 + n * frame, frame, true, 2, 10)).unwrap();
        }
        let file = writer.finish().unwrap();
        let kinds: Vec<[u8; 4]> = boxes(&file).into_iter().map(|(k, _)| k).collect();
        // 2 s of frames: four fragments.
        assert_eq!(kinds.iter().filter(|k| *k == b"moof").count(), 4);
        assert_eq!(&kinds[..2], &[*b"ftyp", *b"moov"]);
    }

    #[test]
    fn audio_from_before_the_start_is_left_out() {
        let (video, audio) = formats();
        let mut writer = Writer::new(Vec::new(), &video, Some(&audio), 10_000_000).unwrap();
        writer.write(false, &packet(9_000_000, 213_333, true, 2, 10)).unwrap();
        writer.write(true, &packet(10_000_000, 333_333, true, 1, 100)).unwrap();
        let file = writer.finish().unwrap();
        // ftyp, moov, one moof and its mdat holding the frame only.
        let found = boxes(&file);
        assert_eq!(found.last().unwrap(), &(*b"mdat", 108));
    }

    #[test]
    fn a_written_file_becomes_a_regular_mp4_with_every_sample() {
        // One audio track, and the mix with three sources recorded apart.
        for tracks in [1, 4] {
            written_file_becomes_a_regular_mp4(tracks);
        }
    }

    fn written_file_becomes_a_regular_mp4(tracks: usize) {
        let (video, audio) = formats();
        let audio = Audio { tracks, ..audio };
        let dir = std::env::temp_dir().join(format!("tinycorder-fmp4-{}-{tracks}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.mp4");
        let frame = TICKS_PER_SECOND / 60;
        let aac = TICKS_PER_SECOND * 1024 / SAMPLE_RATE as i64;
        let mut writer = Writer::new(File::create(&path).unwrap(), &video, Some(&audio), 0).unwrap();
        let (frames, blocks) = (150, 70);
        let mut next_audio = 0;
        for n in 0..frames {
            let t = n * frame;
            while next_audio < blocks && next_audio * aac <= t {
                for track in 0..tracks as u8 {
                    let block = Packet { track, ..packet(next_audio * aac, aac, true, 2 + track, 20 + next_audio as usize) };
                    writer.write(false, &block).unwrap();
                }
                next_audio += 1;
            }
            writer.write(true, &packet(t, frame, n % 120 == 0, 1, 50 + n as usize)).unwrap();
        }
        writer.finish().unwrap();
        crate::mp4::defragment(&path).unwrap();

        let file = std::fs::read(&path).unwrap();
        let found = boxes(&file);
        assert!(found.iter().all(|(k, _)| k != b"moof"), "still fragmented: {found:?}");
        assert_eq!(found.iter().filter(|(k, _)| k == b"moov").count(), 1, "{found:?}");
        // The index the conversion wrote (the first one is in the data now).
        let mut at = 0;
        for (kind, size) in &found {
            if kind == b"moov" {
                break;
            }
            at += size;
        }
        let moov = &file[at..at + found.iter().find(|(k, _)| k == b"moov").unwrap().1];
        // Each track's sample sizes are listed in `stsz` (count after version and default size).
        let counts: Vec<u32> = moov
            .windows(4)
            .enumerate()
            .filter(|(_, w)| w == b"stsz")
            .map(|(at, _)| u32::from_be_bytes(moov[at + 12..at + 16].try_into().unwrap()))
            .collect();
        let expected: Vec<u32> = std::iter::once(frames as u32).chain(std::iter::repeat_n(next_audio as u32, tracks)).collect();
        assert_eq!(counts, expected);
        // Video is track 1, the audio tracks follow in order, each with its own blocks (their
        // bytes say which track they were written to).
        let first_bytes: Vec<u8> = moov
            .windows(4)
            .enumerate()
            .filter(|(_, w)| w == b"stco")
            .map(|(at, _)| file[u32::from_be_bytes(moov[at + 12..at + 16].try_into().unwrap()) as usize])
            .collect();
        assert_eq!(first_bytes, (1..=1 + tracks as u8).collect::<Vec<_>>());
        let ids: Vec<u32> = moov
            .windows(4)
            .enumerate()
            .filter(|(_, w)| w == b"tkhd")
            .map(|(at, _)| u32::from_be_bytes(moov[at + 16..at + 20].try_into().unwrap()))
            .collect();
        assert_eq!(ids, (1..=1 + tracks as u32).collect::<Vec<_>>());
        // Each track's flags (1 enabled, 2 in the movie) and alternate group: with several audio
        // tracks only the last, the mix, is played by default; one track is left as it was.
        let tkhds: Vec<(u8, u16)> = moov
            .windows(4)
            .enumerate()
            .filter(|(_, w)| w == b"tkhd")
            .map(|(at, _)| (moov[at + 7], u16::from_be_bytes(moov[at + 38..at + 40].try_into().unwrap())))
            .collect();
        let audio: Vec<(u8, u16)> = match tracks {
            1 => vec![(3, 0)],
            n => [vec![(2, 1); n - 1], vec![(3, 1)]].concat(),
        };
        assert_eq!(tkhds, [vec![(3, 0)], audio].concat());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_file_being_written_can_be_read_but_not_moved_or_deleted() {
        let (video, audio) = formats();
        let dir = std::env::temp_dir().join(format!("tinycorder-fmp4-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rec.mp4");
        let file = Mp4::create(&path, &video, Some(&audio), 0).unwrap();
        assert!(std::fs::read(&path).is_ok(), "others cannot read it");
        assert!(std::fs::rename(&path, dir.join("moved.mp4")).is_err(), "renamed while written");
        assert!(std::fs::remove_file(&path).is_err(), "deleted while written");
        let repaired = crate::mp4::repair(&path).map_err(|e| e.kind());
        assert_eq!(repaired.err(), Some(std::io::ErrorKind::WouldBlock), "repaired while written");
        file.finish().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_drive_that_stops_for_a_moment_does_not_hold_up_the_recording() {
        /// Writes once `ready` says so, and fails when it is gone.
        struct Slow(mpsc::Receiver<()>, Arc<Mutex<Vec<u8>>>);
        impl Write for Slow {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0.recv().map_err(|_| std::io::Error::from(std::io::ErrorKind::StorageFull))?;
                self.1.lock().unwrap().extend(data);
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (ready, wait) = mpsc::channel();
        let written = Arc::new(Mutex::new(Vec::new()));
        let mut file = Background::new(Slow(wait, written.clone())).unwrap();
        // With nothing written yet: this would never return on the drive itself.
        (0..MAX_WAITING as u8).for_each(|i| file.write_all(&[i; 3]).unwrap());
        assert!(written.lock().unwrap().is_empty());
        (0..MAX_WAITING).for_each(|_| ready.send(()).unwrap());
        file.finish().unwrap();
        assert_eq!(*written.lock().unwrap(), (0..MAX_WAITING as u8).flat_map(|i| [i; 3]).collect::<Vec<_>>(), "in order");

        // A full disk is told at one of the next fragments, or at the end.
        let (ready, wait) = mpsc::channel();
        let mut file = Background::new(Slow(wait, Arc::default())).unwrap();
        drop(ready);
        let error = std::iter::repeat_with(|| file.write_all(&[0])).take(MAX_WAITING + 2).find_map(Result::err).expect("an error");
        assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
        let (ready, wait) = mpsc::channel::<()>();
        let mut file = Background::new(Slow(wait, Arc::default())).unwrap();
        file.write_all(&[0]).unwrap();
        drop(ready);
        assert_eq!(file.finish().unwrap_err().kind(), std::io::ErrorKind::StorageFull);
    }

    #[test]
    fn a_gap_in_the_times_goes_into_the_sample_before_it() {
        // AAC packets 1024 samples long, with a pause between the third and the fourth: each
        // sample lasts until the next starts, so the ones after the gap keep their times.
        let mut track = Track::default();
        for time in [0, 1024, 2048, 5000, 6024] {
            track.push(time, vec![0u8; 4].into(), 1024, KEY_FLAGS);
        }
        let durations: Vec<u32> = track.pending.iter().map(|s| s.duration).collect();
        assert_eq!(durations, [1024, 1024, 2952, 1024, 1024]);
        assert_eq!(durations[..3].iter().map(|&d| u64::from(d)).sum::<u64>(), 5000);
        // The last one waits for the next fragment, unless the file ends.
        assert_eq!((track.ready(false), track.ready(true)), (4, 5));
    }

    #[test]
    fn a_cut_short_recording_is_repaired() {
        let (video, audio) = formats();
        let frame = TICKS_PER_SECOND / 30;
        let mut writer = Writer::new(Vec::new(), &video, Some(&audio), 0).unwrap();
        for n in 0..45 {
            writer.write(true, &packet(n * frame, frame, n == 0, 1, 64)).unwrap();
        }
        // The last fragment never written, and the one before it cut in half.
        let mut file = writer.out.clone();
        file.truncate(file.len() - 200);
        assert!(crate::mp4::repair_in_memory(file).unwrap());
    }
}
