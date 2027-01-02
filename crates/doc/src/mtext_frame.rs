//! The text frame of an MTEXT from a DXF file before R2018.
//!
//! Such a file has the frame twice: group 90 bit 16 of the MTEXT, and an LWPOLYLINE of its own
//! that the MTEXT's `ACAD` xdata names (group 1005) between the strings
//! `ACAD_MTEXT_TEXT_BORDERS_BEGIN` and `_END`. The ezdxf documentation describes this ("MTEXT",
//! DXF internals): <https://ezdxf.readthedocs.io/en/stable/dxfinternals/entities/mtext.html>
//!
//! The polyline is the frame that shows, so a text whose xdata has this run is drawn, measured and
//! selected without the frame of bit 16. The polyline is not looked for: copies give it a new
//! handle on more routes than the xdata follows. A frame missing is better than two. Bit, xdata
//! and polyline stay in the drawing as they were read.

use std::borrow::Cow;

use crate::{Entity, Handle, MText, RawTag};

const BEGIN: &str = "ACAD_MTEXT_TEXT_BORDERS_BEGIN";
const END: &str = "ACAD_MTEXT_TEXT_BORDERS_END";

/// Whether `xdata` has the run of a frame polyline: under `ACAD`, the two strings with a handle
/// between them. The first group 1005 there counts; the documentation does not say what a later
/// one names. The null handle counts: a paste or WBLOCK writes it for a named object left behind,
/// reopening a DWG gives it for one too, and a COPY of the polyline can be there all the same.
fn names_frame_polyline(xdata: &[RawTag]) -> bool {
    let (mut acad, mut named) = (false, None);
    for t in xdata {
        let value = t.value.trim();
        match t.code {
            1001 => (acad, named) = (value.eq_ignore_ascii_case("ACAD"), None),
            1000 if acad && value == BEGIN => named = Some(false),
            1000 if value == END && named == Some(true) => return true,
            1000 if value == END => named = None,
            1005 if named == Some(false) => named = Handle::parse_hex(value).map(|_| true),
            _ => {}
        }
    }
    false
}

impl Entity {
    /// `t`, the text of this object, as it is drawn: without its own frame when its xdata names a
    /// polyline that is the frame.
    pub fn mtext_as_drawn<'a>(&self, t: &'a MText) -> Cow<'a, MText> {
        if !t.framed() || !names_frame_polyline(&self.common.xdata) {
            return Cow::Borrowed(t);
        }
        let mut t = t.clone();
        if let Some(b) = &mut t.background {
            b.mask &= !0x10;
        }
        Cow::Owned(t)
    }
}
