//! How a local file is sent: as a photo, video, animation, audio or plain
//! file. Decided from the file's first bytes (magic numbers), with the
//! extension only as a tie-breaker, so a renamed file still goes the right
//! way and anything unknown or outside Telegram's limits stays a document.
//!
//! Durations and sizes come from cheap header reads (MP4 `moov`, FLAC
//! STREAMINFO, the last Ogg page, MP3 Xing/VBRI or the CBR bitrate); no
//! decoder is involved. Pure parsing is unit-tested; [`classify`] does the
//! (blocking) file reads.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::net::{AudioInfo, UploadKind, VideoInfo};

/// Telegram refuses compressed photos above 10 MB ...
pub const MAX_PHOTO_UPLOAD_BYTES: u64 = 10 * 1024 * 1024;
/// ... whose width + height exceed 10000 ...
pub const MAX_PHOTO_SIDES: u32 = 10_000;
/// ... or whose sides differ by more than 20:1.
pub const MAX_PHOTO_RATIO: u32 = 20;

/// Bytes read from the start of the file (EXIF blocks before a JPEG's SOF
/// can take up to 64 KiB).
const HEAD: usize = 256 * 1024;
/// Bytes read from the end of an Ogg file to find the last page.
const OGG_TAIL: u64 = 64 * 1024;
/// A `moov` box bigger than this is not read (duration stays unknown).
const MAX_MOOV: u64 = 32 * 1024 * 1024;

/// The container / codec family recognised from the first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png {
        animated: bool,
    },
    WebP {
        animated: bool,
    },
    Gif,
    /// ISO base media (`ftyp`): MP4, M4V, MOV, M4A.
    IsoMedia(IsoBrand),
    Mp3,
    Ogg(OggCodec),
    Flac,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsoBrand {
    Mp4,
    QuickTime,
    /// M4A / M4B: audio-only by brand.
    Audio,
    /// HEIF / AVIF still images: not videos.
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OggCodec {
    Opus,
    Vorbis,
    Flac,
    Other,
}

/// Decide how to send `path`. Any read error leaves it a document.
pub fn classify(path: &Path) -> UploadKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match File::open(path) {
        Ok(mut f) => classify_file(&mut f, &ext).unwrap_or(UploadKind::Document),
        Err(_) => UploadKind::Document,
    }
}

fn classify_file(f: &mut File, ext: &str) -> std::io::Result<UploadKind> {
    let size = f.metadata()?.len();
    let mut head = Vec::with_capacity(HEAD.min(usize::try_from(size).unwrap_or(HEAD)));
    f.by_ref().take(HEAD as u64).read_to_end(&mut head)?;
    let kind = match sniff(&head, ext) {
        Format::Jpeg | Format::Png { animated: false } | Format::WebP { animated: false } => {
            match image_size(&head) {
                Some((width, height)) if photo_fits(width, height, size) => {
                    UploadKind::Photo { width, height }
                }
                _ => UploadKind::Document,
            }
        }
        Format::Gif => UploadKind::Animation,
        Format::IsoMedia(IsoBrand::Image) => UploadKind::Document,
        Format::IsoMedia(brand) => {
            let info = mp4_info(f, size).unwrap_or_default();
            iso_kind(brand, &info)
        }
        Format::Mp3 => UploadKind::Audio(AudioInfo {
            mime: "audio/mpeg",
            duration_ms: mp3_duration_ms(&head, size).unwrap_or(0),
        }),
        Format::Flac => UploadKind::Audio(AudioInfo {
            mime: "audio/flac",
            duration_ms: flac_duration_ms(&head).unwrap_or(0),
        }),
        Format::Ogg(OggCodec::Other) => UploadKind::Document,
        Format::Ogg(codec) => {
            let tail_at = size.saturating_sub(OGG_TAIL);
            f.seek(SeekFrom::Start(tail_at))?;
            let mut tail = Vec::new();
            f.by_ref().take(OGG_TAIL).read_to_end(&mut tail)?;
            UploadKind::Audio(AudioInfo {
                mime: "audio/ogg",
                duration_ms: ogg_duration_ms(&head, &tail, codec).unwrap_or(0),
            })
        }
        Format::Png { animated: true } | Format::WebP { animated: true } | Format::Unknown => {
            UploadKind::Document
        }
    };
    Ok(kind)
}

/// Telegram's limits for compressed photos.
pub fn photo_fits(width: u32, height: u32, size: u64) -> bool {
    let (long, short) = (width.max(height), width.min(height));
    size <= MAX_PHOTO_UPLOAD_BYTES
        && short > 0
        && width.saturating_add(height) <= MAX_PHOTO_SIDES
        && long <= short.saturating_mul(MAX_PHOTO_RATIO)
}

/// Recognise the format from the first bytes; `ext` (lower case) only
/// settles a bare MP3 frame sync, which is too weak a signal on its own.
pub fn sniff(b: &[u8], ext: &str) -> Format {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Format::Jpeg;
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Format::Png {
            animated: png_is_animated(b),
        };
    }
    if b.len() >= 16 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        // VP8X header flags: bit 1 = animation.
        let animated = &b[12..16] == b"VP8X" && b.get(20).is_some_and(|f| f & 0x02 != 0);
        return Format::WebP { animated };
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Format::Gif;
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        return Format::IsoMedia(iso_brand(b));
    }
    if b.starts_with(b"fLaC") {
        return Format::Flac;
    }
    if b.starts_with(b"OggS") {
        return Format::Ogg(ogg_codec(b));
    }
    if b.starts_with(b"ID3") {
        // ID3 tags are (almost) only put in front of MP3s.
        return Format::Mp3;
    }
    if ext == "mp3" && mp3_frame(b, 0).is_some() {
        return Format::Mp3;
    }
    Format::Unknown
}

/// An APNG has an `acTL` chunk before its first `IDAT`.
fn png_is_animated(b: &[u8]) -> bool {
    let mut i = 8;
    while i + 8 <= b.len() {
        let len = be_u32(b, i).map_or(0, |n| n as usize);
        match &b[i + 4..i + 8] {
            b"acTL" => return true,
            b"IDAT" => return false,
            _ => {}
        }
        i = i.saturating_add(12).saturating_add(len);
    }
    false
}

fn iso_brand(b: &[u8]) -> IsoBrand {
    // Major brand, then the compatible brands of the `ftyp` box.
    let ftyp_len = be_u32(b, 0).map_or(16, |n| n as usize).clamp(16, 256);
    let brands: Vec<&[u8]> = std::iter::once(&b[8..12])
        .chain(
            b.get(16..ftyp_len.min(b.len()))
                .unwrap_or_default()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| c.as_slice()),
        )
        .collect();
    let major = brands[0];
    let image = |x: &[u8]| {
        matches!(
            x,
            b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"mif1" | b"msf1" | b"avif" | b"avis"
        )
    };
    if image(major) {
        IsoBrand::Image
    } else if matches!(major, b"M4A " | b"M4B " | b"M4P ") {
        IsoBrand::Audio
    } else if major == b"qt  " {
        IsoBrand::QuickTime
    } else {
        IsoBrand::Mp4
    }
}

fn ogg_codec(b: &[u8]) -> OggCodec {
    // First page: 27-byte header, segment table, then the first packet.
    let Some(&segments) = b.get(26) else {
        return OggCodec::Other;
    };
    let packet = b.get(27 + usize::from(segments)..).unwrap_or_default();
    if packet.starts_with(b"OpusHead") {
        OggCodec::Opus
    } else if packet.starts_with(b"\x01vorbis") {
        OggCodec::Vorbis
    } else if packet.starts_with(b"\x7fFLAC") {
        OggCodec::Flac
    } else {
        OggCodec::Other
    }
}

/// Pixel size of a JPEG, PNG or WebP from its header.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return webp_size(b);
    }
    crate::app::state::image_dimensions(b)
}

fn webp_size(b: &[u8]) -> Option<(u32, u32)> {
    let le24 = |i: usize| -> Option<u32> {
        let x = b.get(i..i + 3)?;
        Some(u32::from(x[0]) | u32::from(x[1]) << 8 | u32::from(x[2]) << 16)
    };
    match b.get(12..16)? {
        // Canvas size minus one, 24 bits each.
        b"VP8X" => Some((le24(24)? + 1, le24(27)? + 1)),
        // Lossy: key frame start code, then 14-bit sizes.
        b"VP8 " => {
            if b.get(23..26)? != [0x9D, 0x01, 0x2A] {
                return None;
            }
            let w = u32::from(u16::from_le_bytes([*b.get(26)?, *b.get(27)?]) & 0x3FFF);
            let h = u32::from(u16::from_le_bytes([*b.get(28)?, *b.get(29)?]) & 0x3FFF);
            Some((w, h))
        }
        // Lossless: signature 0x2F, then 14-bit sizes minus one.
        b"VP8L" => {
            if *b.get(20)? != 0x2F {
                return None;
            }
            let bits = u32::from_le_bytes([*b.get(21)?, *b.get(22)?, *b.get(23)?, *b.get(24)?]);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        _ => None,
    }
}

// ------------------------------------------------------------------ MP4

/// What the `moov` box says.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Mp4Info {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
    /// `moov` comes before `mdat`.
    pub fast_start: bool,
}

fn iso_kind(brand: IsoBrand, info: &Mp4Info) -> UploadKind {
    let audio_only = brand == IsoBrand::Audio || (info.has_audio && !info.has_video);
    if audio_only {
        return UploadKind::Audio(AudioInfo {
            mime: "audio/mp4",
            duration_ms: info.duration_ms,
        });
    }
    UploadKind::Video(VideoInfo {
        mime: if brand == IsoBrand::QuickTime {
            "video/quicktime"
        } else {
            "video/mp4"
        },
        duration_ms: info.duration_ms,
        width: info.width,
        height: info.height,
        streaming: info.fast_start,
    })
}

/// Walk the top-level boxes (seeking past the media data) and parse `moov`.
fn mp4_info<R: Read + Seek>(r: &mut R, size: u64) -> Option<Mp4Info> {
    let mut at = 0u64;
    let mut mdat_seen = false;
    while at + 8 <= size {
        r.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        r.read_exact(&mut h[..8]).ok()?;
        let mut len = u64::from(be_u32(&h, 0)?);
        let header = if len == 1 {
            r.read_exact(&mut h[8..16]).ok()?;
            len = u64::from_be_bytes(h[8..16].try_into().ok()?);
            16
        } else {
            8
        };
        if len == 0 {
            len = size - at;
        }
        if len < header {
            return None;
        }
        match &h[4..8] {
            b"mdat" => mdat_seen = true,
            b"moov" => {
                let body = len - header;
                if body > MAX_MOOV {
                    return None;
                }
                let mut moov = vec![0u8; usize::try_from(body).ok()?];
                r.read_exact(&mut moov).ok()?;
                let mut info = parse_moov(&moov);
                info.fast_start = !mdat_seen;
                return Some(info);
            }
            _ => {}
        }
        at = at.checked_add(len)?;
    }
    None
}

/// Iterate the child boxes of `b`: (type, body).
fn boxes(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut i = 0usize;
    std::iter::from_fn(move || {
        let len = be_u32(b, i)? as usize;
        let kind = b.get(i + 4..i + 8)?;
        let (start, len) = match len {
            1 => {
                let l = usize::try_from(u64::from_be_bytes(b.get(i + 8..i + 16)?.try_into().ok()?))
                    .ok()?;
                (i + 16, l)
            }
            0 => (i + 8, b.len() - i),
            l => (i + 8, l),
        };
        let end = i.checked_add(len)?;
        let body = b.get(start..end)?;
        i = end;
        Some((kind, body))
    })
}

pub fn parse_moov(moov: &[u8]) -> Mp4Info {
    let mut info = Mp4Info::default();
    for (kind, body) in boxes(moov) {
        match kind {
            b"mvhd" => info.duration_ms = mvhd_duration_ms(body).unwrap_or(0),
            b"trak" => {
                let handler = boxes(body)
                    .find(|(k, _)| *k == b"mdia")
                    .and_then(|(_, mdia)| boxes(mdia).find(|(k, _)| *k == b"hdlr"))
                    .and_then(|(_, hdlr)| hdlr.get(8..12));
                match handler {
                    Some(b"vide") if !info.has_video => {
                        info.has_video = true;
                        if let Some((w, h)) = boxes(body)
                            .find(|(k, _)| *k == b"tkhd")
                            .and_then(|(_, t)| tkhd_size(t))
                        {
                            info.width = w;
                            info.height = h;
                        }
                    }
                    Some(b"soun") => info.has_audio = true,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    info
}

fn mvhd_duration_ms(b: &[u8]) -> Option<u64> {
    let (scale, duration) = if *b.first()? == 1 {
        (
            be_u32(b, 20)?,
            u64::from_be_bytes(b.get(24..32)?.try_into().ok()?),
        )
    } else {
        (be_u32(b, 12)?, u64::from(be_u32(b, 16)?))
    };
    (scale > 0 && duration != u64::MAX && duration != u64::from(u32::MAX))
        .then(|| duration.saturating_mul(1000) / u64::from(scale))
}

/// Display size from a track header (16.16 fixed point), swapped when the
/// matrix turns the picture by 90 degrees (phone videos).
fn tkhd_size(b: &[u8]) -> Option<(u32, u32)> {
    let base = if *b.first()? == 1 { 52 } else { 40 };
    let a = be_u32(b, base)? as i32;
    let bb = be_u32(b, base + 4)? as i32;
    let w = be_u32(b, base + 36)? >> 16;
    let h = be_u32(b, base + 40)? >> 16;
    Some(if a == 0 && bb != 0 { (h, w) } else { (w, h) })
}

// ---------------------------------------------------------------- audio

fn flac_duration_ms(b: &[u8]) -> Option<u64> {
    // "fLaC", then the STREAMINFO block (4-byte header + 34 bytes).
    if b.get(4)? & 0x7F != 0 {
        return None;
    }
    let s = b.get(8..26)?;
    let rate = u32::from(s[10]) << 12 | u32::from(s[11]) << 4 | u32::from(s[12]) >> 4;
    let total = u64::from(s[13] & 0x0F) << 32 | u64::from(be_u32(s, 14)?);
    (rate > 0 && total > 0).then(|| total * 1000 / u64::from(rate))
}

fn ogg_duration_ms(head: &[u8], tail: &[u8], codec: OggCodec) -> Option<u64> {
    let packet = head.get(27 + usize::from(*head.get(26)?)..)?;
    let (rate, skip) = match codec {
        // Opus granules always count 48 kHz samples, minus the pre-skip.
        OggCodec::Opus => (
            48_000,
            u64::from(u16::from_le_bytes([*packet.get(10)?, *packet.get(11)?])),
        ),
        OggCodec::Vorbis => (u32::from_le_bytes(packet.get(12..16)?.try_into().ok()?), 0),
        // Ogg FLAC: STREAMINFO follows the 13-byte mapping header.
        OggCodec::Flac => {
            let s = packet.get(17..)?;
            (
                u32::from(*s.get(10)?) << 12
                    | u32::from(*s.get(11)?) << 4
                    | u32::from(*s.get(12)?) >> 4,
                0,
            )
        }
        OggCodec::Other => return None,
    };
    let last = tail.windows(4).rposition(|w| w == b"OggS")?;
    let granule = u64::from_le_bytes(tail.get(last + 6..last + 14)?.try_into().ok()?);
    if rate == 0 || granule == u64::MAX {
        return None;
    }
    Some(granule.saturating_sub(skip) * 1000 / u64::from(rate))
}

/// An MPEG audio frame header at `i`: (bitrate kbps, sample rate,
/// samples per frame, side-info length).
fn mp3_frame(b: &[u8], i: usize) -> Option<(u32, u32, u32, usize)> {
    let h = b.get(i..i + 4)?;
    if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version = (h[1] >> 3) & 3; // 3 = MPEG1, 2 = MPEG2, 0 = MPEG2.5
    let layer = (h[1] >> 1) & 3; // 1 = Layer III
    if version == 1 || layer != 1 {
        return None;
    }
    let mpeg1 = version == 3;
    const V1: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let bitrate = *if mpeg1 { &V1 } else { &V2 }.get(usize::from(h[2] >> 4))?;
    let base = *[44_100u32, 48_000, 32_000].get(usize::from((h[2] >> 2) & 3))?;
    let rate = match version {
        3 => base,
        2 => base / 2,
        _ => base / 4,
    };
    let mono = h[3] >> 6 == 3;
    let side = match (mpeg1, mono) {
        (true, true) => 17,
        (true, false) => 32,
        (false, true) => 9,
        (false, false) => 17,
    };
    Some((bitrate, rate, if mpeg1 { 1152 } else { 576 }, side))
}

fn mp3_duration_ms(b: &[u8], size: u64) -> Option<u64> {
    let mut start = 0usize;
    if b.starts_with(b"ID3") {
        let s = b.get(6..10)?;
        let tag = s
            .iter()
            .fold(0usize, |acc, x| acc << 7 | usize::from(x & 0x7F));
        let footer = if b.get(5)? & 0x10 != 0 { 10 } else { 0 };
        start = 10 + tag + footer;
    }
    // The first frame, allowing for some padding after the tag.
    let first = (start..b.len().saturating_sub(4))
        .take(4096)
        .find(|&i| mp3_frame(b, i).is_some_and(|f| f.0 > 0))?;
    let (bitrate, rate, samples, side) = mp3_frame(b, first)?;
    // VBR files carry the frame count in a Xing/Info or VBRI header.
    let xing = first + 4 + side;
    let frames = match b.get(xing..xing + 4) {
        Some(b"Xing" | b"Info") if b.get(xing + 7)? & 1 != 0 => be_u32(b, xing + 8),
        _ if b.get(first + 36..first + 40) == Some(b"VBRI") => be_u32(b, first + 50),
        _ => None,
    };
    match frames {
        Some(n) if n > 0 => Some(u64::from(n) * u64::from(samples) * 1000 / u64::from(rate)),
        _ => {
            let audio = size.saturating_sub(first as u64);
            Some(audio * 8 / u64::from(bitrate))
        }
    }
}

fn be_u32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        b.get(i..i.checked_add(4)?)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        v
    }

    fn mvhd(scale: u32, duration: u32) -> Vec<u8> {
        let mut b = vec![0u8; 12];
        b.extend_from_slice(&scale.to_be_bytes());
        b.extend_from_slice(&duration.to_be_bytes());
        b.resize(100, 0);
        mp4_box(b"mvhd", &b)
    }

    fn trak(handler: &[u8; 4], w: u32, h: u32, rotated: bool) -> Vec<u8> {
        let mut t = vec![0u8; 40];
        let (a, b) = if rotated {
            (0, 0x0001_0000)
        } else {
            (0x0001_0000, 0)
        };
        t.extend_from_slice(&(a as u32).to_be_bytes());
        t.extend_from_slice(&(b as u32).to_be_bytes());
        t.resize(76, 0);
        t.extend_from_slice(&(w << 16).to_be_bytes());
        t.extend_from_slice(&(h << 16).to_be_bytes());
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(handler);
        hdlr.resize(24, 0);
        let mdia = mp4_box(b"mdia", &mp4_box(b"hdlr", &hdlr));
        let mut body = mp4_box(b"tkhd", &t);
        body.extend(mdia);
        mp4_box(b"trak", &body)
    }

    fn mp4(brand: &[u8; 4], moov_first: bool, video: bool) -> Vec<u8> {
        let mut ftyp = brand.to_vec();
        ftyp.extend_from_slice(&[0, 0, 2, 0]);
        ftyp.extend_from_slice(b"isommp41");
        let mut moov = mvhd(1000, 12_345);
        if video {
            moov.extend(trak(b"vide", 1920, 1080, true));
        }
        moov.extend(trak(b"soun", 0, 0, false));
        let moov = mp4_box(b"moov", &moov);
        let mdat = mp4_box(b"mdat", &[0u8; 64]);
        let mut v = mp4_box(b"ftyp", &ftyp);
        if moov_first {
            v.extend(moov);
            v.extend(mdat);
        } else {
            v.extend(mdat);
            v.extend(moov);
        }
        v
    }

    fn classify_bytes(bytes: &[u8], ext: &str) -> UploadKind {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("f.{ext}"));
        std::fs::write(&path, bytes).unwrap();
        classify(&path)
    }

    #[test]
    fn photos_by_content_within_limits() {
        assert_eq!(
            classify_bytes(&png(800, 600), "png"),
            UploadKind::Photo {
                width: 800,
                height: 600
            }
        );
        // Content wins over a wrong or missing extension.
        assert!(matches!(
            classify_bytes(&png(800, 600), "bin"),
            UploadKind::Photo { .. }
        ));
        // Too long (ratio > 20) or too big (w + h > 10000): a file.
        assert_eq!(classify_bytes(&png(4200, 200), "png"), UploadKind::Document);
        assert_eq!(
            classify_bytes(&png(6000, 5000), "png"),
            UploadKind::Document
        );
        assert!(!photo_fits(1000, 1000, MAX_PHOTO_UPLOAD_BYTES + 1));
        assert!(photo_fits(1000, 1000, MAX_PHOTO_UPLOAD_BYTES));
        // A .jpg that is not a picture is a file.
        assert_eq!(classify_bytes(b"hello", "jpg"), UploadKind::Document);
        // Animated PNG stays a file (a photo would lose the animation).
        let mut apng = png(10, 10);
        apng.extend_from_slice(&[0, 0, 0, 8]);
        apng.extend_from_slice(b"acTL");
        apng.extend_from_slice(&[0; 12]);
        assert_eq!(sniff(&apng, "png"), Format::Png { animated: true });
        assert_eq!(classify_bytes(&apng, "png"), UploadKind::Document);
    }

    #[test]
    fn webp_sizes_and_animation() {
        let mut lossy = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a".to_vec();
        lossy.extend_from_slice(&640u16.to_le_bytes());
        lossy.extend_from_slice(&480u16.to_le_bytes());
        assert_eq!(sniff(&lossy, ""), Format::WebP { animated: false });
        assert_eq!(image_size(&lossy), Some((640, 480)));

        let mut x = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
        x.extend_from_slice(&[0x02, 0, 0, 0]); // animation flag
        x.extend_from_slice(&[99, 0, 0, 49, 0, 0]);
        assert_eq!(sniff(&x, ""), Format::WebP { animated: true });
        assert_eq!(image_size(&x), Some((100, 50)));
        assert_eq!(classify_bytes(&x, "webp"), UploadKind::Document);

        let mut l = b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f".to_vec();
        l.extend_from_slice(&(299u32 | (199 << 14)).to_le_bytes());
        assert_eq!(image_size(&l), Some((300, 200)));
    }

    #[test]
    fn gif_is_an_animation() {
        assert_eq!(
            classify_bytes(b"GIF89a\x01\0\x01\0", "gif"),
            UploadKind::Animation
        );
        assert_eq!(
            classify_bytes(b"GIF87a\x01\0\x01\0", "dat"),
            UploadKind::Animation
        );
    }

    #[test]
    fn mp4_video_with_attributes() {
        let kind = classify_bytes(&mp4(b"isom", true, true), "mp4");
        assert_eq!(
            kind,
            UploadKind::Video(VideoInfo {
                mime: "video/mp4",
                duration_ms: 12_345,
                // Rotated phone video: portrait.
                width: 1080,
                height: 1920,
                streaming: true,
            })
        );
        // moov at the end: still a video, just not streamable.
        match classify_bytes(&mp4(b"mp42", false, true), "mp4") {
            UploadKind::Video(v) => assert!(!v.streaming && v.duration_ms == 12_345),
            other => panic!("{other:?}"),
        }
        match classify_bytes(&mp4(b"qt  ", true, true), "mov") {
            UploadKind::Video(v) => assert_eq!(v.mime, "video/quicktime"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn m4a_and_audio_only_mp4_are_audio() {
        let want = UploadKind::Audio(AudioInfo {
            mime: "audio/mp4",
            duration_ms: 12_345,
        });
        assert_eq!(classify_bytes(&mp4(b"M4A ", true, false), "m4a"), want);
        assert_eq!(classify_bytes(&mp4(b"isom", true, false), "mp4"), want);
    }

    #[test]
    fn heif_and_avif_are_not_videos() {
        let mut ftyp = b"heic".to_vec();
        ftyp.extend_from_slice(&[0; 4]);
        ftyp.extend_from_slice(b"mif1heic");
        assert_eq!(
            classify_bytes(&mp4_box(b"ftyp", &ftyp), "heic"),
            UploadKind::Document
        );
        let mut ftyp = b"avif".to_vec();
        ftyp.extend_from_slice(&[0; 4]);
        assert_eq!(
            sniff(&mp4_box(b"ftyp", &ftyp), "avif"),
            Format::IsoMedia(IsoBrand::Image)
        );
    }

    #[test]
    fn mp4_walk_tolerates_garbage() {
        let mut v = mp4_box(b"ftyp", b"isom\0\0\0\0");
        v.extend_from_slice(&[0, 0, 0, 3]); // box shorter than its header
        v.extend_from_slice(b"junk");
        let len = v.len() as u64;
        assert_eq!(mp4_info(&mut Cursor::new(v), len), None);
        // Still sent as a video, with unknown attributes.
        let mut v = mp4_box(b"ftyp", b"isom\0\0\0\0");
        v.extend_from_slice(&[0xFF; 32]);
        assert!(matches!(classify_bytes(&v, "mp4"), UploadKind::Video(_)));
    }

    #[test]
    fn mp3_duration_from_cbr_and_xing() {
        // MPEG1 Layer III, 128 kbps, 44.1 kHz, stereo.
        let frame = [0xFF, 0xFB, 0x90, 0x00];
        let mut cbr = b"ID3\x04\0\0\0\0\0\x0a".to_vec();
        cbr.extend_from_slice(&[0; 10]);
        cbr.extend_from_slice(&frame);
        cbr.resize(10 + 10 + 16_000, 0);
        // 16000 bytes at 128 kbps = 1 s.
        assert_eq!(
            classify_bytes(&cbr, "mp3"),
            UploadKind::Audio(AudioInfo {
                mime: "audio/mpeg",
                duration_ms: 1000
            })
        );
        // Xing header: 100 frames * 1152 / 44100 = 2612 ms.
        let mut vbr = frame.to_vec();
        vbr.extend_from_slice(&[0; 32]);
        vbr.extend_from_slice(b"Xing\0\0\0\x01");
        vbr.extend_from_slice(&100u32.to_be_bytes());
        vbr.resize(2000, 0);
        assert_eq!(mp3_duration_ms(&vbr, 2000), Some(2612));
        // A bare frame sync only counts with the .mp3 extension.
        assert_eq!(sniff(&vbr, "mp3"), Format::Mp3);
        assert_eq!(sniff(&vbr, "bin"), Format::Unknown);
    }

    #[test]
    fn flac_and_ogg_durations() {
        let mut flac = b"fLaC\x00\0\0\x22".to_vec();
        let mut info = [0u8; 34];
        // 44100 Hz (20 bits), 2 ch, 16 bit, 441000 samples.
        let rate: u32 = 44_100;
        info[10] = (rate >> 12) as u8;
        info[11] = (rate >> 4) as u8;
        info[12] = ((rate & 0xF) << 4) as u8 | (1 << 1);
        info[13] = 0xF0;
        info[14..18].copy_from_slice(&441_000u32.to_be_bytes());
        flac.extend_from_slice(&info);
        assert_eq!(
            classify_bytes(&flac, "flac"),
            UploadKind::Audio(AudioInfo {
                mime: "audio/flac",
                duration_ms: 10_000
            })
        );

        // Opus: pre-skip 312, last granule 48000 * 3 + 312 = 3 s.
        let page = |granule: u64, packet: &[u8]| {
            let mut p = b"OggS\0\x02".to_vec();
            p.extend_from_slice(&granule.to_le_bytes());
            p.extend_from_slice(&[0; 12]);
            p.push(1);
            p.push(packet.len() as u8);
            p.extend_from_slice(packet);
            p
        };
        let mut head = b"OpusHead\x01\x02".to_vec();
        head.extend_from_slice(&312u16.to_le_bytes());
        head.extend_from_slice(&[0; 7]);
        let mut ogg = page(0, &head);
        ogg.extend(page(48_000 * 3 + 312, &[1, 2, 3]));
        assert_eq!(sniff(&ogg, "ogg"), Format::Ogg(OggCodec::Opus));
        assert_eq!(
            classify_bytes(&ogg, "opus"),
            UploadKind::Audio(AudioInfo {
                mime: "audio/ogg",
                duration_ms: 3000
            })
        );
        // Ogg video (Theora) is a file.
        let theora = page(0, b"\x80theora");
        assert_eq!(classify_bytes(&theora, "ogv"), UploadKind::Document);
    }

    #[test]
    fn unknown_and_missing_files_are_documents() {
        assert_eq!(classify_bytes(b"%PDF-1.7", "pdf"), UploadKind::Document);
        assert_eq!(classify_bytes(b"", "mp4"), UploadKind::Document);
        assert_eq!(
            classify(Path::new("/nonexistent/ferrogram/x.jpg")),
            UploadKind::Document
        );
        // WebM / Matroska are not sent as videos (see the PR: Telegram
        // clients only stream MP4 / QuickTime inline).
        assert_eq!(
            classify_bytes(b"\x1a\x45\xdf\xa3", "webm"),
            UploadKind::Document
        );
    }
}
