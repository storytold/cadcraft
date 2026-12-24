//! A page setup that sets the plot offset replaces the offset groups a file held when the reader
//! took them as none (a pair with a bad value), so an explicit 0,0 is saved as 0,0 and not as the
//! file's own bad values; a setup left alone still writes them back as they were (#3821).

use cadcraft_engine::Session;
use cadcraft_engine::doc::Drawing;
use cadcraft_io::{read_dxf, write_dxf};
use serde_json::json;

/// `text` with the value of the one group `code` holding `old` replaced by `new`.
fn set_group(text: &str, code: &str, old: f64, new: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let hits: Vec<usize> =
        (0..lines.len() - 1).filter(|&i| lines[i].trim() == code && lines[i + 1].trim().parse::<f64>().ok() == Some(old)).collect();
    assert_eq!(hits.len(), 1, "group {code} = {old}");
    let mut out = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    out[hits[0] + 1] = new.into();
    out.join("\n") + "\n"
}

/// Whether `text` holds a group `code` whose value is written exactly `raw`.
fn has_raw_group(text: &str, code: &str, raw: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    (0..lines.len() - 1).any(|i| lines[i].trim() == code && lines[i + 1].trim() == raw)
}

/// Whether `text` holds a group `code` with the number `value`.
fn has_group(text: &str, code: &str, value: f64) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    (0..lines.len() - 1).any(|i| lines[i].trim() == code && lines[i + 1].trim().parse::<f64>().ok() == Some(value))
}

/// A session holding the drawing `text` reads as.
fn session_with(text: &str) -> Session {
    let mut s = Session::new();
    *s.doc_mut().unwrap() = read_dxf(text.as_bytes()).expect("reopen");
    s
}

fn saved(s: &Session) -> String {
    write_dxf(s.doc().unwrap())
}

#[test]
fn an_explicit_zero_offset_replaces_the_groups_of_a_pair_the_reader_took_as_none() {
    let mut d = Drawing::new_imperial();
    d.layouts.get_mut(0).expect("Layout1").page.plot_offset = [12.5, 3.25];
    let text = write_dxf(&d);
    // The file, and whether a written text still holds the bad group as the file had it.
    let nan: fn(&str) -> bool = |t| has_raw_group(t, "47", "nan");
    let past_limit: fn(&str) -> bool = |t| has_group(t, "47", 1e12);
    let files = [
        // A good 46 next to a bad 47 makes the pair bad.
        (set_group(&set_group(&text, "46", 12.5, "10.0"), "47", 3.25, "nan"), nan, "nan"),
        // A finite value past the plot offset limit is bad as well.
        (set_group(&set_group(&text, "46", 12.5, "12"), "47", 3.25, "1e12"), past_limit, "1e12"),
    ];
    for (file, kept, raw) in &files {
        let mut s = session_with(file);
        assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.plot_offset, [0.0, 0.0], "{raw}: the pair reads as none");
        // A setup left alone, also after another change, writes the file's own groups back.
        assert!(kept(&saved(&s)), "{raw}: written back as it was");
        s.execute("pagesetup", &json!({"layout": "Layout1", "lineweights": false})).unwrap();
        assert!(kept(&saved(&s)), "{raw}: written back as it was after another setting");
        // An explicit 0,0 is what was read, but it is the user's: both groups are saved as 0.
        s.execute("pagesetup", &json!({"layout": "Layout1", "plotOffset": [0, 0]})).unwrap();
        let out = saved(&s);
        assert!(!kept(&out) && has_group(&out, "46", 0.0) && has_group(&out, "47", 0.0), "{raw}: 0,0 is saved");
        assert!(!has_group(&out, "46", 10.0) && !has_group(&out, "46", 12.0), "{raw}: the good value of the bad pair is gone");
        assert_eq!(read_dxf(out.as_bytes()).unwrap().layouts[0].page.plot_offset, [0.0, 0.0]);
        // A later offset is saved too.
        s.execute("pagesetup", &json!({"layout": "Layout1", "plotOffset": [5, 0]})).unwrap();
        assert_eq!(read_dxf(saved(&s).as_bytes()).unwrap().layouts[0].page.plot_offset, [5.0, 0.0]);
        // Another file: a non-zero offset first, then back to 0,0 (the earlier offset must not stay).
        let mut s = session_with(file);
        s.execute("pagesetup", &json!({"layout": "Layout1", "plotOffset": [5, 0]})).unwrap();
        assert_eq!(read_dxf(saved(&s).as_bytes()).unwrap().layouts[0].page.plot_offset, [5.0, 0.0], "{raw}: 5,0");
        s.execute("pagesetup", &json!({"layout": "Layout1", "plotOffset": [0, 0]})).unwrap();
        let out = saved(&s);
        assert!(!kept(&out) && !has_group(&out, "46", 5.0), "{raw}: back to 0,0 drops the earlier offset");
        assert_eq!(read_dxf(out.as_bytes()).unwrap().layouts[0].page.plot_offset, [0.0, 0.0], "{raw}: 0,0 after 5,0");
    }
    // A file's good pair is written back with its values when the setup is left alone.
    let good = set_group(&text, "46", 12.5, "12.50");
    let s = session_with(&good);
    assert_eq!(s.doc().unwrap().layout("Layout1").unwrap().page.plot_offset, [12.5, 3.25]);
    assert!(has_group(&saved(&s), "46", 12.5), "a good pair is written back as it was");
}
