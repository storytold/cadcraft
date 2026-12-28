//! World files: the six numbers beside a picture (`.jgw`, `.pgw`, `.tfw`…) that say where its
//! pixels lie. IMAGEATTACH's `worldFile` places the image by one.

use cadcraft_geom::Vec2;
use serde_json::Value;

use super::{Frame, ID};
use crate::Result;
use crate::cmd::bad;

/// Largest world file read (bytes): six numbers, a line each.
#[cfg(not(target_arch = "wasm32"))]
const MAX_WORLD_BYTES: usize = 4096;

/// Where a world file puts an image's pixels: each vector in drawing units.
#[derive(Debug)]
struct World {
    /// From one pixel to the next along a row.
    column: Vec2,
    /// From one row to the next one down the picture.
    row: Vec2,
    /// The centre of the first pixel of the top row.
    first: Vec2,
}

/// The six numbers of a world file, in its order. Programs set to a language that writes decimals with a comma
/// (`0,25`) write world files so too. Commas and points in one file are refused: a comma that groups
/// thousands (`390,000.5`), read as a decimal one, would put the image somewhere else.
fn parse(text: &str) -> std::result::Result<World, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.contains(',') && text.contains('.') {
        return Err("a world file writes its numbers with a decimal point or a decimal comma, not both, and without thousands separators".into());
    }
    let text = text.replace(',', ".");
    let numbers: Option<Vec<f64>> = text.split_whitespace().map(|w| w.parse::<f64>().ok().filter(|n| n.is_finite())).collect();
    match numbers.as_deref() {
        Some(&[a, d, b, e, c, f]) => Ok(World { column: Vec2::new(a, d), row: Vec2::new(b, e), first: Vec2::new(c, f) }),
        _ => Err("a world file holds six numbers and nothing else".into()),
    }
}

impl World {
    /// The frame of an image of `w` by `h` pixels, or why it can't be drawn.
    fn frame(&self, w: f64, h: f64) -> std::result::Result<Frame, String> {
        let (u, v) = (self.column, self.row * -1.0);
        // The file gives a pixel's centre; an image is placed by the lower-left corner of its last row.
        let insert = self.first - self.column * 0.5 + self.row * (h - 0.5);
        let size = [u.len() * w, v.len() * h];
        // How far the edges are from lying on one line, whatever the size of a pixel.
        let spread = u.cross(v) / (u.len() * v.len());
        let drawable = size.iter().all(|s| s.is_normal()) && spread.abs() > 1e-6 && insert.x.is_finite() && insert.y.is_finite();
        if drawable { Ok(Frame { insert, u, v, size }) } else { Err("the world file gives the image no area that can be drawn".into()) }
    }
}

/// Whether the frame shows the picture mirrored. A world file of a picture with its top row first has
/// a negative fourth number; written positive by mistake, it turns the picture over and moves it.
fn mirrored(f: &Frame) -> bool {
    f.u.cross(f.v) < 0.0
}

/// Where a world file puts the image, and what the caller is told about it.
pub(super) struct Placed {
    pub frame: Frame,
    /// The world file read.
    pub file: String,
    pub warning: Option<String>,
}

/// Place the image at `path`, of `w` by `h` pixels, by the world file `which` names: `true` for the
/// one beside the image, else its path.
pub(super) fn place(host: Option<&str>, path: &str, which: &Value, w: f64, h: f64) -> Result<Placed> {
    let (file, text) = read(path, host, which).map_err(|e| bad(ID, e))?;
    let frame = parse(&text).and_then(|p| p.frame(w, h)).map_err(|e| bad(ID, format!("{file}: {e}")))?;
    let warning = mirrored(&frame).then(|| {
        format!("{file} mirrors the image: check the sign of its fourth number, which is negative for a picture stored from its top row down")
    });
    Ok(Placed { frame, file, warning })
}

/// The extensions of the world file of an image file, most usual first: `jgw`, `jpgw` and `wld` for `jpg`.
#[cfg(not(target_arch = "wasm32"))]
fn extensions(image: &str) -> Vec<String> {
    let ext = image.to_ascii_lowercase();
    let short = ext.chars().next().zip(ext.chars().last()).map(|(a, z)| format!("{a}{z}w"));
    // `tiff` files take the name of `tif` ones.
    let short = if ext == "tiff" { Some("tfw".to_string()) } else { short };
    short.into_iter().chain([format!("{ext}w"), "wld".to_string()]).flat_map(|e| [e.clone(), e.to_ascii_uppercase()]).collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn read(path: &str, host: Option<&str>, which: &Value) -> std::result::Result<(String, String), String> {
    use crate::cmd::blocks::xref::find_file;
    use crate::file_access::check_read;
    let file = match which {
        Value::Bool(true) => {
            // Only beside the image: a file of that name elsewhere may be about another picture.
            let image = find_file(path, host).ok_or_else(|| format!("{path}: file not found, so there is no world file beside it"))?;
            let names = extensions(image.extension().and_then(|e| e.to_str()).unwrap_or_default());
            let beside = names.iter().map(|e| image.with_extension(e)).find(|f| check_read(f).is_ok() && f.is_file());
            beside.ok_or_else(|| {
                format!("{path}: no world file ({}) beside it", names.iter().step_by(2).map(|e| format!(".{e}")).collect::<Vec<_>>().join(", "))
            })?
        }
        Value::String(name) if !name.trim().is_empty() && name.len() <= super::MAX_PATH => {
            find_file(name.trim(), host).ok_or_else(|| format!("{}: file not found", name.trim()))?
        }
        _ => return Err("`worldFile` must be true or the path of a world file".into()),
    };
    let shown = file.to_string_lossy().into_owned();
    check_read(&file)?;
    let bytes = crate::capped_read::read_capped(&file, MAX_WORLD_BYTES).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData { format!("{shown}: too large for a world file") } else { format!("{shown}: {e}") }
    })?;
    Ok((shown, String::from_utf8_lossy(&bytes).into_owned()))
}

#[cfg(target_arch = "wasm32")]
fn read(_path: &str, _host: Option<&str>, _which: &Value) -> std::result::Result<(String, String), String> {
    Err("files are not available on the web".into())
}
