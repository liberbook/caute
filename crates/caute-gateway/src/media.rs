//! What has to be known about a sound or a film to send it as one: how long
//! it is and, for a film, a picture of it.
//!
//! The length is read from the file itself (the `mvhd` box of an MP4
//! container, which m4a, mp4 and mov files are). A picture of a film needs a
//! decoder, which this program does not carry: when `ffmpeg` is installed
//! it is asked for one frame, and without it a film is sent as a plain file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The longest voice message the classic app records and sends, in seconds
/// (`MAX_VOICE_MILLIS_FOR_SENDING`).
pub const MAX_VOICE_SECONDS: u32 = 300;

/// A box of an MP4 file: its type, and where its content starts and ends.
struct Mp4Box {
    kind: [u8; 4],
    start: u64,
    end: u64,
}

/// The next box at `at`, when one starts there and fits before `limit`.
fn read_box(file: &mut File, at: u64, limit: u64) -> Option<Mp4Box> {
    let mut header = [0u8; 8];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut header).ok()?;
    let kind = [header[4], header[5], header[6], header[7]];
    let (size, header_size) = match u32::from_be_bytes([header[0], header[1], header[2], header[3]]) {
        // The size follows as 64 bits.
        1 => {
            let mut large = [0u8; 8];
            file.read_exact(&mut large).ok()?;
            (u64::from_be_bytes(large), 16)
        }
        // The box runs to the end of the file.
        0 => (limit - at, 8),
        size => (u64::from(size), 8),
    };
    let end = at.checked_add(size)?;
    (size >= header_size && end <= limit).then_some(Mp4Box { kind, start: at + header_size, end })
}

/// The first box of `kind` between `from` and `to`.
fn find_box(file: &mut File, kind: &[u8; 4], from: u64, to: u64) -> Option<Mp4Box> {
    let mut at = from;
    // A file has a handful of boxes at each level; the bound only guards
    // against a damaged one.
    for _ in 0..10_000 {
        let found = read_box(file, at, to)?;
        if &found.kind == kind {
            return Some(found);
        }
        at = found.end;
    }
    None
}

/// The playing time of an MP4 file (m4a, mp4, mov) in seconds, from its
/// movie header. `None` when the file is not one or says nothing usable.
pub fn mp4_seconds(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    // An MP4 file starts with its type; anything else is not looked into.
    let first = read_box(&mut file, 0, length)?;
    if &first.kind != b"ftyp" {
        return None;
    }
    let movie = find_box(&mut file, b"moov", 0, length)?;
    let header = find_box(&mut file, b"mvhd", movie.start, movie.end)?;
    let mut fields = [0u8; 32];
    let wanted = usize::try_from(header.end - header.start).ok()?.min(fields.len());
    file.seek(SeekFrom::Start(header.start)).ok()?;
    file.read_exact(&mut fields[..wanted]).ok()?;
    let be32 = |at: usize| fields.get(at..at + 4).map(|b| u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])));
    let be64 = |at: usize| fields.get(at..at + 8).and_then(|b| b.try_into().ok()).map(u64::from_be_bytes);
    // Version, flags, creation and modification time, then the time scale
    // (units per second) and the duration in those units.
    let (scale, duration) = match (fields[0], wanted) {
        (0, 20..) => (be32(12)?, be32(16)?),
        (1, 32) => (be32(20)?, be64(24)?),
        _ => return None,
    };
    // All ones is "unknown".
    if scale == 0 || duration == u64::from(u32::MAX) || duration == u64::MAX {
        return None;
    }
    Some(duration as f64 / scale as f64)
}

/// Whole seconds as a message states them: rounded, and never 0 for a
/// sound that exists.
pub fn whole_seconds(seconds: f64) -> u32 {
    (seconds.round().clamp(1.0, f64::from(u32::MAX))) as u32
}

/// The length of a sound file the classic app would take for a voice
/// message: an m4a (AAC in an MP4 container) of at most five minutes.
pub fn voice_seconds(path: &Path) -> Option<u32> {
    let is_m4a = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("m4a"));
    let seconds = mp4_seconds(path).filter(|_| is_m4a)?;
    (seconds > 0.0 && seconds <= f64::from(MAX_VOICE_SECONDS)).then(|| whole_seconds(seconds))
}

/// Something that can take a picture out of a film.
pub trait FrameSource: Send + Sync + std::fmt::Debug {
    /// Writes one early frame of `video` as a picture file at `picture`
    /// (the name says the format). False when it could not.
    fn write_frame(&self, video: &Path, picture: &Path) -> bool;
}

/// `ffmpeg`, when it is installed: an optional helper, never required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ffmpeg {
    pub program: PathBuf,
}

impl FrameSource for Ffmpeg {
    fn write_frame(&self, video: &Path, picture: &Path) -> bool {
        // The first frame that is a picture of something: half a second in
        // when the film is that long (`-ss` past the end gives nothing, so a
        // shorter film is asked for its first frame).
        let run = |seek: Option<&str>| {
            let mut command = Command::new(&self.program);
            command.args(["-nostdin", "-v", "error", "-y"]);
            if let Some(at) = seek {
                command.args(["-ss", at]);
            }
            command.arg("-i").arg(video).args(["-frames:v", "1"]).arg(picture);
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            command.status().is_ok_and(|status| status.success()) && picture.is_file()
        };
        run(Some("0.5")) || run(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut bytes = ((content.len() + 8) as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(content);
        bytes
    }

    /// A movie header: version 0 with 32-bit fields, or version 1 with 64-bit times.
    fn mvhd(version: u8, scale: u32, duration: u64) -> Vec<u8> {
        let mut content = vec![version, 0, 0, 0];
        if version == 0 {
            content.extend_from_slice(&[0; 8]);
            content.extend_from_slice(&scale.to_be_bytes());
            content.extend_from_slice(&(duration as u32).to_be_bytes());
        } else {
            content.extend_from_slice(&[0; 16]);
            content.extend_from_slice(&scale.to_be_bytes());
            content.extend_from_slice(&duration.to_be_bytes());
        }
        content.extend_from_slice(&[0; 80]);
        boxed(b"mvhd", &content)
    }

    fn file(name: &str, parts: &[Vec<u8>]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("caute-gateway-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, parts.concat()).unwrap();
        path
    }

    fn ftyp() -> Vec<u8> {
        boxed(b"ftyp", b"M4A \0\0\0\0isomM4A ")
    }

    #[test]
    fn the_length_is_read_from_the_movie_header_wherever_it_stands() {
        // The header before the data, as a recorder that finishes its file writes it.
        let front = file("front.m4a", &[ftyp(), boxed(b"moov", &[boxed(b"udta", &[0; 12]), mvhd(0, 1000, 3500)].concat()), boxed(b"mdat", &[7; 64])]);
        assert_eq!(mp4_seconds(&front), Some(3.5));
        // After the data, as most recorders leave it; with 64-bit times.
        let back = file("back.m4a", &[ftyp(), boxed(b"free", &[]), boxed(b"mdat", &[7; 300]), boxed(b"moov", &mvhd(1, 44_100, 44_100 * 125))]);
        assert_eq!(mp4_seconds(&back), Some(125.0));
        assert_eq!(voice_seconds(&back), Some(125));
        assert_eq!(voice_seconds(&front), Some(4), "3.5 s rounds to 4");
    }

    #[test]
    fn what_is_not_a_usable_mp4_has_no_length() {
        assert_eq!(mp4_seconds(&file("text.m4a", &[b"this is not a sound".to_vec()])), None);
        assert_eq!(mp4_seconds(&file("empty.m4a", &[])), None);
        assert_eq!(mp4_seconds(&file("headless.m4a", &[ftyp(), boxed(b"mdat", &[1; 20])])), None);
        assert_eq!(mp4_seconds(&file("noscale.m4a", &[ftyp(), boxed(b"moov", &mvhd(0, 0, 100))])), None);
        assert_eq!(mp4_seconds(&file("unknown.m4a", &[ftyp(), boxed(b"moov", &mvhd(0, 1000, u64::from(u32::MAX)))])), None);
        // A box that claims more than the file holds ends the search.
        let mut cut = [ftyp(), boxed(b"moov", &mvhd(0, 1000, 2000))].concat();
        cut.truncate(cut.len() - 30);
        assert_eq!(mp4_seconds(&file("cut.m4a", &[cut])), None);
        assert_eq!(mp4_seconds(Path::new("/nonexistent/file.m4a")), None);
    }

    #[test]
    fn a_voice_message_is_a_short_m4a() {
        let moov = |seconds: u64| boxed(b"moov", &mvhd(0, 1000, seconds * 1000));
        assert_eq!(voice_seconds(&file("ok.M4A", &[ftyp(), moov(300)])), Some(300));
        assert_eq!(voice_seconds(&file("long.m4a", &[ftyp(), moov(301)])), None, "longer than the classic app sends");
        assert_eq!(voice_seconds(&file("song.mp4", &[ftyp(), moov(10)])), None, "only m4a is taken for a voice message");
        assert_eq!(voice_seconds(&file("tiny.m4a", &[ftyp(), boxed(b"moov", &mvhd(0, 1000, 200))])), Some(1));
        assert_eq!(whole_seconds(0.2), 1);
    }
}
