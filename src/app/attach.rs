//! Several files attached at once: how they are split into sends.
//!
//! Pure, so the grouping rules are unit-tested without a network.

use std::ops::Range;

use crate::net::UploadKind;

/// Telegram's album limit (`messages.sendMultiMedia`).
pub const ALBUM_MAX: usize = 10;

/// How many files the preview holds at most; more are refused with a toast.
pub const MAX_PENDING: usize = 50;

/// Photos and videos can share an album; everything else is sent alone
/// (a GIF never goes in an album, and a "send as file" item is a document).
pub fn albumable(kind: &UploadKind) -> bool {
    matches!(kind, UploadKind::Photo { .. } | UploadKind::Video(_))
}

/// Split the files, in order, into sends: runs of consecutive photos and
/// videos become albums of up to [`ALBUM_MAX`], every other file (and a run
/// of one) is its own message. The ranges cover `0..kinds.len()` in order.
pub fn batches(kinds: &[UploadKind]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < kinds.len() {
        let mut end = i + 1;
        if albumable(&kinds[i]) {
            while end < kinds.len() && end - i < ALBUM_MAX && albumable(&kinds[end]) {
                end += 1;
            }
        }
        out.push(i..end);
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::VideoInfo;

    const P: UploadKind = UploadKind::Photo {
        width: 1,
        height: 1,
    };
    const D: UploadKind = UploadKind::Document;
    const V: UploadKind = UploadKind::Video(VideoInfo {
        mime: "video/mp4",
        duration_ms: 0,
        width: 0,
        height: 0,
        streaming: false,
    });

    #[test]
    fn photos_and_videos_share_an_album_other_files_go_alone() {
        assert_eq!(batches(&[P, V, P, D, P]), vec![0..3, 3..4, 4..5]);
        assert_eq!(batches(&[D, D]), vec![0..1, 1..2]);
        assert_eq!(batches(&[UploadKind::Animation, P]), vec![0..1, 1..2]);
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn albums_are_split_at_the_telegram_limit() {
        let kinds = vec![P; ALBUM_MAX * 2 + 1];
        let b = batches(&kinds);
        assert_eq!(b.len(), 3);
        assert!(b.iter().all(|r| r.len() <= ALBUM_MAX));
        assert_eq!(b.last().map(|r| r.end), Some(kinds.len()));
    }
}
