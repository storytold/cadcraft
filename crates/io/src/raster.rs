//! Raster image files decoded to pixels (IMAGEATTACH): PNG, JPEG, BMP and TIFF, the format taken
//! from the content. Files are hostile input: the size is read from the header and checked
//! before any pixel is decoded.

use crate::{IoError, Result};
use cadcraft_doc::Raster;
use craft_image_codecs::{ChannelLayout, DecodeOptions, DecodeWarning, Format, Limits, SampleType};

/// Largest image file read (bytes).
pub const MAX_IMAGE_BYTES: usize = 256 << 20;
/// Most pixels decoded per image (four bytes each in memory).
pub const MAX_IMAGE_PIXELS: u64 = 128_000_000;

fn bad(e: impl std::fmt::Display) -> IoError {
    IoError::Format(format!("image: {e}"))
}

/// The width and height in pixels of the first stored image, read without decoding pixels.
pub fn probe(bytes: &[u8]) -> Result<(u32, u32)> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(bad(format!("the file is larger than {} MB", MAX_IMAGE_BYTES >> 20)));
    }
    let format = craft_image_codecs::detect(bytes).ok_or_else(|| bad("not a PNG, JPEG, BMP or TIFF file"))?;
    if !matches!(format, Format::Png | Format::Jpeg | Format::Bmp | Format::Tiff) {
        return Err(bad("not a PNG, JPEG, BMP or TIFF file"));
    }
    // Match ImageReader's original header budget; check pixels ourselves for the existing diagnostic.
    let limits = Limits::new(u32::MAX, u32::MAX, u64::MAX, 512 << 20);
    let (width, height) = craft_image_codecs::probe_stored_size(bytes, &limits).map_err(bad)?;
    if width == 0 || height == 0 {
        return Err(bad("the image is empty"));
    }
    if u64::from(width).saturating_mul(u64::from(height)) > MAX_IMAGE_PIXELS {
        return Err(bad(format!("{width} x {height} pixels is more than {} megapixels", MAX_IMAGE_PIXELS / 1_000_000)));
    }
    Ok((width, height))
}

/// Decode the first image, keeping its stored orientation.
pub fn decode(bytes: &[u8]) -> Result<Raster> {
    let (width, height) = probe(bytes)?;
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    let limits = Limits::new(width, height, MAX_IMAGE_PIXELS, pixels.saturating_mul(16).saturating_add(64 << 20));
    let opts = DecodeOptions { limits, keep_orientation: true };
    let format = craft_image_codecs::detect(bytes).ok_or_else(|| bad("not an image"))?;
    let image = if format == Format::Tiff {
        craft_image_codecs::decode_tiff_page(bytes, 0, &opts)
    } else {
        craft_image_codecs::decode_as_with(format, bytes, &opts)
    }
    .map_err(bad)?;
    if image.warnings.iter().any(|w| matches!(w, DecodeWarning::Truncated { .. })) {
        return Err(bad("image data is truncated"));
    }
    if image.dimensions() != (width, height) {
        return Err(bad("decoded image size does not match its header"));
    }
    let clean = image.warnings.is_empty();
    let rgba = if image.layout() == ChannelLayout::Rgba && image.sample_type() == SampleType::U8 { image.into_data() } else { image.to_rgba8() };
    let raster = Raster::new(width, height, rgba).ok_or_else(|| bad("the image is empty"))?;
    // A file larger than its plain colours (and the tables every JPEG has) would only cost memory.
    let most = usize::try_from(pixels.saturating_mul(3).saturating_add(4096)).unwrap_or(usize::MAX);
    let jpeg = if clean && format == Format::Jpeg { plain_jpeg(bytes, (width, height), most) } else { None };
    Ok(match jpeg {
        Some(jpeg) => raster.with_jpeg(jpeg),
        None => raster,
    })
}

/// The JPEG file `bytes` reduced to what its pixels need, so that it can go into a PDF as it is. Exif (a photo's
/// position among it), colour profiles, comments, thumbnails and anything after the picture are left out, and the
/// headers that say how the colours are stored are written anew.
/// `None` for a file a PDF reader could show differently from [`decode`]: other than 8-bit Huffman baseline,
/// extended or progressive, other than grey or YCbCr, not of `size`, or without a Huffman table it uses (Motion
/// JPEG frames leave them out); also for one of more than `most` bytes.
fn plain_jpeg(bytes: &[u8], size: (u32, u32), most: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len().min(most));
    out.extend_from_slice(bytes.get(..2).filter(|b| *b == [0xff, 0xd8])?);
    let (mut at, mut jfif, mut adobe, mut frame) = (2usize, false, None, None);
    // The Huffman tables defined so far, by class (0 for DC, 1 for AC) and number as in the file.
    let mut tables = std::collections::BTreeSet::new();
    let mut progressive = false;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        if marker == 0xff {
            // A fill byte before the marker.
            at += 1;
            continue;
        }
        if marker == 0xd9 {
            out.extend_from_slice(&[0xff, marker]);
            break;
        }
        let len = usize::from(u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]));
        let end = at.checked_add(2)?.checked_add(len)?;
        let segment = bytes.get(at..end)?;
        let body = segment.get(4..)?;
        at = end;
        match marker {
            0xe0 if body.starts_with(b"JFIF\0") && !jfif => {
                jfif = true;
                // Version 1.1, square pixels, no thumbnail.
                out.extend_from_slice(b"\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
            }
            0xee if body.starts_with(b"Adobe") => {
                let transform = *body.get(11)?;
                adobe = Some(transform);
                // Version 100 and no flags, then how the colours are stored.
                out.extend_from_slice(b"\xff\xee\0\x0eAdobe\0\x64\0\0\0\0");
                out.push(transform);
            }
            0xe0..=0xef | 0xfe => {}
            0xc0..=0xc2 => {
                let &[8, h1, h0, w1, w0, n, ref parts @ ..] = body else { return None };
                let ids: Vec<u8> = parts.as_chunks::<3>().0.iter().map(|[id, _, _]| *id).collect();
                let same = (u32::from(u16::from_be_bytes([w1, w0])), u32::from(u16::from_be_bytes([h1, h0]))) == size;
                if frame.is_some() || !same || ids.len() != usize::from(n) {
                    return None;
                }
                frame = Some(ids);
                progressive = marker == 0xc2;
                out.extend_from_slice(segment);
            }
            0xc4 => {
                // Each table: its class and number, how many codes there are of each of 16 lengths, and their values.
                let mut rest = body;
                while let Some((&[id, ref counts @ ..], values)) = rest.split_first_chunk::<17>() {
                    rest = values.get(counts.iter().map(|n| usize::from(*n)).sum()..)?;
                    tables.insert(id);
                }
                out.extend_from_slice(segment);
            }
            // Quantisation tables and the restart interval.
            0xdb | 0xdd => out.extend_from_slice(segment),
            0xda => {
                let (&n, scan) = body.split_first()?;
                let (parts, rest) = scan.split_at_checked(2 * usize::from(n))?;
                let &[first, last, bits] = rest else { return None };
                // A progressive scan holds DC or AC values; one that refines DC values has no codes.
                let dc = !progressive || (first == 0 && bits >> 4 == 0);
                let ac = !progressive || last > 0;
                let known = |[_, t]: &[u8; 2]| (!dc || tables.contains(&(t >> 4))) && (!ac || tables.contains(&(0x10 | (t & 0xf))));
                if !parts.as_chunks::<2>().0.iter().all(known) {
                    return None;
                }
                out.extend_from_slice(segment);
                // The scan's data runs to the next marker other than a restart; ff 00 is a data byte.
                let data = bytes.get(at..)?;
                let next = data.windows(2).position(|w| matches!(w, [0xff, m] if !matches!(m, 0 | 0xd0..=0xd7 | 0xff)))?;
                if next > most.saturating_sub(out.len()) {
                    return None;
                }
                out.extend_from_slice(data.get(..next)?);
                at += next;
            }
            _ => return None,
        }
    }
    let plain = match (frame?.as_slice(), adobe) {
        ([_], _) => true,
        // `decode` goes by names of R, G and B whatever the Adobe header says.
        (ids @ [_, _, _], Some(transform)) => transform == 1 && ids != b"RGB",
        // Some readers go by component names of R, G and B, others by the JFIF header.
        (ids @ [_, _, _], None) => ids == [1, 2, 3] || (jfif && ids != b"RGB"),
        _ => false,
    };
    (plain && out.len() <= most).then_some(out)
}

/// `raster` as a PNG file, encoded in rows to avoid a full extra image copy.
pub fn encode_png(raster: &Raster) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    cadcraft_render::raster::write_rgba_png(&mut out, raster.width(), raster.height(), raster.rgba()).ok_or_else(|| bad("PNG encoding failed"))?;
    Ok(out)
}
