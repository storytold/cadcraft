//! The picture inside an OLE2FRAME's data: a compound file whose `CONTENTS` stream holds a device
//! independent bitmap (what AutoCAD stores for a picture pasted with Ctrl+V). The data is
//! hostile input; the compound file is read by `craft-cfb`, which bounds every chain and count.

use craft_cfb::{CompoundFile, Limits, SIGNATURE};
use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, bmp_probe, encode};

/// Where the compound file may start: the OLE data has a short header of its own before it.
const SEARCH: usize = 512;
/// Most bytes read for the stream (the bitmap): larger than any picture worth pasting.
const MAX_STREAM: u64 = 128 << 20;
/// The most directory entries a picture's compound file may have (it holds one stream or so).
const MAX_ENTRIES: usize = 4096;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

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

/// The Enhanced Metafile of an OLE object whose data is `data`, when it holds one (what office
/// programs store for a pasted cell range or text); `None` for any other content.
pub fn emf_bytes(data: &[u8]) -> Option<Vec<u8>> {
    let contents = stream(data, "CONTENTS")?;
    // The metafile starts with its header record (type 1) and has " EMF" at offset 40; some
    // writers put a size field in front of it.
    let at = (0..contents.len().min(16))
        .find(|&i| contents.get(i..i + 4) == Some(&[1, 0, 0, 0][..]) && contents.get(i + 40..i + 44) == Some(&b" EMF"[..]))?;
    let emf = contents.get(at..)?;
    is_metafile(emf).then(|| emf.to_vec())
}

/// Whether `emf` is an Enhanced Metafile: its header record (type 1) is there whole, with the signature and the version
/// every metafile carries. A stream that only has the type and the signature in the right places is not one.
pub fn is_metafile(emf: &[u8]) -> bool {
    let header = u32_at(emf, 4).and_then(|h| usize::try_from(h).ok()).is_some_and(|h| h >= 88 && h <= emf.len());
    u32_at(emf, 0) == Some(1) && emf.get(40..44) == Some(&b" EMF"[..]) && header && u32_at(emf, 44) == Some(0x0001_0000)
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

/// A compound file holding `contents` as its `CONTENTS` stream.
pub fn compound_file(contents: &[u8]) -> Option<Vec<u8>> {
    craft_cfb::write_streams(craft_cfb::Version::V3, &[("CONTENTS", contents)]).ok()
}

/// The data of an OLE2FRAME holding `picture`, a bitmap as a DIB, in the frame whose corners are `ul`,
/// `ur`, `lr` and `ll`: the frame header the corners are kept in, then the compound file with its size.
pub fn frame_data(corners: [(f64, f64); 4], dib: &[u8]) -> Option<Vec<u8>> {
    let object = compound_file(dib)?;
    let mut data = 0x5580u16.to_le_bytes().to_vec();
    for (x, y) in corners {
        for v in [x, y, 0.0] {
            data.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut extension = [0u8; 26];
    // An embedded object.
    extension[16..20].copy_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&extension);
    data.extend_from_slice(&u32::try_from(object.len()).ok()?.to_le_bytes());
    data.extend_from_slice(&object);
    Some(data)
}

/// A bottom-up 24-bit DIB (no file header) of RGBA pixels, laid over white where they are not opaque.
pub fn dib_of_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let n = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
    if n == 0 || rgba.len() != n.checked_mul(4)? {
        return None;
    }
    // A picture with see-through pixels is laid on white, as an OLE bitmap has no alpha.
    let mut rgb = Vec::with_capacity(n * 3);
    for px in rgba.as_chunks::<4>().0 {
        let a = u32::from(px[3]);
        let over = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
        rgb.extend_from_slice(&[over(px[0]), over(px[1]), over(px[2])]);
    }
    let image = Image::from_u8(width, height, ChannelLayout::Rgb, rgb).ok()?;
    // A BMP file is a DIB behind a 14-byte file header.
    let bmp = encode(&image, Format::Bmp, &EncodeOptions::default()).ok()?;
    bmp.get(14..).map(<[u8]>::to_vec)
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
    /// A metafile header record of 88 bytes with the signature and version every metafile carries.
    fn emf_header() -> Vec<u8> {
        let mut h = vec![0u8; 88];
        h[0..4].copy_from_slice(&1u32.to_le_bytes());
        h[4..8].copy_from_slice(&88u32.to_le_bytes());
        h[40..44].copy_from_slice(&0x464D_4520u32.to_le_bytes());
        h[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h
    }

    #[test]
    fn a_metafile_is_found_with_or_without_the_size_field_some_writers_put_in_front() {
        let emf = emf_header();
        assert_eq!(emf_bytes(&ole(&emf)), Some(emf.clone()));
        let mut sized = (emf.len() as u32).to_le_bytes().to_vec();
        sized.extend_from_slice(&emf);
        assert_eq!(emf_bytes(&ole(&sized)), Some(emf));
    }

    #[test]
    fn a_stream_that_only_looks_like_a_metafile_is_not_one() {
        assert_eq!(emf_bytes(&ole(&dib(4, 3))), None);
        let mut no_version = emf_header();
        no_version[46] = 0;
        assert_eq!(emf_bytes(&ole(&no_version)), None);
        assert_eq!(emf_bytes(&ole(&emf_header()[..60])), None, "the header record is cut short");
    }

    #[test]
    fn the_compound_file_made_here_reads_back_and_a_pasted_frame_carries_it() {
        let d = dib_of_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).expect("a bitmap");
        let file = compound_file(&d).expect("a compound file");
        assert_eq!(stream(&file, "CONTENTS"), Some(d.clone()));
        let data = frame_data([(0.0, 1.0), (2.0, 1.0), (2.0, 0.0), (0.0, 0.0)], &d).expect("frame data");
        assert!(bitmap_file(&data).is_some(), "the picture is found in the frame's data");
    }
}
