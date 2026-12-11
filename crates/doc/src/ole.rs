//! The picture inside an OLE2FRAME's data: a compound file whose `CONTENTS` stream holds a device
//! independent bitmap (what AutoCAD stores for a picture pasted with Ctrl+V). The data is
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

/// The picture of an OLE object whose data is `data` (its 310 groups' bytes) as a BMP file, when it
/// holds a bitmap; `None` for any other content (a metafile, a document).
pub fn bitmap_file(data: &[u8]) -> Option<Vec<u8>> {
    let contents = stream(data, "CONTENTS")?;
    if contents.starts_with(b"BM") {
        return Some(contents);
    }
    // A DIB has no file header: the shared codecs put one on it (and the colour masks a clipboard DIB leaves out), and
    // whether the pixels are there is the decoder's to say.
    let bmp = bmp_probe::dib_to_bmp(&bmp_probe::dib_layout(contents)).ok()?;
    bmp_probe::is_supported_header(&bmp).then_some(bmp)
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
}
