//! Pictures in a journal: copied into one folder in the vault, and linked to from each page by a
//! path from that page's own folder.

use crate::vfs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use jiff::ZonedDateTime;

/// The folder in the vault that every picture is copied into.
pub const FOLDER: &str = "Attachments";

/// The extensions of pictures that can be pasted or dropped.
const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

pub fn is_picture_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Copies a picture into `dir` under a new name from the time, and returns where it went. `write`
/// puts the bytes there.
pub fn store(dir: &Path, ext: &str, write: impl FnOnce(&Path) -> std::io::Result<()>) -> std::io::Result<PathBuf> {
    crate::vfs::create_dir_all(dir)?;
    let stamp = ZonedDateTime::now().strftime("%Y-%m-%d-%H%M%S").to_string();
    let names = std::iter::once(stamp.clone()).chain((2..).map(|n| format!("{stamp}-{n}")));
    let to = names.map(|n| dir.join(format!("{n}.{ext}"))).find(|p| !crate::vfs::exists(p)).expect("a name nobody has used");
    write(&to)?;
    Ok(to)
}

/// `path` as a link from the folder `from`: `../` for each step up, then down to it. Spaces are
/// written `%20` and `%` itself `%25`, as a link can't hold a space and a name may hold a `%`.
pub fn link(from: &Path, to: &Path) -> String {
    let (from, to) = (std::path::absolute(from).unwrap_or(from.into()), std::path::absolute(to).unwrap_or(to.into()));
    let common = from.components().zip(to.components()).take_while(|(a, b)| a == b).count();
    let mut parts = vec!["..".to_owned(); from.components().count() - common];
    parts.extend(to.components().skip(common).map(|c| c.as_os_str().to_string_lossy().into_owned()));
    parts.join("/").replace('%', "%25").replace(' ', "%20")
}

/// Where a link in a page goes, from the folder the page is in.
pub fn resolve(from: &Path, src: &str) -> PathBuf {
    from.join(src.replace("%20", " ").replace("%25", "%"))
}

/// How many pixels wide and tall a picture is, read from its header without decoding it. `None`
/// for a format this doesn't read.
pub fn size(path: &Path) -> Option<[u32; 2]> {
    let mut file = BufReader::new(File::open(path).ok()?);
    let mut head = Vec::with_capacity(32);
    file.by_ref().take(32).read_to_end(&mut head).ok()?;
    let le = |b: &[u8]| u32::from(b[0]) | u32::from(b[1]) << 8;
    let le24 = |b: &[u8]| le(b) | u32::from(b[2]) << 16;
    if head.starts_with(b"\x89PNG\r\n\x1a\n") && head.len() >= 24 {
        let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        return Some([be(&head[16..20]), be(&head[20..24])]);
    }
    if head.starts_with(b"GIF8") && head.len() >= 10 {
        return Some([le(&head[6..8]), le(&head[8..10])]);
    }
    if head.starts_with(b"\xff\xd8") {
        file.seek(SeekFrom::Start(2)).ok()?;
        return jpeg_size(&mut file);
    }
    if head.starts_with(b"RIFF") && head.len() >= 30 && &head[8..12] == b"WEBP" {
        return match &head[12..16] {
            // Lossy: a frame with its own start code, and 14 bits of size each.
            b"VP8 " if head[23..26] == [0x9d, 0x01, 0x2a] => Some([le(&head[26..28]) & 0x3fff, le(&head[28..30]) & 0x3fff]),
            // Lossless: the size is packed into four bytes after a signature byte.
            b"VP8L" if head[20] == 0x2f => {
                let bits = u32::from_le_bytes([head[21], head[22], head[23], head[24]]);
                Some([(bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1])
            }
            // Extended: the canvas size, less one, in 24 bits each.
            b"VP8X" => Some([le24(&head[24..27]) + 1, le24(&head[27..30]) + 1]),
            _ => None,
        };
    }
    None
}

/// Walks a JPEG's segments to the one that gives its size.
fn jpeg_size(file: &mut impl Read) -> Option<[u32; 2]> {
    let mut byte = [0u8; 1];
    let mut two = [0u8; 2];
    loop {
        // Each segment starts with 0xFF, and any number of them may be padding.
        file.read_exact(&mut byte).ok()?;
        if byte[0] != 0xff {
            return None;
        }
        file.read_exact(&mut byte).ok()?;
        let marker = byte[0];
        if marker == 0xff {
            // Padding before the marker.
            file.read_exact(&mut byte).ok()?;
            continue;
        }
        // Markers that stand alone, without a length.
        if matches!(marker, 0x01 | 0xd0..=0xd9) {
            continue;
        }
        file.read_exact(&mut two).ok()?;
        let len = u16::from_be_bytes(two) as usize;
        let is_frame = (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        if is_frame {
            // Precision, then height and width.
            let mut dims = [0u8; 5];
            file.read_exact(&mut dims).ok()?;
            let height = u16::from_be_bytes([dims[1], dims[2]]);
            let width = u16::from_be_bytes([dims[3], dims[4]]);
            return Some([u32::from(width), u32::from(height)]);
        }
        // Skip the rest of this segment: its length counts itself.
        let mut skip = vec![0u8; len.checked_sub(2)?];
        file.read_exact(&mut skip).ok()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_go_up_then_down() {
        let vault = Path::new("/home/me/Journal");
        assert_eq!(link(vault, &vault.join("Attachments/a.png")), "Attachments/a.png");
        assert_eq!(link(&vault.join("Notes/Work"), &vault.join("Attachments/a.png")), "../../Attachments/a.png");
        assert_eq!(link(&vault.join("Notes"), &vault.join("Attachments/a.png")), "../Attachments/a.png");
        assert_eq!(link(Path::new("/elsewhere"), &Path::new("/home/me/My Journal").join("Attachments/a.png")), "../home/me/My%20Journal/Attachments/a.png");
        assert_eq!(resolve(Path::new("/x/Notes"), "../Attachments/a%20b.png"), Path::new("/x/Notes/../Attachments/a b.png"));
        // A literal `%20` (or `%`) in a name round-trips instead of becoming a space.
        let pct = vault.join("Attachments/a%20b%c.png");
        assert_eq!(resolve(&vault.join("Notes"), &link(&vault.join("Notes"), &pct)), Path::new("/home/me/Journal/Notes/../Attachments/a%20b%c.png"));
    }

    #[test]
    fn sizes_come_from_headers() {
        let dir = std::env::temp_dir().join(format!("whorl-picture-sizes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        // A 3 × 2 PNG, from its header alone: the rest of it isn't needed.
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 0, 3, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
        assert_eq!(size(&file("a.png", &png)), Some([3, 2]));
        let mut gif = b"GIF89a".to_vec();
        gif.extend([7, 0, 5, 0]);
        assert_eq!(size(&file("a.gif", &gif)), Some([7, 5]));
        // A JPEG with an APP0 segment before its frame header.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 6, 1, 2, 3, 4];
        jpeg.extend([0xff, 0xc0, 0, 11, 8, 0, 9, 0, 16, 1, 1, 0x11, 0]);
        assert_eq!(size(&file("a.jpg", &jpeg)), Some([16, 9]));
        // Cut short, every header is simply not a picture this reads.
        assert_eq!(size(&file("short.png", &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..10])), None);
        assert_eq!(size(&file("short.gif", b"GIF89a\x07")), None);
        assert_eq!(size(&file("short.webp", b"RIFF\0\0\0\0WEBPVP8 ")), None);
        // A JPEG whose segment claims less than its own length field, and one that just ends.
        assert_eq!(size(&file("bad.jpg", &[0xff, 0xd8, 0xff, 0xe0, 0, 1, 9, 9])), None);
        assert_eq!(size(&file("end.jpg", &[0xff, 0xd8, 0xff, 0xe0, 0, 16, 1, 2])), None);
        // Not a picture this reads.
        assert_eq!(size(&file("a.bin", b"hello, world, not a picture at all")), None);
        assert_eq!(size(&dir.join("missing.png")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
