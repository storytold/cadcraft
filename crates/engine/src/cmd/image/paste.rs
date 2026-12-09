//! PASTEIMAGE: a picture from the system clipboard (a screenshot, an image copied in another
//! program) put in the drawing as a raster image. The picture is kept as a PNG file in the
//! drawing's folder, so the IMAGE entity finds it again when the drawing is reopened, then
//! attached as IMAGEATTACH does.

use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::{MAX_IMAGE_BYTES, MAX_IMAGE_TEXT, decode, run_imageattach};
use crate::cmd::file::{base64_decode, base64_encode};
use crate::cmd::helpers::line;
use crate::cmd::{bad, point_value, str_param};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const ID: &str = "pasteimage";

/// The first eight bytes of every PNG file.
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// How much of the visible height a pasted picture takes when no width is given.
const SHARE_OF_VIEW: f64 = 0.5;

pub(super) fn spec() -> crate::CommandSpec {
    crate::CommandSpec::new(ID, "Paste Image", run_pasteimage).params(
        "{data: base64 PNG file contents, at?: [x,y] lower-left corner (default 0,0), width?: width in drawing units (default: half the \
         visible height) , rotation? (degrees)} → as IMAGEATTACH, plus {file}: the PNG is saved next to the drawing as pasted-image-N.png, \
         so the drawing must be saved first",
    )
}

/// The PNG `p` carries, checked: base64 text of a PNG file that decodes.
fn png_bytes(p: &Value) -> Result<(Vec<u8>, f64, f64)> {
    let text = str_param(p, "data").ok_or_else(|| bad(ID, "`data` is required: the PNG file as base64"))?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_IMAGE_TEXT {
        return Err(bad(ID, format!("`data` is larger than {} MB", MAX_IMAGE_BYTES >> 20)));
    }
    let bytes = base64_decode(text).ok_or_else(|| bad(ID, "`data` is not valid base64"))?;
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Err(bad(ID, "`data` must be a PNG file"));
    }
    let raster = decode(&bytes).map_err(|e| bad(ID, format!("the picture can't be read: {e}")))?;
    Ok((bytes, f64::from(raster.width()), f64::from(raster.height())))
}

/// The folder of the drawing, which the picture goes in.
fn drawing_folder(s: &Session) -> Result<std::path::PathBuf> {
    let host = s.state()?.path.clone().ok_or_else(|| bad(ID, "save the drawing first: the pasted picture is kept in a file next to it"))?;
    Ok(std::path::Path::new(&host).parent().map(std::path::Path::to_path_buf).unwrap_or_default())
}

/// The picture's size in drawing units when no width is given: half the visible height.
fn default_width(s: &Session, pixels: (f64, f64)) -> f64 {
    let height = s.state().map(|st| st.view().height).ok().filter(|h| h.is_finite() && *h > 0.0).unwrap_or(100.0);
    height * SHARE_OF_VIEW * pixels.0 / pixels.1.max(1.0)
}

fn run_pasteimage(s: &mut Session, p: &Value) -> Result<Value> {
    let (bytes, w, h) = png_bytes(p)?;
    let folder = drawing_folder(s)?;
    let mut attach = serde_json::Map::new();
    if let Some(at) = p.get("at") {
        attach.insert("at".into(), at.clone());
    }
    if let Some(r) = p.get("rotation") {
        attach.insert("rotation".into(), r.clone());
    }
    let width = match p.get("width") {
        None | Some(Value::Null) => default_width(s, (w, h)),
        Some(v) => v.as_f64().ok_or_else(|| bad(ID, "`width` must be a number"))?,
    };
    attach.insert("width".into(), json!(width));
    // Checked before the file is written, so a refusal leaves no file behind.
    if let Some(at) = attach.get("at")
        && point_value(at).is_none()
    {
        return Err(bad(ID, "`at` must be a point"));
    }
    let (name, file) = save(&folder, &bytes)?;
    attach.insert("path".into(), json!(name));
    attach.insert("data".into(), p["data"].clone());
    match run_imageattach(s, &Value::Object(attach)) {
        Ok(mut done) => {
            done["file"] = json!(file.display().to_string());
            Ok(done)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&file);
            Err(e)
        }
    }
}

/// Writes the PNG in `folder` as the first free `pasted-image-N.png`, never over a file that is there.
#[cfg(not(target_arch = "wasm32"))]
fn save(folder: &std::path::Path, bytes: &[u8]) -> Result<(String, std::path::PathBuf)> {
    use std::io::Write;
    for n in 1..10_000 {
        let name = format!("pasted-image-{n}.png");
        let file = folder.join(&name);
        crate::file_access::check_write(&file).map_err(|e| bad(ID, e))?;
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(mut f) => {
                f.write_all(bytes).map_err(|e| bad(ID, format!("{}: {e}", file.display())))?;
                return Ok((name, file));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(bad(ID, format!("{}: {e}", file.display()))),
        }
    }
    Err(bad(ID, "the folder already holds 9999 pasted pictures"))
}

#[cfg(target_arch = "wasm32")]
fn save(_folder: &std::path::Path, _bytes: &[u8]) -> Result<(String, std::path::PathBuf)> {
    Err(bad(ID, "files are not available on the web"))
}

/// The prompts of PASTEIMAGE: the insertion point, with the picture's frame following the cursor.
struct PasteImageM {
    /// The PNG file as base64, handed to the command at the point.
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
                s.echo(format!("Pasted picture {}.", done["file"].as_str().unwrap_or("")));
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
    /// Start PASTEIMAGE for a picture from the system clipboard, as PNG file contents: it asks for
    /// an insertion point, and the picture goes there. A picture that can't be used (not a PNG, or
    /// a drawing not saved yet) is refused here, before any point is asked for.
    pub fn start_paste_image(&mut self, png: &[u8]) -> Result<()> {
        let data = base64_encode(png);
        let (_, w, h) = png_bytes(&json!({ "data": data }))?;
        drawing_folder(self)?;
        let enabled = crate::find_command(ID).map_or((|_| Ok(())) as fn(&Session) -> std::result::Result<(), String>, |c| c.enabled);
        self.launch_interactive(ID, enabled, Box::new(PasteImageM { data, pixels: (w, h) }))
    }
}
