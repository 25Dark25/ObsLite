//! Writes already encoded H.264 and AAC into a fragmented MP4, as the other platforms' muxers
//! do: a file cut short (a crash, a power cut) still plays up to its last fragment, and a
//! finished one is made a regular MP4 by `crate::mp4::defragment`.
//!
//! Layout: `ftyp`, an empty `moov` describing the tracks (with `mvex`), then one `moof` + `mdat`
//! about every half second. Each fragment holds the video samples and the audio samples that came
//! with them, video first, in one `mdat`.

use std::fs::File;
use std::io::Write;
use std::sync::Arc;

use crate::audio::{CHANNELS, SAMPLE_RATE};
use crate::media::{Packet, TICKS_PER_SECOND};

/// Video times are kept in packet units (100 ns), so no rounding drifts them.
const VIDEO_TIMESCALE: u32 = TICKS_PER_SECOND as u32;
const AUDIO_TIMESCALE: u32 = SAMPLE_RATE;
/// How much video a fragment holds before the next one starts.
const FRAGMENT: i64 = TICKS_PER_SECOND / 2;
const VIDEO_TRACK: u32 = 1;
const AUDIO_TRACK: u32 = 2;
/// `sample_depends_on` = 2 (an independent sample).
const KEY_FLAGS: u32 = 0x0200_0000;
/// `sample_depends_on` = 1 and `sample_is_non_sync_sample`.
const DELTA_FLAGS: u32 = 0x0101_0000;

/// How a stream is described in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Format {
    /// H.264 at `width` × `height`, with its `avcC` (decoder configuration record).
    Video { width: u32, height: u32, avcc: Vec<u8> },
    /// AAC with its AudioSpecificConfig, `bitrate` bits a second.
    Audio { config: Vec<u8>, bitrate: u32 },
}

struct Sample {
    data: Arc<[u8]>,
    duration: u32,
    flags: u32,
}

#[derive(Default)]
struct Track {
    pending: Vec<Sample>,
    /// Decoding time of the first pending sample, in the track's timescale.
    next_time: u64,
    /// Whether the track's first sample has been seen (its time places the track).
    started: bool,
}

impl Track {
    fn push(&mut self, time: u64, data: Arc<[u8]>, duration: u32, flags: u32) {
        if !self.started {
            self.started = true;
            self.next_time = time;
        }
        self.pending.push(Sample { data, duration, flags });
    }
}

pub struct Writer<W: Write = File> {
    out: W,
    /// Packet time the file starts at (a video keyframe).
    start: i64,
    sequence: u32,
    video: Track,
    audio: Option<Track>,
    /// Packet time of the first video sample of the fragment being gathered.
    fragment_start: Option<i64>,
}

impl<W: Write> Writer<W> {
    /// Writes the file's header for `video` and, if there is one, `audio`; packets are shifted
    /// so the file starts at `start`.
    pub fn new(mut out: W, video: &Format, audio: Option<&Format>, start: i64) -> std::io::Result<Self> {
        out.write_all(&ftyp())?;
        out.write_all(&init_moov(video, audio))?;
        out.flush()?;
        Ok(Self { out, start, sequence: 0, video: Track::default(), audio: audio.map(|_| Track::default()), fragment_start: None })
    }

    /// Adds a packet. Audio from before the start is left out; video starts a new fragment
    /// once the one being gathered holds half a second.
    pub fn write(&mut self, video: bool, packet: &Packet) -> std::io::Result<()> {
        let time = packet.time - self.start;
        if time < 0 {
            return Ok(());
        }
        if video {
            if self.fragment_start.is_some_and(|first| packet.time - first >= FRAGMENT) {
                self.flush()?;
            }
            self.fragment_start.get_or_insert(packet.time);
            let flags = if packet.key { KEY_FLAGS } else { DELTA_FLAGS };
            let duration = packet.duration.clamp(0, u32::MAX as i64) as u32;
            self.video.push(time as u64, packet.data.clone(), duration, flags);
        } else if let Some(audio) = &mut self.audio {
            let duration = to_audio(packet.duration) as u32;
            audio.push(to_audio(time), packet.data.clone(), duration, KEY_FLAGS);
        }
        Ok(())
    }

    /// Writes what is gathered as one fragment.
    fn flush(&mut self) -> std::io::Result<()> {
        self.fragment_start = None;
        let tracks: Vec<(u32, &mut Track)> =
            std::iter::once((VIDEO_TRACK, &mut self.video)).chain(self.audio.as_mut().map(|a| (AUDIO_TRACK, a))).filter(|(_, t)| !t.pending.is_empty()).collect();
        if tracks.is_empty() {
            return Ok(());
        }
        self.sequence += 1;
        // The moof's size does not depend on the offsets written in it: build it once to measure.
        let moof = |offsets: &[u32]| {
            let mut body = full(b"mfhd", 0, 0, &self.sequence.to_be_bytes());
            for ((id, track), offset) in tracks.iter().zip(offsets) {
                body.extend(traf(*id, track, *offset));
            }
            bx(b"moof", &body)
        };
        let size = moof(&vec![0; tracks.len()]).len() as u32;
        let mut offsets = Vec::new();
        let mut at = size + 8;
        for (_, track) in &tracks {
            offsets.push(at);
            at += track.pending.iter().map(|s| s.data.len() as u32).sum::<u32>();
        }
        let moof = moof(&offsets);
        let mut out = Vec::with_capacity(at as usize);
        out.extend(moof);
        out.extend((at - size).to_be_bytes());
        out.extend(b"mdat");
        for (_, track) in tracks {
            for sample in track.pending.drain(..) {
                out.extend_from_slice(&sample.data);
                track.next_time += u64::from(sample.duration);
            }
        }
        self.out.write_all(&out)?;
        self.out.flush()
    }

    /// Writes the last fragment.
    pub fn finish(mut self) -> std::io::Result<W> {
        self.flush()?;
        Ok(self.out)
    }
}

/// Packet units (100 ns) as audio samples, rounded.
fn to_audio(ticks: i64) -> u64 {
    ((ticks.max(0) as u128 * u128::from(AUDIO_TIMESCALE) + TICKS_PER_SECOND as u128 / 2) / TICKS_PER_SECOND as u128) as u64
}

fn traf(id: u32, track: &Track, data_offset: u32) -> Vec<u8> {
    // Data positions are counted from the moof (`default-base-is-moof`).
    let tfhd = full(b"tfhd", 0, 0x02_0000, &id.to_be_bytes());
    let tfdt = full(b"tfdt", 1, 0, &track.next_time.to_be_bytes());
    // Data offset, and each sample's duration, size and flags.
    let mut run = (track.pending.len() as u32).to_be_bytes().to_vec();
    run.extend(data_offset.to_be_bytes());
    for s in &track.pending {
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

fn init_moov(video: &Format, audio: Option<&Format>) -> Vec<u8> {
    let mut mvhd = vec![0; 8]; // creation and modification times
    mvhd.extend(1000u32.to_be_bytes());
    mvhd.extend(0u32.to_be_bytes()); // duration, set by `defragment`
    mvhd.extend(0x0001_0000u32.to_be_bytes()); // rate
    mvhd.extend(0x0100u16.to_be_bytes()); // volume
    mvhd.extend([0; 10]);
    mvhd.extend(matrix());
    mvhd.extend([0; 24]);
    mvhd.extend((if audio.is_some() { AUDIO_TRACK + 1 } else { VIDEO_TRACK + 1 }).to_be_bytes());
    let mut moov = full(b"mvhd", 0, 0, &mvhd);
    moov.extend(trak(VIDEO_TRACK, video));
    let mut mvex = trex(VIDEO_TRACK);
    if let Some(audio) = audio {
        moov.extend(trak(AUDIO_TRACK, audio));
        mvex.extend(trex(AUDIO_TRACK));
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
        Packet { data: vec![byte; len].into(), time, duration, key }
    }

    /// Top-level boxes of a file: (kind, size).
    fn boxes(file: &[u8]) -> Vec<([u8; 4], usize)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at + 8 <= file.len() {
            let size = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            out.push((file[at + 4..at + 8].try_into().unwrap(), size));
            at += size;
        }
        assert_eq!(at, file.len(), "boxes run past the end");
        out
    }

    fn formats() -> (Format, Format) {
        let video = Format::Video { width: 640, height: 360, avcc: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0] };
        let audio = Format::Audio { config: vec![0x11, 0x90], bitrate: 192_000 };
        (video, audio)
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
        let (video, audio) = formats();
        let dir = std::env::temp_dir().join(format!("obs-lite-fmp4-{}", std::process::id()));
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
                writer.write(false, &packet(next_audio * aac, aac, true, 2, 20 + next_audio as usize)).unwrap();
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
        // The index the conversion wrote (the first one became padding).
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
        assert_eq!(counts, [frames as u32, (next_audio) as u32]);
        std::fs::remove_dir_all(dir).unwrap();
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
