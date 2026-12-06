use super::args::{arity, string};
use super::{Ctx, Flow, LispError, Value};

// ---------------- the Windows registry ----------------
//
// `vl-registry-read`, `-write` and `-delete`. A failure (missing key, no permission, a type we do
// not map) is nil, as in AutoLISP; only a wrong argument type is an error. A routine can come with
// a drawing, so access is confined, and every refusal is nil with a line on the command line that
// says why:
// - under the automation interface (`file_access` roots in force) none of the three runs, as an
//   agent must not reach past its roots;
// - writes and deletes reach only CADCraft's own key, `HKEY_CURRENT_USER\Software\CADCraft` and
//   below. Reads reach any key, as the LISP file functions read any file outside automation:
//   routines read settings such as `HKEY_CURRENT_USER\Control Panel\International` (the decimal
//   and list separators) or where another program is installed (`HKEY_LOCAL_MACHINE\SOFTWARE`);
// - off Windows, and on the web, there is no registry.

/// Longest key path or value name accepted, in characters (the registry's own limits are 255 per
/// key name and 16383 per value name).
#[cfg(windows)]
const MAX_NAME: usize = 16_383;

/// The key, below `HKEY_CURRENT_USER`, that writes and deletes are confined to.
const OWN_KEY: [&str; 2] = ["Software", "CADCraft"];

/// `(vl-registry-read regkey [valname])`: a string (REG_SZ, REG_EXPAND_SZ), an integer (REG_DWORD) or nil.
pub(super) fn vl_registry_read(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    answer(ctx, "vl-registry-read", read(&a))
}

/// `(vl-registry-write regkey [valname [value]])`: creates the key as needed; returns the value or
/// nil. Without a value, an empty string is written; without a value name, the default value.
pub(super) fn vl_registry_write(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    answer(ctx, "vl-registry-write", write(&a))
}

/// `(vl-registry-delete regkey [valname])`: T when deleted. Without a value name, deletes the key
/// (only when it has no subkeys).
pub(super) fn vl_registry_delete(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    answer(ctx, "vl-registry-delete", delete(&a))
}

/// What a call gives: a value, or nil with the reason it was refused.
type Outcome = Result<Result<Value, &'static str>, LispError>;

/// The value, or nil after the reason is put on the command line.
fn answer(ctx: &mut Ctx<'_>, f: &str, r: Outcome) -> Result<Flow, LispError> {
    Ok(Flow::Value(match r? {
        Ok(v) => v,
        Err(why) => {
            // What the routine printed so far comes first, as `alert` does.
            let out = std::mem::take(&mut ctx.env.out);
            if !out.is_empty() {
                ctx.s.echo(out);
            }
            ctx.s.echo(format!("{f}: {why}"));
            Value::Nil
        }
    }))
}

/// Why no call may reach the registry here, if none may.
fn barred() -> Option<&'static str> {
    if crate::file_access::current().is_some() {
        return Some("the registry can't be used from the automation interface");
    }
    imp::UNAVAILABLE
}

/// Whether `key` is CADCraft's own key or below it: the only keys a write or delete may touch.
fn own_key(key: &str) -> bool {
    let mut parts = key.trim_matches('\\').split('\\');
    let root = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    (root.eq_ignore_ascii_case("HKEY_CURRENT_USER") || root.eq_ignore_ascii_case("HKCU"))
        && rest.len() >= OWN_KEY.len()
        && rest.iter().zip(OWN_KEY).all(|(p, o)| p.eq_ignore_ascii_case(o))
        // An empty part (`a\\b`) could name another key than the one checked.
        && rest.iter().all(|p| !p.is_empty())
}

const NOT_OWN_KEY: &str = r"only keys under HKEY_CURRENT_USER\Software\CADCraft can be changed";

pub(super) fn read(a: &[Value]) -> Outcome {
    arity(a, 1, 2)?;
    let key = string(&a[0])?;
    let name = optional_name(a.get(1))?;
    if let Some(why) = barred() {
        return Ok(Err(why));
    }
    Ok(Ok(imp::read(&key, &name)))
}

pub(super) fn write(a: &[Value]) -> Outcome {
    arity(a, 1, 3)?;
    let key = string(&a[0])?;
    let name = optional_name(a.get(1))?;
    let value = a.get(2).cloned().unwrap_or_else(|| Value::str(""));
    if !matches!(value, Value::Str(_) | Value::Int(_)) {
        return Err(LispError::bad_arg("stringp", &value));
    }
    if let Some(why) = barred() {
        return Ok(Err(why));
    }
    if !own_key(&key) {
        return Ok(Err(NOT_OWN_KEY));
    }
    Ok(Ok(if imp::write(&key, &name, &value) { value } else { Value::Nil }))
}

pub(super) fn delete(a: &[Value]) -> Outcome {
    arity(a, 1, 2)?;
    let key = string(&a[0])?;
    let name = a.get(1).filter(|v| !matches!(v, Value::Nil)).map(string).transpose()?;
    if let Some(why) = barred() {
        return Ok(Err(why));
    }
    if !own_key(&key) {
        return Ok(Err(NOT_OWN_KEY));
    }
    Ok(Ok(if imp::delete(&key, name.as_deref()) { Value::sym("T") } else { Value::Nil }))
}

/// A value name; absent or nil names the key's default value.
fn optional_name(v: Option<&Value>) -> Result<std::sync::Arc<str>, LispError> {
    Ok(v.filter(|v| !matches!(v, Value::Nil)).map(string).transpose()?.unwrap_or_default())
}

#[cfg(windows)]
mod imp {
    use super::{MAX_NAME, Value};
    use crate::lisp::value::MAX_STRING;
    use winreg::enums::{
        HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ,
        REG_SZ,
    };
    use winreg::{RegKey, RegValue};

    /// Nothing stands in the way on Windows.
    pub(super) const UNAVAILABLE: Option<&str> = None;

    /// Whether a key path or value name can be passed on: the registry ends a name at a NUL, so one
    /// with a NUL inside would reach another key or value.
    fn usable(name: &str) -> bool {
        name.chars().count() <= MAX_NAME && !name.contains('\0')
    }

    /// Split `HKEY_CURRENT_USER\Software\X` into its root and the path below it (which may be empty).
    fn split(key: &str) -> Option<(RegKey, &str)> {
        if !usable(key) {
            return None;
        }
        let key = key.trim_matches('\\');
        let (root, rest) = key.split_once('\\').unwrap_or((key, ""));
        let hive = match root.to_ascii_uppercase().as_str() {
            "HKEY_CURRENT_USER" | "HKCU" => HKEY_CURRENT_USER,
            "HKEY_LOCAL_MACHINE" | "HKLM" => HKEY_LOCAL_MACHINE,
            "HKEY_CLASSES_ROOT" | "HKCR" => HKEY_CLASSES_ROOT,
            "HKEY_USERS" => HKEY_USERS,
            "HKEY_CURRENT_CONFIG" | "HKCC" => HKEY_CURRENT_CONFIG,
            _ => return None,
        };
        Some((RegKey::predef(hive), rest.trim_matches('\\')))
    }

    pub(super) fn read(key: &str, name: &str) -> Value {
        read_value(key, name).unwrap_or(Value::Nil)
    }

    fn read_value(key: &str, name: &str) -> Option<Value> {
        if !usable(name) {
            return None;
        }
        let (root, path) = split(key)?;
        let k = if path.is_empty() { root } else { root.open_subkey_with_flags(path, KEY_READ).ok()? };
        let raw: RegValue = k.get_raw_value(name).ok()?;
        match raw.vtype {
            REG_DWORD => {
                let bytes: [u8; 4] = raw.bytes.as_slice().try_into().ok()?;
                Some(Value::Int(i32::from_ne_bytes(u32::from_ne_bytes(bytes).to_ne_bytes())))
            }
            REG_SZ | REG_EXPAND_SZ => {
                // Bound the text before decoding: UTF-16 is two bytes per unit, and the stored
                // value ends with a NUL unit, so a string of exactly the limit still passes.
                if raw.bytes.len() / 2 > MAX_STRING + 1 {
                    return None;
                }
                let units: Vec<u16> = raw.bytes.chunks(2).filter_map(|c| <[u8; 2]>::try_from(c).ok()).map(u16::from_le_bytes).collect();
                let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
                let s = String::from_utf16_lossy(units.get(..end)?);
                (s.len() <= MAX_STRING).then(|| Value::str(&s))
            }
            _ => None,
        }
    }

    pub(super) fn write(key: &str, name: &str, value: &Value) -> bool {
        if !usable(name) {
            return false;
        }
        let Some((root, path)) = split(key) else { return false };
        let k = if path.is_empty() {
            root
        } else {
            match root.create_subkey_with_flags(path, KEY_SET_VALUE) {
                Ok((k, _)) => k,
                Err(_) => return false,
            }
        };
        match value {
            Value::Str(s) => k.set_value(name, &s.to_string()).is_ok(),
            Value::Int(i) => k.set_value(name, &u32::from_ne_bytes(i.to_ne_bytes())).is_ok(),
            _ => false,
        }
    }

    pub(super) fn delete(key: &str, name: Option<&str>) -> bool {
        let Some((root, path)) = split(key) else { return false };
        match name {
            Some(n) => {
                if path.is_empty() || !usable(n) {
                    return false;
                }
                root.open_subkey_with_flags(path, KEY_SET_VALUE).and_then(|k| k.delete_value(n)).is_ok()
            }
            None => {
                // RegDeleteKey refuses a key that still has subkeys.
                let Some((parent, leaf)) = path.rsplit_once('\\').map_or(Some(("", path)), Some).filter(|(_, l)| !l.is_empty()) else {
                    return false;
                };
                let p = if parent.is_empty() {
                    root
                } else {
                    match root.open_subkey_with_flags(parent, KEY_READ | KEY_SET_VALUE) {
                        Ok(k) => k,
                        Err(_) => return false,
                    }
                };
                p.delete_subkey(leaf).is_ok()
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Value;

    /// Why every call is nil here.
    pub(super) const UNAVAILABLE: Option<&str> = Some("the registry is only available on Windows");

    pub(super) fn read(_key: &str, _name: &str) -> Value {
        Value::Nil
    }
    pub(super) fn write(_key: &str, _name: &str, _value: &Value) -> bool {
        false
    }
    pub(super) fn delete(_key: &str, _name: Option<&str>) -> bool {
        false
    }
}

#[cfg(test)]
mod own_key_tests {
    use super::own_key;

    /// Writes and deletes reach CADCraft's own key and below, and nothing that only starts like it.
    #[test]
    fn only_cadcraft_s_own_key_and_below_can_be_changed() {
        for k in [r"HKCU\Software\CADCraft", r"HKEY_CURRENT_USER\software\cadcraft\Tools", r"hkcu\Software\CADCraft\a\b\"] {
            assert!(own_key(k), "{k}");
        }
        for k in [
            r"HKCU\Software",
            r"HKCU\Software\CADCraft-other",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            r"HKCU\Environment",
            r"HKLM\Software\CADCraft",
            r"HKEY_USERS\S-1-5-21\Software\CADCraft",
            r"HKCU\Software\\CADCraft",
            r"HKCU\Software\CADCraft\\x",
            r"HKCU",
            "",
        ] {
            assert!(!own_key(k), "{k}");
        }
    }
}

#[cfg(all(test, windows))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{Outcome, Value, delete, read, write};

    fn value(o: Outcome) -> Value {
        o.unwrap().unwrap_or(Value::Nil)
    }

    /// A key path or value name with a NUL inside must not reach the key or value its first part names.
    #[test]
    fn a_nul_inside_a_name_reaches_nothing() {
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(&self.0);
            }
        }
        let path = format!(r"Software\CADCraft\nul-test-{}", std::process::id());
        let _cleanup = Cleanup(path.clone());
        let key = Value::str(&format!(r"HKCU\{path}"));
        let nul_key = Value::str(&format!("HKCU\\{path}\0x"));
        let (name, nul_name) = (Value::str("setting"), Value::str("setting\0suffix"));
        let text = |v: &Value| matches!(v, Value::Str(s) if &**s == "kept");
        assert!(text(&value(write(&[key.clone(), name.clone(), Value::str("kept")]))));
        let nil = |v: Value| matches!(v, Value::Nil);
        for (k, n) in [(&key, &nul_name), (&nul_key, &name)] {
            assert!(nil(value(write(&[k.clone(), n.clone(), Value::str("lost")]))));
            assert!(nil(value(read(&[k.clone(), n.clone()]))));
            assert!(nil(value(delete(&[k.clone(), n.clone()]))));
        }
        assert!(nil(value(delete(&[nul_key]))));
        assert!(text(&value(read(&[key, name]))), "the value is as it was written");
    }
}
