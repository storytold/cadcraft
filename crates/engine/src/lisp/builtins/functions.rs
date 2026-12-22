use std::collections::VecDeque;

use super::args::{R, arity, list_arg, string};
use super::{Arc, Ctx, Flow, LispError, Sym, Value, read, to_text};

// ---------------- functions of functions ----------------

/// A function argument: a function, or a symbol naming one (`'car`, `'1+`).
fn callable(ctx: &Ctx<'_>, f: &Value) -> Result<Value, LispError> {
    match f {
        Value::Sym(s) => {
            let v = crate::lisp::eval::lookup_function(ctx.env, s);
            if matches!(v, Value::Subr(_) | Value::Func(_) | Value::VlaFn(_)) {
                Ok(v)
            } else {
                Err(LispError::new(format!("no function definition: {}", s.name())))
            }
        }
        Value::Subr(_) | Value::Func(_) | Value::VlaFn(_) => Ok(f.clone()),
        // A quoted lambda expression: '(lambda (x) …).
        Value::Cons(c) if c.car.as_sym().is_some_and(|s| s.name() == "LAMBDA") => {
            let def = c.cdr.clone();
            let arglist = def.car();
            if !arglist.is_list() {
                return Err(LispError::bad_arg("listp", &arglist));
            }
            let (mut params, mut locals, mut slash) = (Vec::new(), Vec::new(), false);
            for p in arglist.iter() {
                let Value::Sym(s) = p else { return Err(LispError::bad_arg("symbolp", &p)) };
                if s.name() == "/" {
                    slash = true;
                } else if slash {
                    locals.push(s);
                } else {
                    params.push(s);
                }
            }
            Ok(Value::Func(Arc::new(crate::lisp::value::Func { name: None, params, locals, body: def.cdr() })))
        }
        other => Err(LispError::new(format!("bad function: {}", to_text(other, true)))),
    }
}

pub(super) fn apply(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let f = callable(ctx, &a[0])?;
    Ok(Flow::Call(f, list_arg(&a[1])?))
}

pub(super) fn mapcar(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, usize::MAX)?;
    let f = callable(ctx, &a[0])?;
    for l in &a[1..] {
        list_arg(l)?;
    }
    Ok(Flow::Map(f, a[1..].to_vec()))
}

pub(super) fn eval_fn(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    Ok(Flow::Eval(a[0].clone()))
}

pub(super) fn set(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let Value::Sym(s) = &a[0] else { return Err(LispError::bad_arg("symbolp", &a[0])) };
    ctx.env.set(s, a[1].clone());
    Ok(Flow::Value(a[1].clone()))
}

pub(super) fn boundp(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let Value::Sym(s) = &a[0] else { return Err(LispError::bad_arg("symbolp", &a[0])) };
    Ok(Flow::Value(Value::bool(ctx.env.globals.contains_key(s))))
}

pub(super) fn vl_symbol_value(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let Value::Sym(s) = &a[0] else { return Err(LispError::bad_arg("symbolp", &a[0])) };
    Ok(Flow::Value(crate::lisp::eval::lookup(ctx.env, s)))
}

pub(super) fn vl_sort(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let f = callable(ctx, &a[1])?;
    let items = list_arg(&a[0])?;
    Ok(Flow::Walk(f, Box::new(Walk::Sort(MergeSort::new(items)))))
}

/// A built-in that calls a function again and again: `vl-sort` for each comparison, and
/// `vl-remove-if`, `vl-remove-if-not`, `vl-member-if`, `vl-every` and `vl-some` for each item. It
/// hands the machine one call at a time ([`Flow::Walk`]), which makes it as it makes any call: a
/// LISP function's steps are the routine's, so a slice can end inside one, the window gets its
/// frame and Esc stops the routine there.
pub enum Walk {
    /// `vl-remove-if` and `vl-remove-if-not` (`keep_true`): the item being tested, the ones after
    /// it, and the ones kept, those whose test gave nil (true for `keep_true`).
    Filter { item: Value, rest: std::vec::IntoIter<Value>, kept: Vec<Value>, keep_true: bool },
    /// `vl-member-if`: the list from the item being tested.
    MemberIf(Value),
    /// `vl-every` (`every`) and `vl-some`: the lists from the items being tested.
    EverySome { lists: Vec<Value>, every: bool },
    /// `vl-sort`.
    Sort(MergeSort),
}

/// What a [`Walk`] wants next.
pub enum Next {
    /// A call of its function with these arguments, whose value it gets.
    Call(Vec<Value>),
    /// Nothing more: the built-in's value.
    Done(Value),
}

impl Walk {
    /// The call to make next, given the value the last one returned (`None` before the first), or
    /// the built-in's value.
    pub(crate) fn advance(&mut self, last: Option<Value>) -> Next {
        match self {
            Walk::Filter { item, rest, kept, keep_true } => {
                if let Some(r) = last
                    && r.is_nil() != *keep_true
                {
                    kept.push(std::mem::take(item));
                }
                match rest.next() {
                    Some(v) => {
                        *item = v.clone();
                        Next::Call(vec![v])
                    }
                    None => Next::Done(Value::list(std::mem::take(kept))),
                }
            }
            Walk::MemberIf(list) => {
                if let Some(r) = last {
                    if !r.is_nil() {
                        return Next::Done(std::mem::take(list));
                    }
                    *list = list.cdr();
                }
                match list {
                    Value::Cons(c) => Next::Call(vec![c.car.clone()]),
                    _ => Next::Done(Value::Nil),
                }
            }
            Walk::EverySome { lists, every } => {
                if let Some(r) = last {
                    if *every && r.is_nil() {
                        return Next::Done(Value::Nil);
                    }
                    if !*every && !r.is_nil() {
                        return Next::Done(r);
                    }
                    *lists = lists.iter().map(Value::cdr).collect();
                }
                if lists.iter().any(|l| !matches!(l, Value::Cons(_))) {
                    return Next::Done(Value::bool(*every));
                }
                Next::Call(lists.iter().map(Value::car).collect())
            }
            Walk::Sort(sort) => sort.advance(last),
        }
    }
}

/// `vl-sort`'s stable merge sort, one comparison at a time. It splits and merges as a recursive
/// merge sort does, both halves sorted, the left one first, before they merge, so the comparator
/// is asked the same questions in the same order: whether the right half's next item goes before
/// the left half's.
pub struct MergeSort {
    /// Lists still to sort, and merges of the last two sorted ones, the next one last.
    todo: Vec<SortTask>,
    /// Sorted lists waiting for their merge, the right one last.
    sorted: Vec<Vec<Value>>,
    /// The merge under way.
    merge: Option<Merge>,
}

enum SortTask {
    Sort(Vec<Value>),
    Merge,
}

/// What is left of the two lists being merged, and what was taken from them.
struct Merge {
    left: VecDeque<Value>,
    right: VecDeque<Value>,
    out: Vec<Value>,
}

impl MergeSort {
    fn new(items: Vec<Value>) -> MergeSort {
        MergeSort { todo: vec![SortTask::Sort(items)], sorted: Vec::new(), merge: None }
    }

    fn advance(&mut self, last: Option<Value>) -> Next {
        // The comparator said whether the right list's next item goes first.
        if let (Some(r), Some(m)) = (last, self.merge.as_mut()) {
            let from = if r.is_nil() { &mut m.left } else { &mut m.right };
            m.out.extend(from.pop_front());
        }
        loop {
            if let Some(Merge { left, right, .. }) = &self.merge
                && let (Some(x), Some(y)) = (left.front(), right.front())
            {
                return Next::Call(vec![y.clone(), x.clone()]);
            }
            if let Some(Merge { left, right, mut out }) = self.merge.take() {
                // One list is used up: the rest of the other follows.
                out.extend(left);
                out.extend(right);
                self.sorted.push(out);
                continue;
            }
            match self.todo.pop() {
                Some(SortTask::Sort(mut items)) if items.len() > 1 => {
                    let right = items.split_off(items.len() / 2);
                    self.todo.extend([SortTask::Merge, SortTask::Sort(right), SortTask::Sort(items)]);
                }
                Some(SortTask::Sort(items)) => self.sorted.push(items),
                Some(SortTask::Merge) => {
                    let right = self.sorted.pop().unwrap_or_default();
                    let left = self.sorted.pop().unwrap_or_default();
                    self.merge = Some(Merge { out: Vec::with_capacity(left.len() + right.len()), left: left.into(), right: right.into() });
                }
                None => return Next::Done(Value::list(self.sorted.pop().unwrap_or_default())),
            }
        }
    }
}

fn filter(ctx: &mut Ctx<'_>, a: Vec<Value>, keep_true: bool) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let f = callable(ctx, &a[0])?;
    let rest = list_arg(&a[1])?.into_iter();
    Ok(Flow::Walk(f, Box::new(Walk::Filter { item: Value::Nil, rest, kept: Vec::new(), keep_true })))
}

pub(super) fn vl_remove_if(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    filter(ctx, a, false)
}

pub(super) fn vl_remove_if_not(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    filter(ctx, a, true)
}

pub(super) fn vl_member_if(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let f = callable(ctx, &a[0])?;
    Ok(Flow::Walk(f, Box::new(Walk::MemberIf(a[1].clone()))))
}

fn every_some(ctx: &mut Ctx<'_>, a: Vec<Value>, every: bool) -> Result<Flow, LispError> {
    arity(&a, 2, usize::MAX)?;
    let f = callable(ctx, &a[0])?;
    Ok(Flow::Walk(f, Box::new(Walk::EverySome { lists: a[1..].to_vec(), every })))
}

pub(super) fn vl_every(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    every_some(ctx, a, true)
}

pub(super) fn vl_some(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    every_some(ctx, a, false)
}

/// The value `vl-catch-all-apply` returns for an error.
pub fn catch_all_error(msg: &str) -> Value {
    Value::cons(Value::sym("*VL-CATCH-ALL-APPLY-ERROR*"), Value::str(msg))
}

fn catch_all_message(v: &Value) -> Option<Value> {
    (v.car().as_sym().is_some_and(|s| s.name() == "*VL-CATCH-ALL-APPLY-ERROR*")).then(|| v.cdr())
}

pub(super) fn vl_catch_all_apply(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let f = callable(ctx, &a[0])?;
    Ok(Flow::Catch(f, list_arg(&a[1])?))
}

pub(super) fn vl_catch_all_error_p(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    Ok(Value::bool(catch_all_message(&a[0]).is_some()))
}

pub(super) fn vl_catch_all_error_message(a: &[Value]) -> R {
    arity(a, 1, 1)?;
    catch_all_message(&a[0]).ok_or_else(|| LispError::bad_arg("vl-catch-all-apply-error-p", &a[0]))
}

pub(super) fn exit(_ctx: &mut Ctx<'_>, _a: Vec<Value>) -> Result<Flow, LispError> {
    Err(LispError::quit("quit / exit abort"))
}

/// `(load file [onfailure])`: evaluate a file's forms; its last value is the result.
pub(super) fn load(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let name = string(&a[0])?.to_string();
    let text = crate::lisp::load_source(ctx.s, &name);
    match text {
        Some(t) => Ok(Flow::Forms(read::read_all(&t)?)),
        None => match a.get(1) {
            Some(v) => Ok(Flow::Value(v.clone())),
            None => Err(LispError::new(format!("LOAD failed: \"{name}\""))),
        },
    }
}

/// `(autoload file '("CMD" …))`: each command loads `file` the first time it is typed, then runs
/// the definition the file gave it. Startup files register commands this way without loading
/// every routine up front.
pub(super) fn autoload(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let file = string(&a[0])?;
    for cmd in list_arg(&a[1])? {
        let name = string(&cmd)?.to_ascii_uppercase();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
            return Err(LispError::bad_arg("command name", &cmd));
        }
        // The stub forgets itself, loads the file and calls what it defined.
        // A file in the support folder is loaded from there, never from a same-named file of the working folder.
        let file_lit = to_text(&Value::Str(crate::lisp::support_file(ctx.s, &file).map_or_else(|| file.clone(), |p| p.into())), true);
        let src = format!(
            "(lambda () (setq C:{name} nil) (load {file_lit}) (if C:{name} (C:{name}) (princ \"\\n; error: {} did not define {name}\")) (princ))",
            file.replace(['"', '\\'], "/")
        );
        let stub = callable(ctx, &read::read_one(&src)?)?;
        ctx.env.set(&Sym::new(&format!("C:{name}")), stub);
    }
    Ok(Flow::Value(Value::Nil))
}

pub(super) fn noop(_a: &[Value]) -> R {
    Ok(Value::Nil)
}

pub(super) fn ver(_a: &[Value]) -> R {
    Ok(Value::str("Visual LISP 2026 (en)"))
}
