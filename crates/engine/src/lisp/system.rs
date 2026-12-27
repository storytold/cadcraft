//! Files and folders (`vl-file-*`, `vl-directory-files`, `vl-mkdir`), environment variables
//! (`getenv`, `setenv`), object snaps (`osnap`), command and symbol names (`getcname`,
//! `snvalid`, `atoms-family`) and small helpers (`boole`, `vl-string-position`,
//! `vl-string-elt`, `vl-string-mismatch`, `read-char`, `write-char`).
//!
//! The file functions answer nil where the file system says no, as AutoLISP does; the web build
//! has no file system, so there they always do.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use cadcraft_geom::Vec2;

use super::LispError;
use super::builtins::{args_err, emit};
use super::eval::{Ctx, Flow};
use super::value::{Sym, Value, charge_bytes, check_string_len};

type R = Result<Value, LispError>;

fn arity(a: &[Value], min: usize, max: usize) -> Result<(), LispError> {
    if a.len() < min {
        return Err(args_err(true));
    }
    if a.len() > max {
        return Err(args_err(false));
    }
    Ok(())
}

fn string(v: &Value) -> Result<String, LispError> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        other => Err(LispError::bad_arg("stringp", other)),
    }
}

fn int(v: &Value) -> Result<i32, LispError> {
    match v {
        Value::Int(i) => Ok(*i),
        other => Err(LispError::bad_arg("fixnump", other)),
    }
}

/// Most names `vl-directory-files` lists.
const MAX_DIR_ENTRIES: usize = 100_000;

// ---------------- files and folders ----------------

#[cfg(not(target_arch = "wasm32"))]
mod fs {
    use std::path::Path;

    use crate::file_access::{check_read, check_write};

    pub fn copy(src: &str, dst: &str, append: bool) -> Option<u64> {
        check_read(src).ok()?;
        check_write(dst).ok()?;
        if !Path::new(src).is_file() {
            return None;
        }
        if append {
            // Streamed through a fixed buffer, never read whole. Appending a file to itself (the
            // same file under another name, by symlink) is refused, and the copy stops at the
            // source's size when it began, so a hard link to the destination can't grow forever.
            let canon = |p: &str| std::fs::canonicalize(p).ok();
            let (cs, cd) = (canon(src)?, canon(dst)?);
            if cs == cd {
                return None;
            }
            let from = std::fs::File::open(src).ok()?;
            let len = from.metadata().ok()?.len();
            // O_NOFOLLOW: a symlink planted at the destination is refused, not appended through.
            let mut options = std::fs::OpenOptions::new();
            options.append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW);
            }
            let mut to = options.open(dst).ok()?;
            std::io::copy(&mut std::io::Read::take(from, len), &mut to).ok()
        } else if Path::new(dst).exists() {
            // Never over an existing file.
            None
        } else {
            std::fs::copy(src, dst).ok()
        }
    }
    pub fn delete(p: &str) -> bool {
        check_write(p).is_ok() && Path::new(p).is_file() && std::fs::remove_file(p).is_ok()
    }
    pub fn rename(from: &str, to: &str) -> bool {
        check_write(from).is_ok()
            && check_write(to).is_ok()
            && Path::new(from).exists()
            && !Path::new(to).exists()
            && std::fs::rename(from, to).is_ok()
    }
    pub fn size(p: &str) -> Option<u64> {
        check_read(p).ok()?;
        let m = std::fs::metadata(p).ok()?;
        Some(if m.is_dir() { 0 } else { m.len() })
    }
    pub fn modified(p: &str) -> Option<i64> {
        check_read(p).ok()?;
        let m = std::fs::metadata(p).ok()?.modified().ok()?;
        let d = m.duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(d.as_millis()).ok()
    }
    pub fn is_dir(p: &str) -> bool {
        check_read(p).is_ok() && Path::new(p).is_dir()
    }
    pub fn mkdir(p: &str) -> bool {
        check_write(p).is_ok() && !Path::new(p).exists() && std::fs::create_dir(p).is_ok()
    }
    /// (name, is a folder) of every entry, `.` and `..` first, up to `max`.
    pub fn list(dir: &str, max: usize) -> Option<Vec<(String, bool)>> {
        let dir = if dir.is_empty() { "." } else { dir };
        check_read(dir).ok()?;
        let rd = std::fs::read_dir(dir).ok()?;
        let mut out = vec![(".".to_string(), true), ("..".to_string(), true)];
        for e in rd.flatten().take(max) {
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            out.push((e.file_name().to_string_lossy().into_owned(), is_dir));
        }
        Some(out)
    }
}

#[cfg(target_arch = "wasm32")]
mod fs {
    pub fn copy(_src: &str, _dst: &str, _append: bool) -> Option<u64> {
        None
    }
    pub fn delete(_p: &str) -> bool {
        false
    }
    pub fn rename(_from: &str, _to: &str) -> bool {
        false
    }
    pub fn size(_p: &str) -> Option<u64> {
        None
    }
    pub fn modified(_p: &str) -> Option<i64> {
        None
    }
    pub fn is_dir(_p: &str) -> bool {
        false
    }
    pub fn mkdir(_p: &str) -> bool {
        false
    }
    pub fn list(_dir: &str, _max: usize) -> Option<Vec<(String, bool)>> {
        None
    }
}

fn int_value(n: u64) -> Value {
    Value::Int(i32::try_from(n).unwrap_or(i32::MAX))
}

/// `(vl-file-copy source dest [append])`: the bytes copied, or nil. An existing `dest` is only
/// ever appended to.
pub(super) fn vl_file_copy(a: &[Value]) -> R {
    arity(a, 2, 3)?;
    let append = a.get(2).is_some_and(|v| !v.is_nil());
    Ok(fs::copy(&string(&a[0])?, &string(&a[1])?, append).map(int_value).unwrap_or_default())
}
pub(super) fn vl_file_delete(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    Ok(Value::bool(fs::delete(&string(&a[0])?)))
}
pub(super) fn vl_file_rename(a: &[Value]) -> R {
    arity(a, 2, 2)?;
    Ok(Value::bool(fs::rename(&string(&a[0])?, &string(&a[1])?)))
}
/// `(vl-file-size file)`: its size in bytes, 0 for a folder, nil when there is none.
pub(super) fn vl_file_size(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    Ok(fs::size(&string(&a[0])?).map(int_value).unwrap_or_default())
}
pub(super) fn vl_file_directory_p(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    Ok(Value::bool(fs::is_dir(&string(&a[0])?)))
}
pub(super) fn vl_mkdir(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    Ok(Value::bool(fs::mkdir(&string(&a[0])?)))
}

/// `(vl-file-systime file)`: when it was last changed, in the computer's local time, as
/// `(year month weekday day hours minutes seconds)` on Windows and
/// `(year month weekday day hours minutes seconds milliseconds)` elsewhere (weekday 0 is Sunday).
/// When the zone lookup fails the time is given in UTC, so an existing file never reads as missing.
pub(super) fn vl_file_systime(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    let Some(ms) = fs::modified(&string(&a[0])?) else { return Ok(Value::Nil) };
    let Some(parts) = systime(ms, local_offset_secs(ms).unwrap_or(0)) else { return Ok(Value::Nil) };
    let n = if cfg!(windows) { 7 } else { 8 };
    Ok(Value::list(parts.into_iter().take(n).map(|v| Value::Int(v as i32)).collect::<Vec<_>>()))
}

/// `ms` clamped to years 1601..=9999, the range every platform's zone lookup handles.
#[cfg(not(target_arch = "wasm32"))]
fn zone_lookup_ms(ms: i64) -> i64 {
    use chrono::NaiveDate;
    let ends = |y, mo, d, h, mi, s| NaiveDate::from_ymd_opt(y, mo, d).and_then(|d| d.and_hms_opt(h, mi, s)).map(|t| t.and_utc().timestamp_millis());
    match (ends(1601, 1, 1, 0, 0, 0), ends(9999, 12, 31, 23, 59, 59)) {
        (Some(lo), Some(hi)) => ms.clamp(lo, hi),
        _ => ms,
    }
}

/// The computer's offset from UTC at the instant `ms` (milliseconds since 1970), in seconds east
/// of UTC; 0 where there is no time zone to ask (the web); `None` when the zone lookup fails (the
/// caller then uses UTC). The instant is clamped to years 1601..=9999 first.
#[cfg(not(target_arch = "wasm32"))]
fn local_offset_secs(ms: i64) -> Option<i32> {
    use chrono::{Local, Offset, TimeZone};
    let t = chrono::DateTime::from_timestamp_millis(zone_lookup_ms(ms))?.naive_utc();
    // The clamp avoids chrono's known panics in the local-zone lookup; catch_unwind only guards the
    // unknown ones (the crash-report hook still fires if it ever triggers).
    std::panic::catch_unwind(|| Local.offset_from_utc_datetime(&t).fix().local_minus_utc()).ok()
}

#[cfg(target_arch = "wasm32")]
fn local_offset_secs(_ms: i64) -> Option<i32> {
    Some(0)
}

/// The computer's date and time now, in its time zone (UTC if the zone lookup fails).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn local_now() -> Option<chrono::NaiveDateTime> {
    let now = chrono::Utc::now();
    let offset = local_offset_secs(now.timestamp_millis()).unwrap_or(0);
    now.naive_utc().checked_add_signed(chrono::TimeDelta::try_seconds(i64::from(offset))?)
}

/// The web build has no clock here.
#[cfg(target_arch = "wasm32")]
pub(super) fn local_now() -> Option<chrono::NaiveDateTime> {
    None
}

/// Milliseconds since 1970 as (year month weekday day hours minutes seconds ms) at `offset_secs`
/// east of UTC; `None` outside the calendar's range or for an offset of a day or more.
fn systime(ms: i64, offset_secs: i32) -> Option<[i64; 8]> {
    use chrono::{Datelike, Timelike};
    let zone = chrono::FixedOffset::east_opt(offset_secs)?;
    // Checked addition: the shifted instant may fall off the end of the calendar.
    let t = chrono::DateTime::from_timestamp_millis(ms)?
        .naive_utc()
        .checked_add_signed(chrono::TimeDelta::try_seconds(i64::from(zone.local_minus_utc()))?)?;
    Some([
        i64::from(t.year()),
        i64::from(t.month()),
        i64::from(t.weekday().num_days_from_sunday()),
        i64::from(t.day()),
        i64::from(t.hour()),
        i64::from(t.minute()),
        i64::from(t.second()),
        i64::from(t.nanosecond() / 1_000_000),
    ])
}

/// `(vl-directory-files [directory pattern what])`: the names in a folder matching `pattern`
/// (`*` and `?`, case-insensitive); `what` -1 lists folders only, 1 files only, nil or 0 both.
/// Sorted, so a routine sees the same order on every system.
pub(super) fn vl_directory_files(a: &[Value]) -> R {
    arity(a, 0, 3)?;
    let dir = match a.first() {
        None | Some(Value::Nil) => String::new(),
        Some(v) => string(v)?,
    };
    let pattern = match a.get(1) {
        None | Some(Value::Nil) => "*".to_string(),
        Some(v) => string(v)?,
    };
    let what = match a.get(2) {
        None | Some(Value::Nil) => 0,
        Some(v) => int(v)?,
    };
    let Some(entries) = fs::list(&dir, MAX_DIR_ENTRIES) else { return Ok(Value::Nil) };
    let pattern = if pattern == "*.*" { "*".to_string() } else { pattern };
    let mut names: Vec<String> = entries
        .into_iter()
        .filter(|(_, is_dir)| match what {
            -1 => *is_dir,
            1 => !*is_dir,
            _ => true,
        })
        .map(|(n, _)| n)
        .filter(|n| glob(&n.to_lowercase(), &pattern.to_lowercase()))
        .collect();
    names.sort();
    let mut out = Vec::with_capacity(names.len());
    for n in names {
        charge_bytes(n.len())?;
        out.push(Value::str(&n));
    }
    Ok(if out.is_empty() { Value::Nil } else { Value::list(out) })
}

/// `*` and `?` file-name matching.
fn glob(text: &str, pattern: &str) -> bool {
    let (t, p): (Vec<char>, Vec<char>) = (text.chars().collect(), pattern.chars().collect());
    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ti));
                pi += 1;
            }
            Some(c) if *c == '?' || Some(c) == t.get(ti) => {
                pi += 1;
                ti += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    p.get(pi..).is_some_and(|rest| rest.iter().all(|c| *c == '*'))
}

// ---------------- environment ----------------

/// Variables `setenv` set outside automation roots, by upper-case name. AutoCAD keeps them in its
/// own settings; here they live as long as the program. Under roots ([`crate::file_access`]) they
/// are kept in the session instead ([`super::LispState`]).
fn env_table() -> &'static Mutex<HashMap<String, String>> {
    static T: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Most variables `setenv` keeps in one table.
const MAX_ENV_VARS: usize = 4096;

/// `(getenv name)`: what `setenv` set, else the operating system's variable, else nil. Under
/// automation roots only what `setenv` set under them in this session: an agent held to folders
/// must not read the process's variables, which can hold secrets.
pub(super) fn getenv(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let name = string(&a[0])?;
    let key = name.to_ascii_uppercase();
    let value = if crate::file_access::current().is_some() {
        ctx.s.lisp.confined_env.get(&key).cloned()
    } else {
        let set = env_table().lock().unwrap_or_else(PoisonError::into_inner).get(&key).cloned();
        set.or_else(|| std::env::var(&name).ok())
    };
    Ok(Flow::Value(value.map(|v| Value::str(&v)).unwrap_or_default()))
}

/// `(setenv name value)`: `value`.
pub(super) fn setenv(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let (name, value) = (string(&a[0])?, string(&a[1])?);
    if name.is_empty() {
        return Err(LispError::bad_arg("variable name", &a[0]));
    }
    check_string_len(name.len().saturating_add(value.len()))?;
    let key = name.to_ascii_uppercase();
    if crate::file_access::current().is_some() {
        keep(&mut ctx.s.lisp.confined_env, key, value)?;
    } else {
        keep(&mut env_table().lock().unwrap_or_else(PoisonError::into_inner), key, value)?;
    }
    Ok(Flow::Value(a[1].clone()))
}

/// Put `key` in a table of variables, which holds at most [`MAX_ENV_VARS`].
fn keep(table: &mut HashMap<String, String>, key: String, value: String) -> Result<(), LispError> {
    if table.len() >= MAX_ENV_VARS && !table.contains_key(&key) {
        return Err(LispError::new("too many environment variables"));
    }
    table.insert(key, value);
    Ok(())
}

// ---------------- object snaps ----------------

/// `(osnap point modes)`: the snap point the modes ("_end,_mid", "cen"…) find within the
/// aperture of `point`, or nil.
pub(super) fn osnap(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let p = a[0].as_point().ok_or_else(|| LispError::bad_arg("2D/3D point", &a[0]))?;
    let modes = string(&a[1])?;
    let mut bits = 0u32;
    for m in modes.split(',').map(str::trim).filter(|m| !m.is_empty()) {
        match crate::pointmod::parse_snap(m) {
            Some(b) => bits |= b,
            None => return Ok(Flow::Value(Value::Nil)),
        }
    }
    if bits == 0 {
        return Ok(Flow::Value(Value::Nil));
    }
    let aperture = ctx.s.settings.aperture.max(1.0) * ctx.s.pixel_size();
    let Ok(space) = ctx.s.state().map(|st| st.edit_space()) else { return Ok(Flow::Value(Value::Nil)) };
    let Ok(d) = ctx.s.doc() else { return Ok(Flow::Value(Value::Nil)) };
    let hit = crate::snap::osnap(d, &space, Vec2::new(p[0], p[1]), aperture, bits, None, false);
    let two_d = a[0].iter().count() == 2;
    Ok(Flow::Value(match hit {
        Some(h) if two_d => Value::point(&[h.point.x, h.point.y]),
        Some(h) => Value::point(&[h.point.x, h.point.y, p[2]]),
        None => Value::Nil,
    }))
}

// ---------------- names ----------------

/// `(getcname name)`: a command's other name, as AutoLISP's English and global names pair them:
/// `"line"` gives `"_LINE"`, `"_line"` gives `"LINE"`; nil for a name no command has.
pub(super) fn getcname(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    let name = string(&a[0])?;
    let (global, bare) = match name.strip_prefix('_') {
        Some(b) => (true, b),
        None => (false, name.as_str()),
    };
    let bare = bare.trim_start_matches(['.', '+']);
    if bare.is_empty() || crate::cmd::find_command(bare).is_none() {
        return Ok(Value::Nil);
    }
    let up = bare.to_ascii_uppercase();
    Ok(Value::str(&if global { up } else { format!("_{up}") }))
}

/// `(snvalid name [flag])`: whether `name` may name a symbol table entry (a layer, a style…).
/// With flag 1 a `|` is allowed inside the name, as in an xref-dependent one.
pub(super) fn snvalid(a: &[Value]) -> R {
    arity(a, 1, 2)?;
    let name = string(&a[0])?;
    let bar_ok = a.get(1).is_some_and(|v| matches!(v, Value::Int(1)));
    let ok = !name.is_empty()
        && name.chars().count() <= 255
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && name.chars().all(|c| !c.is_control() && !"<>/\\\":;?*,=`".contains(c))
        && (if bar_ok { !name.starts_with('|') && !name.ends_with('|') } else { !name.contains('|') });
    Ok(Value::bool(ok))
}

/// `(atoms-family format [names])`: the symbols with a value (format 0: symbols, 1: names). With
/// `names`, each name that has one, nil for each that hasn't.
pub(super) fn atoms_family(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let as_names = match int(&a[0])? {
        0 => false,
        1 => true,
        _ => return Err(LispError::bad_arg("format", &a[0])),
    };
    let show = |s: &Sym| if as_names { Value::str(s.name()) } else { Value::Sym(s.clone()) };
    let out = match a.get(1) {
        None | Some(Value::Nil) => {
            let mut syms: Vec<&Sym> = ctx.env.globals.keys().collect();
            syms.sort_by(|x, y| x.name().cmp(y.name()));
            syms.into_iter().map(show).collect::<Vec<_>>()
        }
        Some(list) => {
            let mut out = Vec::new();
            for v in list.iter() {
                let s = Sym::new(&string(&v)?.to_ascii_uppercase());
                out.push(if ctx.env.globals.contains_key(&s) { show(&s) } else { Value::Nil });
            }
            out
        }
    };
    Ok(Flow::Value(Value::list(out)))
}

// ---------------- numbers and strings ----------------

/// `(boole op int1 int2 …)`: a bitwise function given as its truth table: bit 1 where both
/// are set, 2 where only the first is, 4 where only the second is, 8 where neither is (1 AND,
/// 6 XOR, 7 OR, 8 NOR).
pub(super) fn boole(a: &[Value]) -> R {
    arity(a, 2, usize::MAX)?;
    let op = int(&a[0])?;
    let mut acc = int(&a[1])?;
    for v in &a[2..] {
        let x = int(v)?;
        let mut r = 0i32;
        for (bit, set) in [(1, acc & x), (2, acc & !x), (4, !acc & x), (8, !acc & !x)] {
            if op & bit != 0 {
                r |= set;
            }
        }
        acc = r;
    }
    Ok(Value::Int(acc))
}

/// `(vl-string-position code string [start [from-end]])`: where character `code` is, or nil.
pub(super) fn vl_string_position(a: &[Value]) -> R {
    arity(a, 2, 4)?;
    let code = int(&a[0])?;
    let s: Vec<char> = string(&a[1])?.chars().collect();
    let start = match a.get(2) {
        None | Some(Value::Nil) => 0,
        Some(v) => usize::try_from(int(v)?).map_err(|_| LispError::bad_arg("fixnump", v))?,
    };
    let from_end = a.get(3).is_some_and(|v| !v.is_nil());
    let Some(want) = u32::try_from(code).ok().and_then(char::from_u32) else { return Ok(Value::Nil) };
    let found = if from_end {
        // From the end, looking no further back than `start`.
        s.iter().enumerate().rev().take_while(|(i, _)| *i >= start).find(|(_, c)| **c == want).map(|(i, _)| i)
    } else {
        s.iter().enumerate().skip(start).find(|(_, c)| **c == want).map(|(i, _)| i)
    };
    Ok(found.map(|i| Value::Int(i32::try_from(i).unwrap_or(i32::MAX))).unwrap_or_default())
}

/// `(vl-string-elt string position)`: the code of the character at `position` (from 0).
pub(super) fn vl_string_elt(a: &[Value]) -> R {
    arity(a, 2, 2)?;
    let s = string(&a[0])?;
    let i = int(&a[1])?;
    let c = usize::try_from(i).ok().and_then(|i| s.chars().nth(i));
    match c {
        Some(c) => Ok(Value::Int(i32::try_from(u32::from(c)).unwrap_or(0))),
        None => Err(LispError::new(format!("bad argument value: string position out of range {i}"))),
    }
}

/// `(vl-string-mismatch str1 str2 [pos1 pos2 ignore-case])`: how many characters, from `pos1`
/// and `pos2`, the two have in common.
pub(super) fn vl_string_mismatch(a: &[Value]) -> R {
    arity(a, 2, 5)?;
    let (s1, s2) = (string(&a[0])?, string(&a[1])?);
    let pos = |v: Option<&Value>| -> Result<usize, LispError> {
        match v {
            None | Some(Value::Nil) => Ok(0),
            Some(v) => usize::try_from(int(v)?).map_err(|_| LispError::bad_arg("fixnump", v)),
        }
    };
    let (p1, p2) = (pos(a.get(2))?, pos(a.get(3))?);
    let fold = a.get(4).is_some_and(|v| !v.is_nil());
    let same = |x: char, y: char| if fold { x.to_lowercase().eq(y.to_lowercase()) } else { x == y };
    let n = s1.chars().skip(p1).zip(s2.chars().skip(p2)).take_while(|(x, y)| same(*x, *y)).count();
    Ok(Value::Int(i32::try_from(n).unwrap_or(i32::MAX)))
}

/// `(read-char [file])`: the next character's code from a file opened for reading (10 at each
/// line end, but none after a last line the file leaves unterminated), nil at its end or
/// without a file.
pub(super) fn read_char(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 1)?;
    let Some(Value::File(id)) = a.first() else { return Ok(Flow::Value(Value::Nil)) };
    let Some(f) = ctx.env.files.get_mut(id).filter(|f| !f.writing) else { return Err(LispError::bad_arg("streamp", &a[0])) };
    let Some(line) = f.lines.front() else { return Ok(Flow::Value(Value::Nil)) };
    // From a cursor into the line, so reading a long line a character at a time stays linear.
    match line.get(f.pos..).and_then(|rest| rest.chars().next()) {
        Some(c) => {
            f.pos += c.len_utf8();
            Ok(Flow::Value(Value::Int(i32::try_from(u32::from(c)).unwrap_or(0))))
        }
        None => {
            let last_unterminated = f.at_unterminated_last();
            f.lines.pop_front();
            f.pos = 0;
            if last_unterminated {
                return Ok(Flow::Value(Value::Nil));
            }
            Ok(Flow::Value(Value::Int(10)))
        }
    }
}

/// `(write-char code [file])`: writes one character; `code`.
pub(super) fn write_char(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let code = int(&a[0])?;
    let c = u32::try_from(code).ok().and_then(char::from_u32).ok_or_else(|| LispError::bad_arg("character code", &a[0]))?;
    emit(ctx, &c.to_string(), a.get(1))?;
    Ok(Flow::Value(Value::Int(code)))
}

pub(super) fn t(_a: &[Value]) -> R {
    Ok(Value::t())
}
pub(super) fn nil(_a: &[Value]) -> R {
    Ok(Value::Nil)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn file_builtins_honor_automation_roots() {
        use crate::file_access::{AutomationRoots, confine};

        let fixture = std::env::temp_dir().join(format!("cadcraft-lisp-roots-{}", std::process::id()));
        let allowed = fixture.join("allowed");
        std::fs::create_dir_all(&allowed).unwrap();
        let path = |parent: &std::path::Path, name| parent.join(name).to_string_lossy().into_owned();
        let source = path(&allowed, "source.txt");
        let destination = path(&allowed, "destination.txt");
        let outside = path(&fixture, "fixture.txt");
        let outside_destination = path(&fixture, "outside-destination.txt");
        let outside_folder = path(&fixture, "outside-folder");
        std::fs::write(&source, b"sample").unwrap();
        std::fs::write(&outside, b"fixture").unwrap();

        let roots = AutomationRoots::new(Some(&allowed), Some(&allowed)).unwrap();
        confine(roots.as_ref(), || {
            assert_eq!(fs::size(&source), Some(6));
            assert_eq!(fs::size(&outside), None);
            assert_eq!(fs::modified(&outside), None);
            assert!(!fs::is_dir(&fixture.to_string_lossy()));
            assert!(fs::list(&fixture.to_string_lossy(), 10).is_none());
            assert!(!fs::delete(&outside));
            assert!(!fs::rename(&outside, &destination));
            assert!(!fs::rename(&source, &outside_destination));
            assert_eq!(fs::copy(&outside, &destination, false), None);
            assert_eq!(fs::copy(&source, &outside_destination, false), None);
            assert!(!fs::mkdir(&outside_folder));

            assert_eq!(fs::copy(&source, &destination, false), Some(6));
            assert!(fs::delete(&destination));
        });
        assert_eq!(std::fs::read(&outside).unwrap(), b"fixture");
        assert!(!std::path::Path::new(&outside_destination).exists());
        assert!(!std::path::Path::new(&outside_folder).exists());
        std::fs::remove_dir_all(fixture).unwrap();
    }

    #[test]
    fn systime_turns_milliseconds_into_a_utc_date() {
        // 2026-10-16 09:05:07.250 UTC, a Friday.
        let ms = 1_792_141_507_250;
        assert_eq!(systime(ms, 0), Some([2026, 10, 5, 16, 9, 5, 7, 250]));
        assert_eq!(systime(0, 0), Some([1970, 1, 4, 1, 0, 0, 0, 0]));
        // Before 1970 and on a leap day.
        assert_eq!(systime(-86_400_000, 0), Some([1969, 12, 3, 31, 0, 0, 0, 0]));
        assert_eq!(systime(951_782_400_000, 0), Some([2000, 2, 2, 29, 0, 0, 0, 0]));
        assert_eq!(systime(i64::MAX, 0), None);
    }

    #[test]
    fn systime_applies_the_local_offset() {
        // 2026-10-16 23:30:00 UTC, a Friday: two hours east is 01:30 on Saturday the 17th.
        let late = 1_792_193_400_000;
        assert_eq!(systime(late, 2 * 3600), Some([2026, 10, 6, 17, 1, 30, 0, 0]));
        // 2026-10-16 02:00:00 UTC: five hours west is 21:00 on Thursday the 15th.
        let early = 1_792_116_000_000;
        assert_eq!(systime(early, -5 * 3600), Some([2026, 10, 4, 15, 21, 0, 0, 0]));
        // A half-hour zone keeps its minutes.
        assert_eq!(systime(early, 5 * 3600 + 1800), Some([2026, 10, 5, 16, 7, 30, 0, 0]));
    }

    #[test]
    fn systime_at_the_calendar_ends_is_none_not_an_overflow() {
        let max = chrono::DateTime::<chrono::Utc>::MAX_UTC.timestamp_millis();
        let min = chrono::DateTime::<chrono::Utc>::MIN_UTC.timestamp_millis();
        assert_eq!(systime(max, 3600), None);
        assert_eq!(systime(min, -3600), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn zone_lookup_ms_keeps_instants_in_range() {
        // 1601-01-01T00:00:00Z and 9999-12-31T23:59:59Z in milliseconds since 1970.
        let (lo, hi) = (-11_644_473_600_000, 253_402_300_799_000);
        for ms in [
            i64::MAX,
            i64::MIN,
            chrono::DateTime::<chrono::Utc>::MAX_UTC.timestamp_millis(),
            chrono::DateTime::<chrono::Utc>::MIN_UTC.timestamp_millis(),
        ] {
            let c = zone_lookup_ms(ms);
            assert!((lo..=hi).contains(&c), "{ms} -> {c}");
        }
        assert_eq!(zone_lookup_ms(i64::MAX), hi);
        assert_eq!(zone_lookup_ms(i64::MIN), lo);
        // 2020-01-01T00:00:00Z is left alone.
        assert_eq!(zone_lookup_ms(1_577_836_800_000), 1_577_836_800_000);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn local_offset_secs_is_a_real_offset_on_extreme_instants() {
        for ms in [
            chrono::DateTime::<chrono::Utc>::MAX_UTC.timestamp_millis(),
            chrono::DateTime::<chrono::Utc>::MIN_UTC.timestamp_millis(),
            i64::MAX,
            i64::MIN,
            0,
        ] {
            let offset = local_offset_secs(ms);
            assert!(offset.is_some_and(|o| o.abs() < 86_400), "{ms}: {offset:?}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn vl_file_systime_lists_an_existing_file() {
        let dir = std::env::temp_dir().join(format!("cadcraft-systime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, b"x").unwrap();
        let got = vl_file_systime(&[Value::str(&file.to_string_lossy())]).unwrap();
        let n = if cfg!(windows) { 7 } else { 8 };
        assert_eq!(got.to_vec().len(), n);
        assert!(matches!(got.to_vec().first(), Some(Value::Int(y)) if *y >= 2020));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn systime_refuses_hostile_input() {
        for offset in [-25 * 3600, 25 * 3600, i32::MIN, i32::MAX, 86_400, -86_400] {
            assert_eq!(systime(0, offset), None, "offset {offset}");
        }
        for ms in [i64::MAX, i64::MIN] {
            assert_eq!(systime(ms, 25 * 3600), None);
            assert_eq!(systime(ms, -25 * 3600), None);
            assert_eq!(systime(ms, 3600), None);
            assert_eq!(systime(ms, 0), None);
        }
    }

    /// A file appended to itself, or to another name for it, is refused and left as it was; a
    /// large source is streamed in (the appended bytes are all there), and the existing rules hold:
    /// no append to a missing file, no copy over an existing one.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn copy_streams_and_never_grows_a_file_into_itself() {
        let dir = std::env::temp_dir().join(format!("cadcraft-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let (a, b, c) = (p("a.bin"), p("b.bin"), p("c.bin"));

        // 9 MiB of a repeating pattern: more than any one buffer.
        let chunk: Vec<u8> = (0..=255u8).collect();
        let mut data = Vec::new();
        for _ in 0..(9 << 12) {
            data.extend_from_slice(&chunk);
        }
        std::fs::write(&a, &data).unwrap();
        std::fs::write(&b, b"head").unwrap();
        assert_eq!(fs::copy(&a, &b, true), Some(data.len() as u64));
        let got = std::fs::read(&b).unwrap();
        assert_eq!((got.len(), got.get(..4), got.get(4..)), (data.len() + 4, Some(&b"head"[..]), Some(&data[..])));

        // Itself: refused, unchanged.
        assert_eq!(fs::copy(&a, &a, true), None);
        assert_eq!(std::fs::metadata(&a).unwrap().len(), data.len() as u64);
        // Itself under another path (a dot segment).
        let alias = format!("{}{}.{}a.bin", dir.to_string_lossy(), std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR);
        assert_eq!(fs::copy(&a, &alias, true), None);
        assert_eq!(std::fs::metadata(&a).unwrap().len(), data.len() as u64);

        // Without append: a new file is made, an existing one is never overwritten; append needs
        // the destination to exist.
        assert_eq!(fs::copy(&a, &c, false), Some(data.len() as u64));
        assert_eq!(fs::copy(&a, &c, false), None);
        assert_eq!(fs::copy(&a, &p("missing.bin"), true), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Appending onto a symlink planted at the destination is refused: its target stays unchanged.
    #[cfg(unix)]
    #[test]
    fn copy_append_does_not_follow_a_symlink() {
        let dir = std::env::temp_dir().join(format!("cadcraft-copysym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let (src, target, link) = (p("src.txt"), p("target.txt"), p("link.txt"));
        std::fs::write(&src, "evil").unwrap();
        std::fs::write(&target, "precious").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(fs::copy(&src, &link, true), None);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "precious");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn glob_matches_stars_and_question_marks() {
        assert!(glob("plan.lsp", "*.lsp"));
        assert!(glob("plan.lsp", "p?an.*"));
        assert!(!glob("plan.dwg", "*.lsp"));
        assert!(glob("a", "*"));
        assert!(glob("", "*"));
        assert!(!glob("ab", "a"));
        assert!(glob("abcabc", "*bc"));
    }
}
