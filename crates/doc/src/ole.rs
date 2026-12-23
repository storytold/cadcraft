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

/// The metafile of an OLE object whose data is `data`, when it holds one: an Enhanced Metafile in the `CONTENTS` stream
/// (what office programs store for a pasted cell range or text), or the presentation stream (`\u{2}OlePres000`) that
/// AutoCAD keeps for most objects, whose picture is an Enhanced or a Windows Metafile; `None` for any other content.
pub fn emf_bytes(data: &[u8]) -> Option<Vec<u8>> {
    contents_emf(data).or_else(|| {
        PRESENTATIONS.iter().find_map(|name| {
            let s = stream(data, name)?;
            let (format, picture) = presentation(&s)?;
            metafile_picture(format, picture).then(|| picture.to_vec())
        })
    })
}

/// The presentation streams of an object: the picture a program keeps for showing it, in either of the two names writers
/// give it.
const PRESENTATIONS: [&str; 2] = ["\u{2}OlePres000", "\u{1}OlePres000"];
/// The stream a program that does not know the object's class (Paint, for one) keeps its data in: a size, then the data.
const NATIVE: &str = "\u{1}Ole10Native";
/// The clipboard format of a device independent bitmap.
const CF_DIB: u32 = 8;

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

fn contents_emf(data: &[u8]) -> Option<Vec<u8>> {
    let contents = stream(data, "CONTENTS")?;
    // The metafile starts with its header record (type 1) and has " EMF" at offset 40; some
    // writers put a size field in front of it.
    let at = (0..contents.len().min(16))
        .find(|&i| contents.get(i..i + 4) == Some(&[1, 0, 0, 0][..]) && contents.get(i + 40..i + 44) == Some(&b" EMF"[..]))?;
    let emf = contents.get(at..)?;
    is_metafile(emf).then(|| emf.to_vec())
}

/// Whether `picture`, of clipboard format `format`, is a metafile: an Enhanced Metafile (14), or a Windows Metafile (3)
/// with its placeable key or a plain header (type, header size of 9 words, version).
fn metafile_picture(format: u32, picture: &[u8]) -> bool {
    match format {
        14 => is_metafile(picture),
        3 => {
            u32_at(picture, 0) == Some(0x9AC6_CDD7)
                || (matches!(u16_at(picture, 0), Some(1 | 2)) && u16_at(picture, 2) == Some(9) && matches!(u16_at(picture, 4), Some(0x0100 | 0x0300)))
        }
        _ => false,
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

/// Whether `emf` is an Enhanced Metafile: its header record (type 1) is there whole, with the signature and the version
/// every metafile carries. A stream that only has the type and the signature in the right places is not one.
pub fn is_metafile(emf: &[u8]) -> bool {
    let header = u32_at(emf, 4).and_then(|h| usize::try_from(h).ok()).is_some_and(|h| h >= 88 && h <= emf.len());
    u32_at(emf, 0) == Some(1) && emf.get(40..44) == Some(&b" EMF"[..]) && header && u32_at(emf, 44) == Some(0x0001_0000)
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

/// A compound file holding `contents` as its `CONTENTS` stream.
pub fn compound_file(contents: &[u8]) -> Option<Vec<u8>> {
    craft_cfb::write_streams(craft_cfb::Version::V3, &[("CONTENTS", contents)]).ok()
}

/// The data of an OLE2FRAME holding `picture`, a bitmap as a DIB, in the frame whose corners are `ul`,
/// `ur`, `lr` and `ll`: the frame header the corners are kept in, then the compound file with its size.
///
/// `None` when the picture cannot be written, or could not be read back: a bitmap of [`MAX_STREAM`] bytes or more would be
/// stored but never shown, so the caller makes the picture smaller.
pub fn frame_data(corners: [(f64, f64); 4], dib: &[u8]) -> Option<Vec<u8>> {
    if u64::try_from(dib.len()).ok()? >= MAX_STREAM {
        return None;
    }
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

/// Whether the DIB of a `width` by `height` picture (24 bits a pixel, rows padded to four bytes, a 40-byte header) is
/// under [`MAX_STREAM`], the most the reader takes: known from the size alone, before any pixel is copied.
pub fn dib_fits(width: u32, height: u32) -> bool {
    let row = (u64::from(width) * 3).div_ceil(4) * 4;
    width > 0 && height > 0 && row.checked_mul(u64::from(height)).and_then(|n| n.checked_add(40)).is_some_and(|n| n < MAX_STREAM)
}

/// A bottom-up 24-bit DIB (no file header) of RGBA pixels, laid over white where they are not opaque.
pub fn dib_of_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    // Before the pixels are copied: a picture whose DIB the reader would refuse is not built at all.
    if !dib_fits(width, height) {
        return None;
    }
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
        ole_streams(&[("CONTENTS", contents)])
    }

    fn ole_streams(streams: &[(&str, &[u8])]) -> Vec<u8> {
        let mut data = vec![0x80, 0x55];
        data.resize(100, 0);
        data.extend(write_streams(Version::V3, streams).expect("a compound file"));
        data
    }

    /// A presentation stream of `format` holding `picture`, as AutoCAD writes it (no target device).
    fn presentation(format: u32, picture: &[u8]) -> Vec<u8> {
        let mut s = Vec::new();
        for w in [u32::MAX, format, 4, 1, u32::MAX, 0, 0, 100, 100, u32::try_from(picture.len()).unwrap()] {
            s.extend_from_slice(&w.to_le_bytes());
        }
        s.extend_from_slice(picture);
        s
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
    #[test]
    fn a_bitmap_kept_only_in_the_presentation_is_found_under_either_name() {
        let expected = bitmap_file(&ole(&dib(4, 3))).expect("a bitmap");
        let s = presentation(8, &dib(4, 3));
        for name in ["\u{2}OlePres000", "\u{1}OlePres000"] {
            assert_eq!(bitmap_file(&ole_streams(&[(name, &s)])).as_ref(), Some(&expected), "{name:?}");
        }
        // A picture of another format is not a bitmap, and a contents stream that is none does not hide the presentation.
        assert_eq!(bitmap_file(&ole_streams(&[("\u{2}OlePres000", &presentation(3, &dib(4, 3)))])), None);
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

    #[test]
    fn a_metafile_in_the_older_presentation_stream_is_found_too() {
        let emf = emf_header();
        assert_eq!(emf_bytes(&ole_streams(&[("\u{1}OlePres000", &presentation(14, &emf))])), Some(emf));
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
    fn a_metafile_in_the_presentation_stream_is_found_when_contents_has_none() {
        let emf = emf_header();
        let data = ole_streams(&[("\u{2}OlePres000", &presentation(14, &emf)), ("\u{1}Ole10Native", b"not a picture")]);
        assert_eq!(emf_bytes(&data), Some(emf.clone()));
        // A Windows Metafile with the placeable key.
        let mut wmf = vec![0u8; 40];
        wmf[0..4].copy_from_slice(&0x9AC6_CDD7u32.to_le_bytes());
        assert_eq!(emf_bytes(&ole_streams(&[("\u{2}OlePres000", &presentation(3, &wmf))])), Some(wmf));
        // The contents win when they hold a metafile too.
        let mut other = emf.clone();
        other.push(0);
        let both = ole_streams(&[("CONTENTS", &emf), ("\u{2}OlePres000", &presentation(14, &other))]);
        assert_eq!(emf_bytes(&both), Some(emf));
    }

    #[test]
    fn a_presentation_stream_that_is_not_a_metafile_or_is_cut_short_gives_none() {
        let emf = emf_header();
        let pres = |s: &[u8]| ole_streams(&[("\u{2}OlePres000", s)]);
        assert_eq!(emf_bytes(&pres(&presentation(2, &emf))), None, "a bitmap format is not a metafile");
        assert_eq!(emf_bytes(&pres(&presentation(14, &[0u8; 88]))), None, "no header record");
        let whole = presentation(14, &emf);
        for cut in 0..whole.len() {
            assert_eq!(emf_bytes(&pres(&whole[..cut])), None, "cut at {cut}");
        }
        // A size that runs past the stream, or a device size that does.
        let mut huge = whole.clone();
        huge[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(emf_bytes(&pres(&huge)), None);
        let mut device = whole;
        device[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(emf_bytes(&pres(&device)), None);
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

    #[test]
    fn a_bitmap_the_reader_would_refuse_is_not_made_into_a_frame() {
        // The reader takes no stream of this size, so a frame holding it would be stored and never shown.
        let over = vec![0u8; usize::try_from(MAX_STREAM).unwrap()];
        assert_eq!(frame_data([(0.0, 1.0), (2.0, 1.0), (2.0, 0.0), (0.0, 0.0)], &over), None);
    }

    /// The DIB limit is known from the size: a picture of 44.7 to 67 million pixels is under the clipboard's 256 MB of
    /// RGBA but over the 128 MB of DIB, and is turned down before any DIB is built.
    #[test]
    fn the_dib_limit_is_checked_from_the_size_alone() {
        assert!(dib_fits(4000, 4000), "a picture well under the limit");
        assert!(!dib_fits(6800, 6800), "46 million pixels are over it, though under 256 MB as RGBA");
        assert!(!dib_fits(u32::MAX, u32::MAX), "a size that overflows is over it");
        assert!(!dib_fits(0, 5), "no pixels");
    }
}
