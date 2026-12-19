use super::args::{R, arity, string};
use super::output::emit;
use super::{Ctx, Flow, LispError, Value, charge_bytes};

// ---------------- files ----------------

/// A file opened by `open`: read files are read whole; written ones are written at `close`.
pub struct LispFile {
    pub path: String,
    pub writing: bool,
    pub append: bool,
    pub lines: std::collections::VecDeque<String>,
    /// How far (bytes) `read-char` has read into the first of `lines`.
    pub pos: usize,
    /// The last of `lines` had no terminator in the file, so `read-char` gives no 10 after it.
    pub unterminated: bool,
    pub text: String,
    /// How much (bytes) of `text` a failed `close` of an append stream already put in the file.
    pub written: usize,
}

/// The lines of a file's text, ended by LF or CRLF (a lone CR is data), and whether the last of
/// them had a terminator. `count` is the number of lines (as `str::lines` counts them), so the
/// queue is allocated exactly once.
fn split_lines(t: &str, count: usize) -> (std::collections::VecDeque<String>, bool) {
    // Exact capacity: collecting would grow by doubling and hold unbilled slack.
    let mut lines = std::collections::VecDeque::with_capacity(count);
    lines.extend(t.split_inclusive('\n').map(|l| match l.strip_suffix('\n') {
        Some(l) => l.strip_suffix('\r').unwrap_or(l).to_string(),
        None => l.to_string(),
    }));
    (lines, !t.is_empty() && !t.ends_with('\n'))
}

impl LispFile {
    /// Whether the line at the front is the last and has no terminator in the file, so it is
    /// followed by the end of the file rather than by a line end.
    pub fn at_unterminated_last(&self) -> bool {
        self.unterminated && self.lines.len() == 1
    }
}

/// LISP `open`: a file handle, or nil when the file can't be opened or the automation roots refuse it.
pub(super) fn open(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 3)?;
    let path = string(&a[0])?.to_string();
    let mode = string(&a[1])?.to_ascii_lowercase();
    let (writing, append) = match mode.as_str() {
        "r" => (false, false),
        "w" => (true, false),
        "a" => (true, true),
        _ => {
            return Err(LispError::new(format!("bad argument value: file mode {mode}")));
        }
    };
    let mut f = LispFile {
        path: path.clone(),
        writing,
        append,
        lines: Default::default(),
        pos: 0,
        unterminated: false,
        text: String::new(),
        written: 0,
    };
    if !writing {
        match read_text_file(&path) {
            Some(t) => {
                // Each line has a String header and a separately allocated buffer. Charge a
                // conservative 64 bytes per line for both, including the allocator's minimum
                // allocation size, before collecting so many short lines cannot evade the budget.
                let count = t.lines().count();
                charge_bytes(t.len().saturating_add(count.saturating_mul(64)))?;
                (f.lines, f.unterminated) = split_lines(&t, count);
            }
            None => return Ok(Flow::Value(Value::Nil)),
        }
    } else if crate::file_access::check_write(&path).is_err() || !can_write(&path) {
        return Ok(Flow::Value(Value::Nil));
    }
    let id = ctx.env.next_file;
    ctx.env.next_file = ctx.env.next_file.wrapping_add(1);
    ctx.env.files.insert(id, f);
    Ok(Flow::Value(Value::File(id)))
}

pub(super) fn close(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let Value::File(id) = a[0] else {
        return Err(LispError::bad_arg("streamp", &a[0]));
    };
    let Some(mut f) = ctx.env.files.remove(&id) else {
        return Err(LispError::bad_arg("streamp", &a[0]));
    };
    if f.writing
        && let Err((written, e)) = write_text_file(&f.path, &f.text.as_bytes()[f.written..], f.append)
    {
        // Keep the stream so the buffered output is not lost and CLOSE can be retried. An append
        // stream already put `written` bytes in the file, so the retry resumes after them.
        if f.append {
            f.written += written;
        }
        let msg = format!("cannot write file {}: {e}", f.path);
        ctx.env.files.insert(id, f);
        return Err(LispError::new(msg));
    }
    Ok(Flow::Value(Value::Nil))
}

pub(super) fn read_line(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 1)?;
    let Some(Value::File(id)) = a.first() else {
        return Ok(Flow::Value(Value::Nil));
    };
    // The rest of the line: what `read-char` hasn't read of it yet. Nothing left of an
    // unterminated last line is the end of the file.
    let line = ctx.env.files.get_mut(id).filter(|f| !f.writing).and_then(|f| {
        let last_unterminated = f.at_unterminated_last();
        let l = f.lines.pop_front()?;
        let rest = l.get(std::mem::take(&mut f.pos)..).unwrap_or("").to_string();
        if last_unterminated && rest.is_empty() {
            return None;
        }
        Some(rest)
    });
    Ok(Flow::Value(line.map(|l| Value::str(&l)).unwrap_or_default()))
}

pub(super) fn write_line(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let s = string(&a[0])?;
    emit(ctx, &format!("{s}\n"), a.get(1))?;
    Ok(Flow::Value(Value::Str(s)))
}

pub(super) fn findfile(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    let p = string(&a[0])?;
    Ok(if file_exists(&p) { Value::Str(p) } else { Value::Nil })
}

/// Read a regular text file up to 64 MiB, replacing invalid UTF-8 and returning `None` on read failure.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_text_file(path: impl AsRef<std::path::Path>) -> Option<String> {
    // Read through a byte-limited, regular-file-only reader so a path naming an endless device
    // cannot exhaust memory before the 64 MiB cap is enforced (CWE-400).
    const MAX: usize = 64 * 1024 * 1024;
    crate::file_access::check_read(path.as_ref()).ok()?;
    let bytes = crate::capped_read::read_capped(path.as_ref(), MAX).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Return `None` on the web, where native filesystem paths are unavailable.
#[cfg(target_arch = "wasm32")]
pub fn read_text_file(_path: impl AsRef<std::path::Path>) -> Option<String> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn can_write(path: &str) -> bool {
    std::path::Path::new(path).parent().is_none_or(|d| d.as_os_str().is_empty() || d.exists())
}

#[cfg(target_arch = "wasm32")]
fn can_write(_path: &str) -> bool {
    false
}

/// Write or append `bytes`, doing nothing when the automation roots refuse the path. On failure the
/// error comes with the number of bytes already written to the file.
#[cfg(not(target_arch = "wasm32"))]
fn write_text_file(path: &str, bytes: &[u8], append: bool) -> Result<(), (usize, std::io::Error)> {
    use std::io::Write;
    if crate::file_access::check_write(path).is_err() {
        return Ok(());
    }
    // Opened without blocking and without truncating, so a FIFO with no reader fails at once
    // instead of stalling the interpreter; only a regular file is then truncated and written.
    // O_NOFOLLOW makes a symlink at the path fail instead of truncating or appending to its target.
    let mut o = std::fs::OpenOptions::new();
    o.create(true).write(true).append(append);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let mut f = o.open(path).map_err(|e| (0, e))?;
    if !f.metadata().is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    if !append {
        f.set_len(0).map_err(|e| (0, e))?;
    }
    let mut done = 0;
    while done < bytes.len() {
        match f.write(&bytes[done..]) {
            Ok(0) => return Err((done, std::io::ErrorKind::WriteZero.into())),
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err((done, e)),
        }
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn write_text_file(_path: &str, _bytes: &[u8], _append: bool) -> Result<(), (usize, std::io::Error)> {
    Ok(())
}

/// A file or a folder: routines test whether a module is installed with `(findfile "module/.")`.
/// Outside the automation roots the answer is no.
#[cfg(not(target_arch = "wasm32"))]
pub fn file_exists(path: &str) -> bool {
    let p = std::path::Path::new(path);
    crate::file_access::check_read(p).is_ok() && (p.is_file() || p.is_dir())
}

#[cfg(target_arch = "wasm32")]
pub fn file_exists(_path: &str) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Writing to a FIFO with no reader returns at once, and a regular file is still replaced.
    #[test]
    fn write_to_a_fifo_without_a_reader_does_not_block() {
        // A fresh directory: `create_dir` fails if the name exists, so no stale pipe or planted symlink is reused.
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("cadcraft-lispfifo-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let fifo = dir.join("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let started = std::time::Instant::now();
        assert!(write_text_file(fifo.to_str().unwrap(), b"x", false).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let f = dir.join("f.txt");
        std::fs::write(&f, "long old text").unwrap();
        write_text_file(f.to_str().unwrap(), b"new", false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        write_text_file(f.to_str().unwrap(), b"+", true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new+");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A symlink planted at the destination is not followed: its target stays unchanged.
    #[test]
    fn write_does_not_follow_a_symlink() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("cadcraft-lispsym-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("target.txt");
        std::fs::write(&target, "precious").unwrap();
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        write_text_file(link.to_str().unwrap(), b"evil", false).unwrap_err();
        write_text_file(link.to_str().unwrap(), b"evil", true).unwrap_err();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "precious");
        std::fs::remove_dir_all(&dir).ok();
    }
}
