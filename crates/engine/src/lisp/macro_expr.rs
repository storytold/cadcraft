//! String expressions in menu macros: the `$(function,argument,...)` text that `(menucmd "M=...")`
//! evaluates. Written from Autodesk's public Customization Guide ("DIESEL Functions Reference",
//! "DIESEL Error Message Reference" and "About MODEMACRO Values").
//!
//! Text is copied as it stands, except `$(...)`, which is replaced by its value, and `"..."`, whose
//! inside is copied without being evaluated (`""` in it is one quote). A mistake does not stop the
//! routine: the result holds a mark that says what went wrong ([`SYNTAX`], [`TOO_LONG`],
//! `$(name,??)` for wrong arguments, `$(name)??` for an unknown function).

use super::eval::{Ctx, Flow};
use super::value::{Value, charge_bytes, charge_work};
use super::{LispError, drawing, system};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta, Timelike};

/// A missing right parenthesis or closing quote.
const SYNTAX: &str = "$?";
/// The result grew too long, or took too many steps, and was cut there.
const TOO_LONG: &str = "$(++)";
/// Longest text one expression may be, and the longest it or one argument may give, in bytes.
const MAX_TEXT: usize = 16 << 10;
/// Most functions one expression may call: `eval` can evaluate a variable that evaluates itself.
const MAX_CALLS: usize = 4096;
/// Bytes of a function's text read for one unit of work.
const BYTES_A_STEP: usize = 64;
/// Deepest nesting of functions.
const MAX_DEPTH: usize = 64;
/// Most arguments after the function's name.
const MAX_ARGS: usize = 9;
/// The day number of 1 January 1970 in the DATE system variable, whose days start at midnight.
const UNIX_DAY: i64 = 2_440_588;
const DAY_MS: f64 = 86_400_000.0;

/// `text` with its expressions evaluated.
pub(super) fn evaluate(ctx: &mut Ctx<'_>, text: &str) -> Result<String, LispError> {
    // Read whole before its value's length is known, and again at each level of functions.
    if text.len() > MAX_TEXT {
        return Ok(TOO_LONG.into());
    }
    let mut m = Macro { ctx, now: None, calls: 0, read: 0, stopped: false };
    let out = m.expand(text, 0);
    charge_work((m.calls + m.read / BYTES_A_STEP) as u64);
    charge_bytes(out.len())?;
    Ok(out)
}

struct Macro<'a, 'b> {
    ctx: &'a mut Ctx<'b>,
    /// The moment the whole expression is evaluated at, once it was asked for.
    now: Option<NaiveDateTime>,
    calls: usize,
    /// Bytes of the functions read so far.
    read: usize,
    /// A limit was reached: nothing more is evaluated.
    stopped: bool,
}

/// Wrong arguments.
struct Wrong;
type Res = Result<String, Wrong>;

impl Macro<'_, '_> {
    fn expand(&mut self, text: &str, depth: usize) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find(['$', '"']) {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if let Some(body) = rest.strip_prefix("$(") {
                let Some(end) = call_end(body) else {
                    out.push_str(SYNTAX);
                    rest = "";
                    break;
                };
                let value = self.call(&body[..end], depth);
                out.push_str(&value);
                rest = &body[end + 1..];
            } else if rest.starts_with('"') {
                let Some(end) = quoted_end(rest) else {
                    out.push_str(SYNTAX);
                    rest = "";
                    break;
                };
                out.push_str(&rest[1..end - 1].replace("\"\"", "\""));
                rest = &rest[end..];
            } else {
                out.push('$');
                rest = &rest[1..];
            }
            if self.stopped || out.len() > MAX_TEXT {
                break;
            }
        }
        if !self.stopped {
            out.push_str(rest);
        }
        if out.len() > MAX_TEXT {
            let mut end = MAX_TEXT;
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            out.truncate(end);
            out.push_str(TOO_LONG);
            self.stopped = true;
        }
        out
    }

    /// The value of `$(body)`, or the mark of what is wrong with it.
    fn call(&mut self, body: &str, depth: usize) -> String {
        self.calls += 1;
        if self.calls > MAX_CALLS || depth >= MAX_DEPTH {
            self.stopped = true;
            return TOO_LONG.into();
        }
        self.read += body.len();
        let args = split_args(body);
        let (name, args) = args.split_first().map_or(("", &[][..]), |(n, a)| (n.trim(), a));
        let function = name.to_ascii_lowercase();
        let value = if args.len() > MAX_ARGS { Err(Wrong) } else { self.function(&function, args, depth + 1) };
        match value {
            Ok(Some(v)) => v,
            // A limit reached in an argument shows as such, not as a wrong argument.
            Err(Wrong) if self.stopped => TOO_LONG.into(),
            Err(Wrong) => format!("$({name},??)"),
            Ok(None) => format!("$({name})??"),
        }
    }

    /// `None` for a function there is none of.
    fn function(&mut self, name: &str, args: &[&str], depth: usize) -> Result<Option<String>, Wrong> {
        // These two evaluate only the argument they choose.
        match (name, args) {
            ("if", [test, yes] | [test, yes, _]) => {
                let chosen = if self.number(test, depth)? != 0.0 { Some(yes) } else { args.get(2) };
                return Ok(Some(chosen.map(|a| self.expand(a, depth)).unwrap_or_default()));
            }
            ("nth", [which, items @ ..]) => {
                let n = position(self.number(which, depth)?)?;
                let item = items.get(n).ok_or(Wrong)?;
                return Ok(Some(self.expand(item, depth)));
            }
            ("if" | "nth", _) => return Err(Wrong),
            _ => {}
        }
        let values: Vec<String> = args.iter().map(|a| self.expand(a, depth)).collect();
        if self.stopped {
            return Err(Wrong);
        }
        let v: Vec<&str> = values.iter().map(String::as_str).collect();
        let truth = |b: bool| Ok(if b { "1".to_string() } else { "0".to_string() });
        let compare = |f: fn(f64, f64) -> bool| match v[..] {
            [a, b] => truth(f(number(a)?, number(b)?)),
            _ => Err(Wrong),
        };
        let value: Res = match name {
            "+" => fold(&v, |a, b| a + b),
            "-" => fold(&v, |a, b| a - b),
            "*" => fold(&v, |a, b| a * b),
            "/" => fold(&v, |a, b| a / b),
            "=" => compare(|a, b| a == b),
            "!=" => compare(|a, b| a != b),
            "<" => compare(|a, b| a < b),
            ">" => compare(|a, b| a > b),
            "<=" => compare(|a, b| a <= b),
            ">=" => compare(|a, b| a >= b),
            "and" => bits(&v, |a, b| a & b),
            "or" => bits(&v, |a, b| a | b),
            "xor" => bits(&v, |a, b| a ^ b),
            "eq" => match v[..] {
                [a, b] => truth(a == b),
                _ => Err(Wrong),
            },
            "eval" => match v[..] {
                [text] => Ok(self.expand(text, depth)),
                _ => Err(Wrong),
            },
            "fix" => match v[..] {
                [n] => number(n).and_then(|n| real(n.trunc())),
                _ => Err(Wrong),
            },
            "index" => match v[..] {
                [which, list] => list.split(',').nth(position(number(which)?)?).map(str::to_string).ok_or(Wrong),
                _ => Err(Wrong),
            },
            "strlen" => match v[..] {
                [s] => Ok(s.chars().count().to_string()),
                _ => Err(Wrong),
            },
            "substr" => substr(&v),
            "upper" => match v[..] {
                [s] => Ok(s.to_uppercase()),
                _ => Err(Wrong),
            },
            "getenv" => self.getenv(&v),
            "getvar" => self.getvar(&v),
            "rtos" => self.units(&v, 1..=5, drawing::rtos),
            "angtos" => self.units(&v, 0..=4, drawing::angtos),
            "edtime" => self.edtime(&v),
            _ => return Ok(None),
        };
        value.map(Some)
    }

    fn number(&mut self, arg: &str, depth: usize) -> Result<f64, Wrong> {
        number(&self.expand(arg, depth))
    }

    /// Through `(getenv)`, which keeps the computer's variables from a run confined to folders.
    fn getenv(&mut self, v: &[&str]) -> Res {
        let [name] = v else { return Err(Wrong) };
        match system::getenv(self.ctx, vec![Value::str(name)]) {
            Ok(Flow::Value(Value::Str(s))) => Ok(s.to_string()),
            Ok(_) => Ok(String::new()),
            Err(_) => Err(Wrong),
        }
    }

    /// As `(getvar)` gives it (angles in radians), a point as its coordinates with commas between.
    fn getvar(&mut self, v: &[&str]) -> Res {
        let [name] = v else { return Err(Wrong) };
        let name = name.trim();
        if let Ok(Flow::Value(value)) = drawing::getvar(self.ctx, vec![Value::str(name)])
            && let Some(text) = plain(&value)
        {
            return Ok(text);
        }
        if name.eq_ignore_ascii_case("date") { real(day_number(self.now()?)) } else { Err(Wrong) }
    }

    /// `rtos` and `angtos`: a value, then the mode and precision, the drawing's when left out.
    fn units(&mut self, v: &[&str], modes: std::ops::RangeInclusive<i32>, f: fn(&mut Ctx<'_>, Vec<Value>) -> Result<Flow, LispError>) -> Res {
        let (value, options) = v.split_first().ok_or(Wrong)?;
        let mut args = vec![Value::Real(number(value)?)];
        for o in options {
            args.push(Value::Int(integer(o)?));
        }
        if matches!(args.get(1), Some(Value::Int(m)) if !modes.contains(m)) {
            return Err(Wrong);
        }
        match f(self.ctx, args) {
            Ok(Flow::Value(Value::Str(s))) => Ok(s.to_string()),
            _ => Err(Wrong),
        }
    }

    fn edtime(&mut self, v: &[&str]) -> Res {
        let [time, picture] = v else { return Err(Wrong) };
        let time = number(time)?;
        let t = if time == 0.0 { self.now()? } else { from_day_number(time).ok_or(Wrong)? };
        Ok(picture_time(t, picture))
    }

    /// The same moment for the whole expression.
    fn now(&mut self) -> Result<NaiveDateTime, Wrong> {
        if self.now.is_none() {
            self.now = system::local_now();
        }
        self.now.ok_or(Wrong)
    }
}

/// Where the closing quote of the quoted string at the start of `s` ends.
fn quoted_end(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 1;
    while i < b.len() {
        if b[i] == b'"' {
            if b.get(i + 1) != Some(&b'"') {
                return Some(i + 1);
            }
            i += 1;
        }
        i += 1;
    }
    None
}

/// Calls `f` with each byte outside quoted strings and how many functions are open there, until it
/// returns true; the byte's position. `None` too when a quoted string never ends.
fn scan(s: &str, mut f: impl FnMut(u8, usize) -> bool) -> Option<usize> {
    let b = s.as_bytes();
    let (mut i, mut open) = (0, 0usize);
    while i < b.len() {
        if f(b[i], open) {
            return Some(i);
        }
        match b[i] {
            b'"' => {
                i += quoted_end(&s[i..])?;
                continue;
            }
            b'$' if b.get(i + 1) == Some(&b'(') => {
                open += 1;
                i += 1;
            }
            b')' => open = open.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Where the `)` that closes a function is, in the text after its `$(`.
fn call_end(body: &str) -> Option<usize> {
    scan(body, |c, open| c == b')' && open == 0)
}

/// The parts between a function's own commas, unevaluated. Blanks before an argument are not part
/// of it (the guide writes `$(getvar, date)`); quotes keep them.
fn split_args(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = body;
    while let Some(at) = scan(rest, |c, open| c == b',' && open == 0) {
        parts.push(rest[..at].trim_start());
        rest = &rest[at + 1..];
        // One past the limit is enough to refuse the call.
        if parts.len() > MAX_ARGS + 1 {
            break;
        }
    }
    parts.push(rest.trim_start());
    parts
}

fn number(s: &str) -> Result<f64, Wrong> {
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite()).ok_or(Wrong)
}

fn integer(s: &str) -> Result<i32, Wrong> {
    let n = number(s)?.trunc();
    if (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&n) { Ok(n as i32) } else { Err(Wrong) }
}

/// A place in a list, counted from 0.
fn position(n: f64) -> Result<usize, Wrong> {
    if (0.0..=MAX_TEXT as f64).contains(&n) { Ok(n as usize) } else { Err(Wrong) }
}

/// A number as text: 15 significant digits, no exponent and no zeros at the end.
fn real(n: f64) -> Res {
    // Rounding can take the largest numbers past what a number holds.
    let n = number(&format!("{n:.14e}"))?;
    // `+ 0.0` turns -0 into 0.
    Ok((n + 0.0).to_string())
}

fn fold(v: &[&str], f: fn(f64, f64) -> f64) -> Res {
    let (first, rest) = v.split_first().ok_or(Wrong)?;
    let mut n = number(first)?;
    for s in rest {
        n = f(n, number(s)?);
    }
    real(n)
}

fn bits(v: &[&str], f: fn(i32, i32) -> i32) -> Res {
    let (first, rest) = v.split_first().ok_or(Wrong)?;
    let mut n = integer(first)?;
    for s in rest {
        n = f(n, integer(s)?);
    }
    Ok(n.to_string())
}

/// `$(substr,string,start[,length])`, counted in characters from 1.
fn substr(v: &[&str]) -> Res {
    let (s, start, len) = match v {
        [s, start] => (s, integer(start)?, i32::MAX),
        [s, start, len] => (s, integer(start)?, integer(len)?),
        _ => return Err(Wrong),
    };
    if start < 1 || len < 0 {
        return Err(Wrong);
    }
    Ok(s.chars().skip(start as usize - 1).take(len as usize).collect())
}

fn plain(v: &Value) -> Option<String> {
    match v {
        Value::Int(n) => Some(n.to_string()),
        Value::Real(n) => real(*n).ok(),
        Value::Str(s) => Some(s.to_string()),
        list => list.to_vec().iter().map(plain).collect::<Option<Vec<_>>>().filter(|p| !p.is_empty()).map(|p| p.join(",")),
    }
}

/// The DATE system variable's number for `t`: the day, and the part of it gone since midnight.
fn day_number(t: NaiveDateTime) -> f64 {
    let days = t.date().signed_duration_since(NaiveDate::default()).num_days();
    let ms = f64::from(t.num_seconds_from_midnight()) * 1000.0 + f64::from(t.nanosecond() / 1_000_000);
    (UNIX_DAY + days) as f64 + ms / DAY_MS
}

fn from_day_number(n: f64) -> Option<NaiveDateTime> {
    let day = n.floor();
    let ms = ((n - day) * DAY_MS).round() as i64;
    NaiveDate::default()
        .and_hms_opt(0, 0, 0)?
        .checked_add_signed(TimeDelta::try_days((day as i64).saturating_sub(UNIX_DAY))?)?
        .checked_add_signed(TimeDelta::try_milliseconds(ms)?)
}

/// `picture` with its date and time phrases filled in; anything else is copied.
fn picture_time(t: NaiveDateTime, picture: &str) -> String {
    // Longest first where one phrase starts another. 12-hour phrases need the whole picture.
    const HALVES: [(&str, &str); 4] = [("AM/PM", "%p"), ("am/pm", "%P"), ("A/P", "%p"), ("a/p", "%P")];
    const PHRASES: [(&str, &str); 14] = [
        ("DDDD", "%A"),
        ("DDD", "%a"),
        ("DD", "%d"),
        ("D", "%-d"),
        ("MONTH", "%B"),
        ("MON", "%b"),
        ("MSEC", "%3f"),
        ("MO", "%m"),
        ("MM", "%M"),
        ("M", "%-m"),
        ("YYYY", "%Y"),
        ("YY", "%y"),
        ("SS", "%S"),
        ("HH", ""),
    ];
    let twelve = HALVES.iter().any(|(p, _)| picture.contains(p));
    let mut out = String::new();
    let mut rest = picture;
    'text: while let Some(c) = rest.chars().next() {
        for (phrase, format) in HALVES {
            if let Some(r) = rest.strip_prefix(phrase) {
                let half = t.format(format).to_string();
                out.push_str(if phrase.len() == 3 { &half[..1] } else { &half });
                rest = r;
                continue 'text;
            }
        }
        for (phrase, format) in PHRASES.into_iter().chain([("H", "")]) {
            if let Some(r) = rest.strip_prefix(phrase) {
                let format = match (phrase, twelve) {
                    ("HH", true) => "%I",
                    ("HH", false) => "%H",
                    ("H", true) => "%-I",
                    ("H", false) => "%-H",
                    _ => format,
                };
                out.push_str(&t.format(format).to_string());
                rest = r;
                continue 'text;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}
