//! The picture inside an OLE2FRAME's data: a compound file whose `CONTENTS` stream holds a device
//! independent bitmap (what AutoCAD stores for a picture pasted with Ctrl+V); a bitmap that a program keeps in the
//! presentation or in its native data (Paint) is read too. The data is
//! hostile input; the compound file is read by `craft-cfb`, which bounds every chain and count.

use craft_cfb::{CompoundFile, Limits, SIGNATURE};
use craft_image_codecs::bmp_probe;

/// Where the compound file may start: the OLE data has a short header of its own before it.
const SEARCH: usize = 512;
/// Most bytes read for the stream (the bitmap): larger than any picture worth pasting.
const MAX_STREAM: u64 = 128 << 20;
/// The most directory entries a picture's compound file may have (it holds one stream or so).
const MAX_ENTRIES: usize = 4096;

/// The stream `name` of the compound file in `data` (found within the first bytes: the OLE data
/// has a header of its own before it).
fn stream(data: &[u8], name: &str) -> Option<Vec<u8>> {
    let limits = Limits { max_stream_size: MAX_STREAM, max_dir_entries: MAX_ENTRIES };
    // The first place in the first bytes where a signature starts a file that reads: the bytes before it (the frame's
    // corners, doubles that can spell the signature) are not taken for the file.
    (0..data.len().min(SEARCH))
        .filter(|&i| data.get(i..i + 8) == Some(&SIGNATURE[..]))
        .find_map(|start| CompoundFile::open_with(data.get(start..)?, limits).ok()?.read_path_capped(name, MAX_STREAM).ok())
}

/// The presentation streams of an object: the picture a program keeps for showing it, in either of the two names writers
/// give it.
const PRESENTATIONS: [&str; 2] = ["\u{2}OlePres000", "\u{1}OlePres000"];
/// The stream a program that does not know the object's class (Paint, for one) keeps its data in: a size, then the data.
const NATIVE: &str = "\u{1}Ole10Native";
/// The clipboard format of a device independent bitmap.
const CF_DIB: u32 = 8;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The picture in a presentation stream and its clipboard format: the format (a marker word first), the target device (a
/// size, 4 for none), the aspect, index, flags, reserved word, width and height, then the size of the picture and the
/// picture.
fn presentation(s: &[u8]) -> Option<(u32, &[u8])> {
    if u32_at(s, 0)? != u32::MAX {
        return None;
    }
    let format = u32_at(s, 4)?;
    let device = usize::try_from(u32_at(s, 8)?).ok().filter(|d| *d >= 4 && *d <= 4096)?;
    let size_at = 8usize.checked_add(device)?.checked_add(24)?;
    let size = usize::try_from(u32_at(s, size_at)?).ok()?;
    Some((format, s.get(size_at.checked_add(4)?..size_at.checked_add(4)?.checked_add(size)?)?))
}

/// A BMP file from the bytes of a bitmap: a file as it is, or a DIB (no file header) with one put on it.
fn bmp_of(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(b"BM") {
        return Some(bytes.to_vec());
    }
    // The shared codecs put the file header on a DIB (and the colour masks a clipboard DIB leaves out), and whether the
    // pixels are there is the decoder's to say.
    let bmp = bmp_probe::dib_to_bmp(&bmp_probe::dib_layout(bytes.to_vec())).ok()?;
    bmp_probe::is_supported_header(&bmp).then_some(bmp)
}

/// The picture of an OLE object whose data is `data` (its 310 groups' bytes) as a BMP file, when it
/// holds a bitmap, whatever the object's class: in `CONTENTS`, in a CF_DIB `OlePres000` presentation, or as a BMP in
/// `Ole10Native`. `None` when there is none (a metafile or document presentation without one stays the frame only).
/// It is looked for in `CONTENTS`, then in the
/// presentation (a DIB), then in the native data (a bitmap file, the way Paint stores one).
pub fn bitmap_file(data: &[u8]) -> Option<Vec<u8>> {
    stream(data, "CONTENTS")
        .and_then(|contents| bmp_of(&contents))
        .or_else(|| {
            PRESENTATIONS.iter().find_map(|name| {
                let s = stream(data, name)?;
                let (format, picture) = presentation(&s)?;
                if format == CF_DIB { bmp_of(picture) } else { None }
            })
        })
        .or_else(|| {
            let native = stream(data, NATIVE)?;
            // A size, then that many bytes; a writer that gets the size wrong still has the file after it.
            let file = native.get(4..)?;
            let size = usize::try_from(u32_at(&native, 0)?).ok().filter(|s| *s <= file.len()).unwrap_or(file.len());
            let file = &file[..size];
            file.starts_with(b"BM").then(|| bmp_of(file)).flatten()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_cfb::{Version, write_streams};

    /// OLE object data: a header of its own, then a compound file with `contents` as its `CONTENTS`.
    fn ole(contents: &[u8]) -> Vec<u8> {
        let mut data = vec![0x80, 0x55];
        data.resize(100, 0);
        data.extend(write_streams(Version::V3, &[("CONTENTS", contents)]).expect("a compound file"));
        data
    }

    fn dib(w: u32, h: u32) -> Vec<u8> {
        let row = (w * 3).div_ceil(4) * 4;
        let mut b = Vec::new();
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&[0; 24]);
        for y in 0..h {
            let mut r = vec![0u8; row as usize];
            for x in 0..w {
                // Blue, green, red: the bottom row (the first stored) is red.
                let px = if y == 0 { [0, 0, 255] } else { [255, 0, 0] };
                r[(x * 3) as usize..(x * 3 + 3) as usize].copy_from_slice(&px);
            }
            b.extend_from_slice(&r);
        }
        b
    }

    #[test]
    fn a_stream_in_the_mini_stream_and_one_in_the_file_both_come_back_whole() {
        let small = dib(4, 3);
        assert!(small.len() < 4096);
        assert_eq!(stream(&ole(&small), "CONTENTS"), Some(small));
        let big = dib(40, 40);
        assert!(big.len() >= 4096);
        assert_eq!(stream(&ole(&big), "CONTENTS"), Some(big));
    }

    #[test]
    fn the_stream_name_is_matched_without_regard_to_case() {
        let small = dib(4, 3);
        assert_eq!(stream(&ole(&small), "contents"), Some(small));
    }

    #[test]
    fn a_dib_becomes_a_bmp_file_with_the_pixels_where_the_header_says() {
        let file = bitmap_file(&ole(&dib(4, 3))).expect("a bitmap");
        assert_eq!(&file[..2], b"BM");
        // The pixel data starts after the file header, the info header and no colour table.
        assert_eq!(u32::from_le_bytes(file[10..14].try_into().unwrap()), 14 + 40);
        assert_eq!(file.len(), 14 + dib(4, 3).len());
    }

    /// A frame's corner doubles can spell the compound file signature: the real file after them is still found.
    #[test]
    fn corner_bytes_that_spell_the_signature_do_not_hide_the_file() {
        let mut data = ole(&dib(4, 3));
        data[2..10].copy_from_slice(&SIGNATURE);
        assert_eq!(stream(&data, "CONTENTS"), Some(dib(4, 3)));
    }

    #[test]
    fn data_that_is_not_a_picture_gives_none_and_never_panics() {
        assert_eq!(bitmap_file(&[]), None);
        assert_eq!(bitmap_file(&[0x80, 0x55, 1, 2, 3]), None);
        // A stream that starts with neither BM nor a plausible header.
        assert_eq!(bitmap_file(&ole(&[7u8; 100])), None);
        // Cut short at every length: the stream is not found or not whole, never a crash.
        let full = ole(&dib(40, 40));
        for n in (0..full.len()).step_by(37) {
            assert_eq!(bitmap_file(&full[..n]), None, "cut at {n} of {}", full.len());
        }
        assert_eq!(bitmap_file(&full[..full.len() - 600]), None);
    }
    /// OLE object data with the given streams.
    fn ole_streams(streams: &[(&str, &[u8])]) -> Vec<u8> {
        let mut data = vec![0x80, 0x55];
        data.resize(100, 0);
        data.extend(write_streams(Version::V3, streams).expect("a compound file"));
        data
    }

    /// A presentation stream of `format` holding `picture`, as AutoCAD writes it (no target device).
    fn presentation_of(format: u32, picture: &[u8]) -> Vec<u8> {
        let mut s = Vec::new();
        for w in [u32::MAX, format, 4, 1, u32::MAX, 0, 0, 100, 100, u32::try_from(picture.len()).unwrap()] {
            s.extend_from_slice(&w.to_le_bytes());
        }
        s.extend_from_slice(picture);
        s
    }

    #[test]
    fn a_bitmap_kept_only_in_the_presentation_is_found_under_either_name() {
        let expected = bitmap_file(&ole(&dib(4, 3))).expect("a bitmap");
        let s = presentation_of(8, &dib(4, 3));
        for name in ["\u{2}OlePres000", "\u{1}OlePres000"] {
            assert_eq!(bitmap_file(&ole_streams(&[(name, &s)])).as_ref(), Some(&expected), "{name:?}");
        }
        // A picture of another format is not a bitmap, and a contents stream that is none does not hide the presentation.
        assert_eq!(bitmap_file(&ole_streams(&[("\u{2}OlePres000", &presentation_of(3, &dib(4, 3)))])), None);
        assert_eq!(bitmap_file(&ole_streams(&[("CONTENTS", &[7u8; 100]), ("\u{2}OlePres000", &s)])), Some(expected));
    }

    #[test]
    fn a_bitmap_file_in_the_native_data_is_found_and_other_native_data_is_not() {
        let file = bitmap_file(&ole(&dib(4, 3))).expect("a bitmap");
        let native = |size: u32, body: &[u8]| [size.to_le_bytes().to_vec(), body.to_vec()].concat();
        let right = native(u32::try_from(file.len()).unwrap(), &file);
        assert_eq!(bitmap_file(&ole_streams(&[("\u{1}Ole10Native", &right)])), Some(file.clone()));
        // A size that is wrong still leaves the file after it.
        let wrong = native(u32::MAX, &file);
        assert_eq!(bitmap_file(&ole_streams(&[("\u{1}Ole10Native", &wrong)])), Some(file));
        assert_eq!(bitmap_file(&ole_streams(&[("\u{1}Ole10Native", &native(10, &[7u8; 10]))])), None);
    }
}
