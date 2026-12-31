//! PASTEIMAGE: a picture from the system clipboard (a screenshot, an image copied in another
//! program) put in the drawing as an embedded OLE object holding the bitmap, the way a picture
//! pasted in other CAD programs is kept. A vector picture (the enhanced metafile an office program copies) is kept in
//! the object as it came, so a program that draws metafiles shows it sharp at any size; here it is shown as a bitmap of
//! it. The picture is inside the drawing file, so a DWG sent to
//! someone else still shows it, and the drawing need not be saved first.

use cadcraft_geom::Vec2;
use serde_json::{Value, json};
use std::sync::Arc;

use super::{MAX_IMAGE_BYTES, MAX_IMAGE_TEXT, decode};
use crate::cmd::file::{base64_decode, base64_encode};
use crate::cmd::helpers::line;
use crate::cmd::{bad, point_value, str_param};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{EntityKind, Raster, RawTag, Unknown};

const ID: &str = "pasteimage";

/// The first eight bytes of every PNG file.
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What a pasted picture is made of: its pixels, and the enhanced metafile they were drawn from when it came as one.
struct Pasted {
    raster: Raster,
    emf: Option<Vec<u8>>,
    /// The metafile has more to draw than one picture is given time for: the bitmap shows part of it.
    partial: bool,
}

/// Whether `bytes` are an enhanced metafile, by the test the drawing applies when it reads the object back: what is shown
/// after the paste is then what is shown after reopening.
fn is_emf(bytes: &[u8]) -> bool {
    cadcraft_doc::ole_is_metafile(bytes)
}

/// How much of the visible height a pasted picture's own height takes when no width is given (its width follows its shape).
const SHARE_OF_VIEW: f64 = 0.5;

/// Hex digits of the object's data in one 310 group (DXF limits a binary chunk to 127 bytes).
const CHUNK_BYTES: usize = 127;

pub(super) fn spec() -> crate::CommandSpec {
    crate::CommandSpec::new(ID, "Paste Image", run_pasteimage).params(
        "{data: the PNG picture, or an enhanced metafile, as base64, at?: [x,y] lower-left corner (default 0,0), width?: width in drawing units (default: the picture is half as tall as the \
         view; its width follows its shape)} → {handle, pixels: [w, h], size: [w, h]}: the picture (a metafile is kept as it is, and shown as a bitmap of it) is an embedded OLE object (OLE2FRAME) in the drawing",
    )
}

/// The picture `p` carries, checked: base64 text of a PNG file that decodes, or of an enhanced metafile that draws something.
fn picture(p: &Value) -> Result<Pasted> {
    let text = str_param(p, "data").ok_or_else(|| bad(ID, "`data` is required: the PNG file as base64"))?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_IMAGE_TEXT {
        return Err(bad(ID, format!("`data` is larger than {} MB", MAX_IMAGE_BYTES >> 20)));
    }
    let bytes = base64_decode(text).ok_or_else(|| bad(ID, "`data` is not valid base64"))?;
    if is_emf(&bytes) {
        let (raster, partial) =
            cadcraft_render::emf::rasterize_checked(&bytes).ok_or_else(|| bad(ID, "the metafile has nothing that can be drawn"))?;
        return Ok(Pasted { raster, emf: Some(bytes), partial });
    }
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Err(bad(ID, "`data` must be a PNG file or an enhanced metafile"));
    }
    let raster = decode(&bytes).map_err(|e| bad(ID, format!("the picture can't be read: {e}")))?;
    Ok(Pasted { raster, emf: None, partial: false })
}

/// The picture's width in drawing units when none is given: the one that makes the picture half as tall as the view.
fn default_width(s: &Session, pixels: (f64, f64)) -> f64 {
    let height = s.state().map(|st| st.view().height).ok().filter(|h| h.is_finite() && *h > 0.0).unwrap_or(100.0);
    height * SHARE_OF_VIEW * pixels.0 / pixels.1.max(1.0)
}

/// `r` at half the size in each direction, each pixel the average of four.
fn halved(r: &Raster) -> Option<Raster> {
    // A side of one pixel stays one: a picture 2 400 000 pixels wide and 1 high still gets smaller.
    let (w, h) = ((r.width() / 2).max(1), (r.height() / 2).max(1));
    if (w, h) == (r.width(), r.height()) {
        return None;
    }
    let mut out = Vec::with_capacity(usize::try_from(w).ok()? * usize::try_from(h).ok()? * 4);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let px = r.pixel((x * 2 + dx).min(r.width() - 1), (y * 2 + dy).min(r.height() - 1))?;
                for (s, v) in sum.iter_mut().zip(px) {
                    *s += u32::from(v);
                }
            }
            out.extend(sum.iter().map(|s| ((s + 2) / 4) as u8));
        }
    }
    Raster::new(w, h, out)
}

/// The OLE object's data for `r` in the frame with corners `ul`, `ur`, `lr`, `ll`; the picture is made
/// smaller while its bitmap would take more than the stream limit of the reader (`MAX_STREAM`).
fn frame_data(pasted: &Pasted, corners: [(f64, f64); 4]) -> Result<Vec<u8>> {
    // A metafile is kept as it came: it is what stays sharp however large the frame is drawn.
    if let Some(emf) = &pasted.emf {
        // What is stored must read back when the drawing is opened: a metafile the reader's limit leaves out is refused.
        return cadcraft_doc::ole_frame_data(corners, emf)
            .filter(|data| cadcraft_doc::ole_emf_bytes(data).is_some())
            .ok_or_else(|| bad(ID, "the metafile is too large to store"));
    }
    let mut r = pasted.raster.clone();
    loop {
        // The size is checked before the bitmap is built: one the reader would refuse is made smaller first, so its
        // bitmap (three bytes a pixel, next to the picture's four) is never allocated.
        if cadcraft_doc::dib_fits(r.width(), r.height()) {
            let dib = cadcraft_doc::dib_of_rgba(r.width(), r.height(), r.rgba()).ok_or_else(|| bad(ID, "the picture can't be stored"))?;
            if let Some(data) = cadcraft_doc::ole_frame_data(corners, &dib) {
                return Ok(data);
            }
        }
        r = halved(&r).ok_or_else(|| bad(ID, "the picture is too large to store"))?;
    }
}

/// The tags of an OLE2FRAME of `data` in the frame from `ul` to `lr`.
fn frame_tags(ul: Vec2, lr: Vec2, data: &[u8], what: &str) -> Vec<RawTag> {
    let tag = |code: i32, value: String| RawTag { code, value };
    // The subclass markers a reader of the DXF file looks for come first, with the layer that the writer fills in.
    let mut tags = vec![
        tag(100, "AcDbEntity".into()),
        tag(8, "0".into()),
        tag(100, "AcDbOle2Frame".into()),
        tag(70, "2".into()),
        tag(3, what.into()),
        tag(10, ul.x.to_string()),
        tag(20, ul.y.to_string()),
        tag(30, "0".into()),
        tag(11, lr.x.to_string()),
        tag(21, lr.y.to_string()),
        tag(31, "0".into()),
        // An embedded object, no tile mode, and the object's size.
        tag(71, "2".into()),
        tag(72, "0".into()),
        tag(73, "1".into()),
        tag(90, data.len().to_string()),
    ];
    for chunk in data.chunks(CHUNK_BYTES) {
        tags.push(tag(310, chunk.iter().map(|b| format!("{b:02X}")).collect()));
    }
    tags.push(tag(1, "OLE".into()));
    tags
}

fn run_pasteimage(s: &mut Session, p: &Value) -> Result<Value> {
    let pasted = picture(p)?;
    let r = &pasted.raster;
    let (w, h) = (f64::from(r.width()), f64::from(r.height()));
    let at = match p.get("at") {
        None | Some(Value::Null) => Vec2::ZERO,
        Some(v) => point_value(v).filter(|q| q.x.is_finite() && q.y.is_finite()).ok_or_else(|| bad(ID, "`at` must be a point"))?,
    };
    let width = match p.get("width") {
        None | Some(Value::Null) => default_width(s, (w, h)),
        Some(v) => v.as_f64().ok_or_else(|| bad(ID, "`width` must be a number"))?,
    };
    let height = width * h / w;
    let (ul, lr) = (at + Vec2::new(0.0, height), at + Vec2::new(width, 0.0));
    // The corners are written as text: one that is not a number would be stored as "inf", and one that the addition does
    // not move (a huge point, a small width) would make a frame with no size; either way the command would report a
    // picture that is not there.
    let sized = width.is_normal() && width > 0.0 && height.is_normal();
    if !sized || ![ul.x, ul.y, lr.x, lr.y].iter().all(|v| v.is_finite()) || lr.x <= at.x || ul.y <= at.y {
        return Err(bad(ID, "the picture would be too small or too large to draw"));
    }
    let corners = [(ul.x, ul.y), (lr.x, ul.y), (lr.x, lr.y), (ul.x, lr.y)];
    let data = frame_data(&pasted, corners)?;
    let what = if pasted.emf.is_some() { "Picture (Metafile)" } else { "Picture (Device Independent Bitmap)" };
    let tags = frame_tags(ul, lr, &data, what);
    let key = cadcraft_doc::ole_key(&tags);
    // Shown at once, as the object stores it (made smaller, laid over white): the picture a drawing opened later
    // reads from the object, so what is shown does not change on reopening.
    let bitmap = if pasted.emf.is_some() { Some(pasted.raster.clone()) } else { cadcraft_doc::ole_bitmap_file(&data).and_then(|f| decode(&f).ok()) };
    if pasted.partial {
        s.echo(
            "The metafile has more to draw than one picture is given time for: the bitmap shows part of it (the object keeps all of it).".to_string(),
        );
    }
    let shown = match (key, bitmap) {
        (Some(key), Some(stored)) => Some((key, stored)),
        _ => None,
    };
    // A picture that opening the drawing would leave out (past its limits) is refused here, not lost on reopening.
    if let Some((key, stored)) = &shown {
        super::check_ole_room(s.doc()?, *key, stored).map_err(|reason| bad(ID, reason))?;
    }
    let handle = s.add_entity(EntityKind::Unknown(Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() }))?;
    if let Some((key, stored)) = shown {
        s.doc_mut()?.rasters.insert_ole(key, Arc::new(stored));
    }
    Ok(json!({ "handle": handle.hex(), "pixels": [w, h], "size": [width, height] }))
}

/// The prompts of PASTEIMAGE: the insertion point, with the picture's frame following the cursor.
struct PasteImageM {
    /// The PNG file or metafile as base64, handed to the command at the point.
    data: String,
    /// Its size in pixels.
    pixels: (f64, f64),
}

impl Interactive for PasteImageM {
    fn name(&self) -> &'static str {
        "PASTEIMAGE"
    }
    fn begin(&mut self, _s: &mut Session) -> Result<Step> {
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Specify insertion point", Accept::POINT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel | Input::Enter => Ok(Step::Cancel),
            Input::Point(p) => {
                let done = run_pasteimage(s, &json!({ "data": self.data, "at": [p.x, p.y] }))?;
                if let Some(h) = done["handle"].as_str().and_then(cadcraft_doc::Handle::parse_hex) {
                    s.set_selection(vec![h]);
                }
                s.echo("Pasted picture.".to_string());
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<cadcraft_doc::EntityKind> {
        let w = default_width(s, self.pixels);
        let h = w * self.pixels.1 / self.pixels.0.max(1.0);
        let (a, b, d, e) = (c, c + Vec2::new(w, 0.0), c + Vec2::new(w, h), c + Vec2::new(0.0, h));
        vec![line(a, b), line(b, d), line(d, e), line(e, a)]
    }
}

impl Session {
    /// Start PASTEIMAGE for a picture from the system clipboard, as PNG file contents or an enhanced metafile: it asks for
    /// an insertion point, and the picture goes there. A picture that can't be used (not a PNG that
    /// reads, nor a metafile that draws) is refused here, before any point is asked for.
    pub fn start_paste_image(&mut self, png: &[u8]) -> Result<()> {
        let data = base64_encode(png);
        let r = picture(&json!({ "data": data }))?.raster;
        // Kept for repeating the command only once the picture is known to read: a refused one leaves the last good one.
        self.last_paste_image = Some(png.to_vec());
        let enabled = crate::find_command(ID).map_or((|_| Ok(())) as fn(&Session) -> std::result::Result<(), String>, |c| c.enabled);
        self.launch_interactive(ID, enabled, Box::new(PasteImageM { data, pixels: (f64::from(r.width()), f64::from(r.height())) }))
    }
}
