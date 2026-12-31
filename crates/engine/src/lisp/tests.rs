#![allow(clippy::unwrap_used)]

use cadcraft_doc::Handle;
use serde_json::json;

use super::value::{Value, to_text};
use crate::Session;
use crate::cmd::file::{EntityCodec, set_entity_codec, set_entity_sub_record, set_object_records};

pub(super) fn session() -> Session {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    // ... and one record after an entity's own (an INSERT's ATTRIBs and SEQEND) for `entnext`.
    set_entity_sub_record(cadcraft_io::entity_sub_record);
    // ... and non-graphic objects (tables, dictionaries, layouts) as DXF records.
    set_object_records(cadcraft_io::object_records);
    Session::new()
}

/// Evaluate `code` to the end; its value as `prin1` shows it, or the error message.
fn eval(s: &mut Session, code: &str) -> Result<String, String> {
    eval_with(s, code, Vec::new())
}

fn eval_with(s: &mut Session, code: &str, inputs: Vec<Value>) -> Result<String, String> {
    match s.lisp_eval(code, false, true, inputs) {
        Ok(Some(Ok(v))) => Ok(to_text(&v, true)),
        Ok(Some(Err(e))) => Err(e),
        Ok(None) => Err("did not finish".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn ok(s: &mut Session, code: &str) -> String {
    match eval(s, code) {
        Ok(v) => v,
        Err(e) => panic!("{code}: {e}"),
    }
}

#[test]
fn real_print_subnormal_and_rounding() {
    let mut s = session();
    assert_eq!(ok(&mut s, "1e-310"), "1.0e-310");
    assert_eq!(ok(&mut s, "5e-324"), "4.94066e-324");
    assert_eq!(ok(&mut s, "9.9999996e10"), "1.0e+011");
    assert_eq!(ok(&mut s, "9.9999996e-7"), "1.0e-006");
    assert_eq!(super::value::real_text(-1e-310), "-1.0e-310");
    assert_eq!(super::value::real_text(1e308), "1.0e+308");
    assert_eq!(super::value::real_text(999999.5), "1.0e+006");
    assert_eq!(super::value::real_text(0.000009999996), "0.00001");
}

#[test]
fn arithmetic_follows_autolisp() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(+ 1 2 3)"), "6");
    assert_eq!(ok(&mut s, "(+ 1 2.0)"), "3.0");
    assert_eq!(ok(&mut s, "(/ 7 2)"), "3");
    assert_eq!(ok(&mut s, "(/ 7 2.0)"), "3.5");
    assert_eq!(ok(&mut s, "(- 5)"), "-5");
    assert_eq!(ok(&mut s, "(rem 7 3)"), "1");
    assert_eq!(ok(&mut s, "(1+ 41)"), "42");
    assert_eq!(ok(&mut s, "(fix 3.7)"), "3");
    assert_eq!(ok(&mut s, "(float 3)"), "3.0");
    assert_eq!(ok(&mut s, "(expt 2 10)"), "1024");
    assert_eq!(ok(&mut s, "(sqrt 16)"), "4.0");
    assert_eq!(ok(&mut s, "(max 1 5 3)"), "5");
    assert_eq!(ok(&mut s, "(min 1 5.0 3)"), "1.0");
    assert_eq!(ok(&mut s, "(abs -4)"), "4");
    assert_eq!(ok(&mut s, "(logand 12 10)"), "8");
    assert_eq!(ok(&mut s, "(lsh 1 4)"), "16");
    assert_eq!(ok(&mut s, "(+ 2147483647 1)"), "-2147483648", "32-bit integers wrap");
    assert_eq!(ok(&mut s, "(< 1 2 3)"), "T");
    assert_eq!(ok(&mut s, "(= 1 1.0)"), "T");
    assert_eq!(ok(&mut s, "(= \"a\" \"a\")"), "T");
    assert_eq!(eval(&mut s, "(/ 1 0)"), Err("divide by zero".into()));
    assert_eq!(eval(&mut s, "(+ 1 nil)"), Err("bad argument type: numberp: nil".into()));
}

/// `=` answers for the symbols `type` returns, which is how AutoLISP routines test a type:
/// `(= (type x) 'INT)`. Coercing the symbol to a number failed the whole routine with "bad
/// argument type" instead, so a routine written for AutoLISP stopped at its first type test
/// (#1597). The ordering comparisons are still numbers and strings, plus nil against anything,
/// as AutoLISP has them.
#[test]
fn equality_compares_symbols_as_autolisp_does() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(= (type 1) 'INT)"), "T");
    assert_eq!(ok(&mut s, "(= (type 1.0) 'INT)"), "nil");
    assert_eq!(ok(&mut s, "(= (type '(1 2)) 'LIST)"), "T");
    assert_eq!(ok(&mut s, "(= (type \"a\") 'STR)"), "T");
    assert_eq!(ok(&mut s, "(/= (type 1) 'REAL)"), "T");
    assert_eq!(ok(&mut s, "(= 'a 'a 'a)"), "T");
    assert_eq!(ok(&mut s, "(= 'a 'b)"), "nil");

    // The routine from the report runs.
    ok(&mut s, "(defun isint (a) (if (= (type a) 'INT) T nil))");
    assert_eq!(ok(&mut s, "(isint 3)"), "T");
    assert_eq!(ok(&mut s, "(isint 3.0)"), "nil");
    assert_eq!(ok(&mut s, "(isint \"3\")"), "nil");

    // A mismatch of kinds is nil, not an error; numbers and strings are unchanged.
    assert_eq!(ok(&mut s, "(= 1 \"1\")"), "nil");
    assert_eq!(ok(&mut s, "(= '(1) '(1))"), "nil", "`=` is not `equal`");
    assert_eq!(ok(&mut s, "(= nil nil)"), "T");
    assert_eq!(ok(&mut s, "(= 1 1.0)"), "T");
    assert_eq!(ok(&mut s, "(= \"a\" \"a\" \"a\")"), "T");
    assert_eq!(ok(&mut s, "(= 1 1 2)"), "nil");

    // Ordering still refuses what AutoLISP refuses.
    assert_eq!(eval(&mut s, "(< 'a 'b)"), Err("bad argument type: numberp: A".into()));
}

/// The ordering comparisons take nil as below anything else, and equal to itself, so `(> var 0)`
/// guards a variable that was never set (#2984). Each answer was checked in AutoCAD 2026: nil is
/// not 0 there, since `(< nil -1e300)` and `(< nil 0)` are T.
#[test]
fn ordering_takes_nil_as_below_anything_else() {
    let mut s = session();
    for (code, want) in [
        ("(> nil 0)", "nil"),
        ("(>= nil 0)", "nil"),
        ("(< nil 1)", "T"),
        ("(<= nil 0)", "T"),
        ("(< nil 0)", "T"),
        ("(< nil 0.0)", "T"),
        ("(> nil -1)", "nil"),
        ("(< nil -1e300)", "T"),
        ("(< 0 nil)", "nil"),
        ("(> 0 nil)", "T"),
        ("(>= 0 nil)", "T"),
        ("(< nil \"a\")", "T"),
        ("(> \"a\" nil)", "T"),
        ("(< nil \"\")", "T"),
        ("(>= nil \"\")", "nil"),
        ("(< nil 'a)", "T"),
        ("(>= nil 'a)", "nil"),
        ("(> 'a nil)", "T"),
        ("(< nil T)", "T"),
        ("(> T nil)", "T"),
        ("(< nil '(1))", "T"),
        ("(> '(1) nil)", "T"),
        ("(< nil nil)", "nil"),
        ("(> nil nil)", "nil"),
        ("(<= nil nil)", "T"),
        ("(>= nil nil)", "T"),
        ("(< 1 2 nil)", "nil"),
        ("(> 3 nil 1)", "nil"),
    ] {
        assert_eq!(ok(&mut s, code), want, "{code}");
    }
    // A pair without nil is still refused: `'a` against `1` here, as in AutoCAD 2026.
    assert_eq!(eval(&mut s, "(< nil 'a 1)"), Err("bad argument type: numberp: A".into()));
}

#[test]
fn lists_and_strings() {
    let mut s = session();
    list_builtins(&mut s);
    string_builtins(&mut s);
}

fn list_builtins(s: &mut Session) {
    assert_eq!(ok(s, "(cons 1 '(2 3))"), "(1 2 3)");
    assert_eq!(ok(s, "(cons 8 \"0\")"), "(8 . \"0\")");
    assert_eq!(ok(s, "(cadr '(1 2 3))"), "2");
    assert_eq!(ok(s, "(cdr (assoc 40 '((10 1.0 2.0 0.0) (40 . 2.5))))"), "2.5");
    assert_eq!(ok(s, "(subst '(40 . 5.0) '(40 . 2.5) '((8 . \"0\") (40 . 2.5)))"), "((8 . \"0\") (40 . 5.0))");
    assert_eq!(ok(s, "(append '(1) '(2 3) nil '(4))"), "(1 2 3 4)");
    assert_eq!(ok(s, "(reverse '(1 2 3))"), "(3 2 1)");
    assert_eq!(ok(s, "(nth 1 '(a b c))"), "B");
    assert_eq!(ok(s, "(member 2 '(1 2 3))"), "(2 3)");
    assert_eq!(ok(s, "(length '(1 2 3))"), "3");
    assert_eq!(ok(s, "(last '(1 2 3))"), "3");
    assert_eq!(ok(s, "(mapcar '+ '(1 2 3) '(10 20 30))"), "(11 22 33)");
    assert_eq!(ok(s, "(mapcar '(lambda (x) (* x x)) '(1 2 3))"), "(1 4 9)");
    assert_eq!(ok(s, "(apply 'max '(3 9 2))"), "9");
    assert_eq!(ok(s, "(vl-sort '(3 1 2) '<)"), "(1 2 3)");
    assert_eq!(ok(s, "(vl-sort '(3 1 2) (function (lambda (a b) (> a b))))"), "(3 2 1)");
    assert_eq!(ok(s, "(vl-remove-if 'minusp '(1 -2 3))"), "(1 3)");
}

fn string_builtins(s: &mut Session) {
    assert_eq!(ok(s, "(strcat \"a\" \"b\" \"c\")"), "\"abc\"");
    assert_eq!(ok(s, "(substr \"Hello\" 2 3)"), "\"ell\"");
    assert_eq!(ok(s, "(strcase \"abc\")"), "\"ABC\"");
    assert_eq!(ok(s, "(strlen \"abc\" \"de\")"), "5");
    assert_eq!(ok(s, "(itoa 42)"), "\"42\"");
    assert_eq!(ok(s, "(atoi \"12abc\")"), "12");
    assert_eq!(ok(s, "(atof \"2.5mm\")"), "2.5");
    assert_eq!(ok(s, "(atof \"x\")"), "0.0");
    assert_eq!(ok(s, "(wcmatch \"Name\" \"N*\")"), "T");
    assert_eq!(ok(s, "(wcmatch \"A12\" \"@##\")"), "T");
    assert_eq!(ok(s, "(wcmatch \"abc\" \"x*,a?c\")"), "T");
    assert_eq!(ok(s, "(wcmatch \"abc\" \"~a*\")"), "nil");
    assert_eq!(ok(s, "(wcmatch \"b\" \"[a-c]\")"), "T");
    let many = format!("(wcmatch \"{}\" \"{}\")", "a".repeat(80), "*a".repeat(80));
    assert_eq!(ok(s, &many), "T");
    let too_deep = format!("(wcmatch \"{}\" \"{}\")", "a".repeat(400), "*a".repeat(400));
    assert!(eval(s, &too_deep).is_err());
    assert_eq!(ok(s, "(vl-string-subst \"X\" \"b\" \"abcb\")"), "\"aXcb\"");
    assert_eq!(ok(s, "(vl-string-search \"c\" \"abc\")"), "2");
    assert_eq!(ok(s, "(read \"(1 2)\")"), "(1 2)");
    assert_eq!(ok(s, "(type \"x\")"), "STR");
    assert_eq!(ok(s, "(type 'x)"), "SYM");
    assert_eq!(ok(s, "(equal '(1 2.0) '(1 2.0000001) 1e-3)"), "T");
}

#[test]
fn geometry() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(polar '(0 0) 0 5)"), "(5.0 0.0)");
    assert_eq!(ok(&mut s, "(distance '(0 0) '(3 4))"), "5.0");
    assert_eq!(ok(&mut s, "(angle '(0 0) '(0 1))"), "1.5708");
    assert_eq!(ok(&mut s, "(inters '(0 0) '(10 10) '(0 10) '(10 0))"), "(5.0 5.0)");
    assert_eq!(ok(&mut s, "(inters '(0 0) '(1 1) '(0 10) '(10 0))"), "nil");
    assert_eq!(ok(&mut s, "(inters '(0 0) '(1 1) '(0 10) '(10 0) nil)"), "(5.0 5.0)");
}

#[test]
fn functions_scope_and_control() {
    let mut s = session();
    ok(&mut s, "(defun sq (x) (* x x))");
    assert_eq!(ok(&mut s, "(sq 7)"), "49");
    ok(&mut s, "(defun fact (n) (if (< n 2) 1 (* n (fact (1- n)))))");
    assert_eq!(ok(&mut s, "(fact 10)"), "3628800");
    // Dynamic scope: arguments and locals hide globals while the function runs.
    ok(&mut s, "(setq x 1 y 2)");
    ok(&mut s, "(defun f (x / y) (setq y 5) (g))");
    ok(&mut s, "(defun g () (list x y))");
    assert_eq!(ok(&mut s, "(f 9)"), "(9 5)");
    assert_eq!(ok(&mut s, "(list x y)"), "(1 2)", "restored after the call");
    assert_eq!(ok(&mut s, "(progn (setq i 0 acc nil) (while (< i 3) (setq acc (cons i acc) i (1+ i))) acc)"), "(2 1 0)");
    assert_eq!(ok(&mut s, "(progn (setq n 0) (repeat 4 (setq n (+ n 2))) n)"), "8");
    assert_eq!(ok(&mut s, "(progn (setq tot 0) (foreach v '(1 2 3) (setq tot (+ tot v))) tot)"), "6");
    assert_eq!(ok(&mut s, "(cond ((= 1 2) 'a) ((= 1 1) 'b) (t 'c))"), "B");
    assert_eq!(ok(&mut s, "(and 1 2)"), "T");
    assert_eq!(ok(&mut s, "(or nil nil)"), "nil");
    assert_eq!(ok(&mut s, "((lambda (a b) (+ a b)) 1 2)"), "3");
    assert_eq!(ok(&mut s, "(eval '(+ 1 2))"), "3");
    assert_eq!(eval(&mut s, "(sq)"), Err("too few arguments".into()));
    assert_eq!(eval(&mut s, "(sq 1 2)"), Err("too many arguments".into()));
    assert_eq!(eval(&mut s, "(nosuchfunction 1)"), Err("no function definition: NOSUCHFUNCTION".into()));
}

#[test]
fn errors_unwind_bindings_and_reach_the_handler() {
    let mut s = session();
    ok(&mut s, "(setq v 'outer)");
    ok(&mut s, "(defun boom (v) (/ 1 0))");
    assert!(eval(&mut s, "(boom 'inner)").is_err());
    assert_eq!(ok(&mut s, "v"), "OUTER", "the error restored the binding");
    // *error* runs with the message.
    ok(&mut s, "(defun *error* (msg) (setq caught msg))");
    assert!(eval(&mut s, "(boom 1)").is_err());
    assert_eq!(ok(&mut s, "caught"), "\"divide by zero\"");
    ok(&mut s, "(setq *error* nil)");
    // vl-catch-all-apply turns an error into a value.
    assert_eq!(ok(&mut s, "(vl-catch-all-error-message (vl-catch-all-apply '/ '(1 0)))"), "\"divide by zero\"");
    assert_eq!(ok(&mut s, "(vl-catch-all-apply '+ '(1 2))"), "3");
    assert!(eval(&mut s, "(exit)").is_err());
}

#[test]
fn runaway_routines_are_errors_not_crashes() {
    let mut s = session();
    ok(&mut s, "(defun deep (n) (+ 1 (deep (1+ n))))");
    assert_eq!(eval(&mut s, "(deep 0)"), Err("internal stack limit reached".into()));
    // A deeply nested source text.
    let nested = format!("{}1{}", "(+ ".repeat(50_000), ")".repeat(50_000));
    assert!(eval(&mut s, &nested).is_err());
    // Hostile values.
    assert!(eval(&mut s, "(substr \"abc\" 0)").is_err());
    assert!(eval(&mut s, "(nth -1 '(1))").is_ok());
    assert!(eval(&mut s, "(chr -5)").is_ok());
    assert!(eval(&mut s, "(expt 2.0 99999)").is_err());
    assert!(eval(&mut s, "(gcd 0 0)").is_err());
    assert!(eval(&mut s, "(wcmatch \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab\" \"*a*a*a*a*a*a*a*a*a*c\")").is_ok());
    assert!(eval(&mut s, "(fix 1e300)").is_ok());
    assert!(eval(&mut s, "(lsh 1 99)").is_ok());
    // An endless loop in a blocking run stops at the step cap.
    let r = eval(&mut s, "(setq n 0) (while (< n 3000000) (setq n (1+ n))) n");
    assert_eq!(r, Ok("3000000".into()));
}

/// #3634: the function `vl-sort`, `vl-remove-if`, `vl-remove-if-not`, `vl-member-if`, `vl-every`
/// or `vl-some` calls runs as steps of the routine, a slice per frame, so the window keeps drawing
/// and Esc stops the routine inside the call; a later call still works. Each loop here takes
/// several slices.
#[test]
fn a_callback_runs_a_slice_at_a_time_and_esc_stops_it() {
    let count = |s: &Session| to_text(&s.lisp_var("I"), true).parse::<i64>().unwrap();
    let n = 1_000_000;
    let body = format!("(repeat {n} (setq i (1+ i)))");
    let cases = [
        format!("(vl-sort '(1 2) '(lambda (a b) {body} (< a b)))"),
        format!("(vl-remove-if '(lambda (x) {body} nil) '(1))"),
        format!("(vl-remove-if-not '(lambda (x) {body} t) '(1))"),
        format!("(vl-member-if '(lambda (x) {body} nil) '(1))"),
        format!("(vl-every '(lambda (x) {body} t) '(1))"),
        format!("(vl-some '(lambda (x) {body} nil) '(1))"),
        // A callback inside a callback inside a callback.
        format!("(vl-every '(lambda (x) (vl-sort '(1 2) '(lambda (a b) (vl-some '(lambda (y) {body} nil) '(1))))) '(1))"),
    ];
    for code in cases {
        let mut s = session();
        ok(&mut s, "(setq i 0)");
        let r = s.lisp_eval(&code, false, false, Vec::new()).unwrap();
        assert!(r.is_none() && s.lisp_busy(), "{code}: the routine gave the interface a frame");
        let first = count(&s);
        assert!(first > 0 && first < n, "{code}: the first frame came inside the callback ({first})");
        s.lisp_tick();
        let second = count(&s);
        assert!(second > first && second < n, "{code}: the next frame carried on inside it ({second})");
        s.cancel();
        assert!(!s.lisp_running(), "{code}: Esc ended the routine");
        assert!(s.log.iter().any(|l| l.contains("Function cancelled")), "{code}: {:?}", s.log);
        s.lisp_tick();
        assert_eq!(count(&s), second, "{code}: nothing ran after Esc");
        assert_eq!(ok(&mut s, "(vl-sort '(3 1 2) '(lambda (a b) (< a b)))"), "(1 2 3)");
    }
}

/// A call's arguments and locals hide the variable's value for as long as the call lasts. A
/// routine stopped in the middle of such a call (Esc, a step cap) gives the values back,
/// innermost call first, once `*error*` has run; a variable the stopped routine wrote that no call
/// hid stays written. The first frame of each case is inside the call.
fn failing(cases: &[impl AsRef<str>], check: impl Fn(&str) -> Result<(), String>) -> Vec<String> {
    cases.iter().filter_map(|c| check(c.as_ref()).err().map(|e| format!("{}: {e}", c.as_ref()))).collect()
}

fn shadow_state(s: &Session) -> (String, i64, String) {
    let n = |name: &str| to_text(&s.lisp_var(name), true);
    (n("GX"), n("I").parse().unwrap_or(-1), n("FRESH"))
}

#[test]
fn esc_in_a_suspended_call_gives_back_the_bindings_it_hid() {
    let spin = "(repeat 1000000 (setq i (1+ i)))";
    let cases = [
        format!("(vl-sort '(1 2) '(lambda (gx b) (setq fresh 9) {spin} (< gx b)))"),
        format!("(vl-remove-if '(lambda (gx) (setq fresh 9) {spin} nil) '(1))"),
        format!("(vl-remove-if-not '(lambda (gx) (setq fresh 9) {spin} t) '(1))"),
        format!("(vl-member-if '(lambda (gx) (setq fresh 9) {spin} nil) '(1))"),
        format!("(vl-every '(lambda (gx) (setq fresh 9) {spin} t) '(1))"),
        format!("(vl-some '(lambda (gx) (setq fresh 9) {spin} nil) '(1))"),
        // A local, not an argument.
        format!("(vl-remove-if '(lambda (x / gx) (setq gx 55 fresh 9) {spin} nil) '(1))"),
        // A callback inside a function that hides the same name.
        format!("(defun outer (gx) (vl-remove-if '(lambda (gx) (setq fresh 9) {spin} nil) '(7))) (outer 50)"),
        // Calls that are not callbacks of these six: a user function, `mapcar`, `foreach`.
        format!("(defun f (gx) (setq fresh 9) {spin}) (f 5)"),
        format!("(mapcar '(lambda (gx) (setq fresh 9) {spin}) '(1))"),
        format!("(foreach gx '(1 2) (setq fresh 9) {spin})"),
    ];
    let bad = failing(&cases, |code| {
        let mut s = session();
        ok(&mut s, "(setq gx 100 i 0)");
        let r = s.lisp_eval(code, false, false, Vec::new()).unwrap();
        if !(r.is_none() && s.lisp_busy()) {
            return Err("the routine did not give the interface a frame".into());
        }
        let inside = shadow_state(&s);
        if !(inside.0 != "100" && inside.1 > 0 && inside.1 < 1_000_000) {
            return Err(format!("the first frame is not inside the call {inside:?}"));
        }
        s.cancel();
        if s.lisp_running() {
            return Err("Esc did not end the routine".into());
        }
        let (gx, i, fresh) = shadow_state(&s);
        if gx != "100" || ok(&mut s, "gx") != "100" {
            return Err(format!("the next command sees GX = {gx}, not the value from before the call"));
        }
        if i <= 0 || fresh != "9" {
            return Err(format!("what no call hid is not still written ({i}, {fresh})"));
        }
        Ok(())
    });
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A routine stopped at an input (`getint`, a command's `pause`) inside a call is stopped by Esc
/// in the same way.
#[test]
fn esc_at_an_input_inside_a_call_gives_back_the_bindings_it_hid() {
    let cases = [
        "(defun f (gx) (getint \"n: \")) (f 5)",
        "(vl-remove-if '(lambda (gx) (getint \"n: \")) '(1))",
        "(defun f (gx) (command \"_.CIRCLE\" \"0,0\" pause) (setq fresh 9)) (f 5)",
    ];
    let bad = failing(&cases, |code| {
        let mut s = session();
        ok(&mut s, "(setq gx 100)");
        let r = s.lisp_eval(code, false, false, Vec::new()).unwrap();
        if !(r.is_none() && s.lisp_running() && !s.lisp_busy()) {
            return Err("the routine does not wait for input".into());
        }
        if to_text(&s.lisp_var("GX"), true) == "100" {
            return Err("the call's value is not in place while it waits".into());
        }
        s.cancel();
        if s.lisp_running() || s.running.is_some() {
            return Err("Esc did not end the routine and the command".into());
        }
        match ok(&mut s, "gx").as_str() {
            "100" => Ok(()),
            other => Err(format!("the next command sees GX = {other}")),
        }
    });
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `*error*` runs in the scope of the calls the routine was stopped in (Esc, a step cap), and the
/// calls give their bindings back once it has run: the handler sees
/// what the stopped call had (the callback's own value), the next command the value from before.
/// Esc and the script step cap give the same.
#[test]
fn error_handler_runs_in_the_stopped_calls_scope_then_they_give_back_their_bindings() {
    let spin = "(repeat 1000000 (setq i (1+ i)))";
    let handler = "(defun *error* (m) (setq seen (list m gx)))";
    let seen = |s: &Session| to_text(&s.lisp_var("SEEN"), true);
    let gx = |s: &Session| to_text(&s.lisp_var("GX"), true);
    // Esc inside a comparator that hides GX, in a function that hides it too.
    let mut s = session();
    ok(&mut s, &format!("(setq gx 100 i 0) {handler} (defun outer (gx) (vl-sort '(1 2) '(lambda (gx b) {spin} (< gx b))))"));
    s.lisp_eval("(outer 50)", false, false, Vec::new()).unwrap();
    assert!(s.lisp_busy() && gx(&s) != "100");
    let inside = gx(&s);
    s.cancel();
    assert_eq!(seen(&s), format!("(\"Function cancelled\" {inside})"), "the handler ran in the callback's scope");
    assert_eq!(ok(&mut s, "gx"), "100", "the next command sees the value from before the calls");
    // The same after the script's step cap, inside a comparator.
    let mut s = session();
    s.lisp.limits.frameless_steps = 4 * super::SLICE;
    let script = format!("(setq gx 100 i 0)\n{handler}\n(vl-sort '(1 2) '(lambda (gx b) (while T (setq i (1+ i)))))\n(setq after gx)\n");
    s.script(&script).unwrap();
    assert!(!s.lisp_running(), "{:?}", s.log);
    assert!(seen(&s).starts_with("(\"routine stopped after") && !seen(&s).ends_with(" 100)"), "{}", seen(&s));
    assert_eq!(ok(&mut s, "(list gx after)"), "(100 100)", "the line after the stopped routine runs");
    // A handler that fails or waits is stopped the same way: both stacks give back.
    let mut s = session();
    ok(&mut s, "(setq gx 100) (defun *error* (gx) (getint \"again: \"))");
    s.lisp_eval("(defun f (gx) (getint \"n: \")) (f 5)", false, false, Vec::new()).unwrap();
    s.cancel();
    assert!(s.lisp_running(), "the handler waits for input");
    s.cancel();
    assert!(!s.lisp_running());
    assert_eq!(ok(&mut s, "gx"), "100");
}

/// The usual way to restore a setting on Esc: a function-local `*error*` and the saved value. Esc
/// at `getpoint` runs the handler, which puts the setting back (a guard: main ran it too), and the
/// handler and its local are gone afterwards.
#[test]
fn a_local_error_handler_restores_a_setting_on_esc_at_getpoint() {
    let mut s = session();
    ok(&mut s, "(setvar \"OSMODE\" 33)");
    let code = "(defun f (/ *error* oldos) (setq oldos (getvar \"OSMODE\")) (defun *error* (m) (setvar \"OSMODE\" oldos)) (setvar \"OSMODE\" 0) (setq mid (getvar \"OSMODE\")) (getpoint \"pick: \"))";
    ok(&mut s, code);
    s.lisp_eval("(f)", false, false, Vec::new()).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy());
    assert_eq!(to_text(&s.lisp_var("MID"), true), "0", "the routine changed the setting");
    s.cancel();
    assert!(!s.lisp_running());
    assert_eq!(ok(&mut s, "(getvar \"OSMODE\")"), "33", "the handler put the setting back");
    assert!(s.lisp_var("*ERROR*").is_nil() && s.lisp_var("OLDOS").is_nil(), "the handler and its local went with the call");
}

/// A handler that fails, or no handler at all: the stopped calls still give their bindings back
/// and the next command sees the value from before. Esc inside a callback that hides GX.
#[test]
fn a_failing_or_absent_error_handler_still_gives_back_the_bindings() {
    let spin = "(repeat 1000000 (setq i (1+ i)))";
    let stop = |setup: &str| {
        let mut s = session();
        ok(&mut s, &format!("(setq gx 100 i 0) {setup}"));
        s.lisp_eval(&format!("(defun outer (gx) (vl-remove-if '(lambda (gx) {spin} nil) '(7))) (outer 50)"), false, false, Vec::new()).unwrap();
        assert!(s.lisp_busy() && to_text(&s.lisp_var("GX"), true) != "100", "{setup}: inside the callback");
        s.cancel();
        assert!(!s.lisp_running(), "{setup}: the run ended");
        (to_text(&s.lisp_var("GX"), true), ok(&mut s, "gx"))
    };
    for setup in ["(defun *error* (gx) (car 5))", "(defun *error* (gx) (exit))", ""] {
        let (after, next) = stop(setup);
        assert_eq!((after.as_str(), next.as_str()), ("100", "100"), "{setup:?}");
    }
}

/// A `*error*` a function made local (`/ *error* oldos`), the usual way to restore settings on Esc,
/// runs on Esc at an input with its locals in place, and is gone with them afterwards.
#[test]
fn a_local_error_handler_runs_on_esc_then_goes_with_its_locals() {
    let mut s = session();
    let code = "(defun f (/ *error* oldos) (setq oldos 7) (defun *error* (m) (setq seen (list m oldos))) (getint \"n: \"))";
    ok(&mut s, code);
    s.lisp_eval("(f)", false, false, Vec::new()).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy());
    s.cancel();
    assert_eq!(to_text(&s.lisp_var("SEEN"), true), "(\"Function cancelled\" 7)", "the handler saw its function's local");
    assert!(s.lisp_var("*ERROR*").is_nil() && s.lisp_var("OLDOS").is_nil(), "the locals went with the call");
    // An error raised in the machine unwinds its calls first, as on main (current behaviour, not a
    // goal; a follow-up may change it): the local handler is gone
    // when `lisp_error` looks for it and is not run.
    ok(&mut s, "(setq seen nil)");
    assert!(eval(&mut s, "(defun g (/ *error* oldos) (setq oldos 7) (defun *error* (m) (setq seen 1)) (car 5)) (g)").is_err());
    assert!(s.lisp_var("*ERROR*").is_nil() && s.lisp_var("SEEN").is_nil(), "the local handler did not run");
}

/// The routine `*error*` replaces is kept for the bindings it gives back, not for what it holds:
/// the lists in its frames and the result of its last step would count against the handler's cell
/// limit (on main the machine was dropped whole). Here: a step makes a copy of a list that goes
/// past the limit, and its result is what the stopped machine would still hold.
#[test]
fn error_handler_does_not_pay_for_the_result_of_the_step_that_broke_the_limit() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    // A step makes a copy that goes past the limit (20,000 cells held, 20,000 more made).
    let mut s = session();
    s.lisp.limits.cells = 30_000;
    ok(&mut s, "(defun *error* (m) (setq seen m))");
    let e = eval(&mut s, "(setq l nil) (repeat 20000 (setq l (cons 1 l))) (reverse l)").unwrap_err();
    assert!(e.contains("too many list cells"), "{e}");
    let seen = to_text(&s.lisp_var("SEEN"), true);
    assert!(seen.contains("too many list cells"), "the handler did not run: SEEN = {seen}");
    ok(&mut s, "(setq l nil seen nil)");
}

/// Esc while a `foreach` holds its own copy of a list: the handler makes one more copy, which
/// fits only when the stopped routine's copy is not counted.
#[test]
fn error_handler_does_not_pay_for_the_list_a_foreach_held_at_esc() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    s.lisp.limits.cells = 50_000;
    ok(&mut s, "(setq l nil) (repeat 20000 (setq l (cons 1 l))) (defun *error* (m) (setq seen (length (reverse l))))");
    let r = s.lisp_eval("(foreach x (reverse l) (getint \"n: \"))", false, false, Vec::new()).unwrap();
    assert!(r.is_none() && s.lisp_running(), "the routine does not wait for input");
    s.cancel();
    assert!(!s.lisp_running());
    assert_eq!(to_text(&s.lisp_var("SEEN"), true), "20000", "the handler did not run");
    ok(&mut s, "(setq l nil seen nil)");
}

/// Carried on over frames, these functions give what they give run in one go, with the same
/// calls: `vl-sort` keeps its merge (equal items keep their order), the others their place in
/// their lists. Each call takes about a slice.
#[test]
fn callbacks_carried_on_over_frames_give_the_same_values() {
    let calls = |s: &Session| to_text(&s.lisp_var("CALLS"), true).parse::<i64>().unwrap();
    let slow = "(defun slow (v) (repeat 100000 (setq k 1)) (setq calls (1+ calls)) v)";
    let cases = [
        ("(vl-sort '((3 a) (1 b) (3 c) (2 d) (1 e) (2 f)) '(lambda (p q) (< (slow (car p)) (car q))))", "((1 B) (1 E) (2 D) (2 F) (3 A) (3 C))"),
        ("(vl-remove-if '(lambda (x) (zerop (rem (slow x) 2))) '(1 2 3 4 5 6))", "(1 3 5)"),
        ("(vl-remove-if-not '(lambda (x) (zerop (rem (slow x) 2))) '(1 2 3 4 5 6))", "(2 4 6)"),
        ("(vl-member-if '(lambda (x) (> (slow x) 3)) '(1 2 3 4 5 6))", "(4 5 6)"),
        ("(vl-member-if '(lambda (x) (> (slow x) 9)) '(1 2 3))", "nil"),
        ("(vl-every '(lambda (x y) (< (slow x) y)) '(1 2 3) '(2 3 4))", "T"),
        ("(vl-every '(lambda (x y) (< (slow x) y)) '(1 5 3) '(2 3 4))", "nil"),
        ("(vl-some '(lambda (x) (if (> (slow x) 2) (* x 10))) '(1 2 3 4))", "30"),
        ("(vl-some '(lambda (x) (if (> (slow x) 9) (* x 10))) '(1 2 3))", "nil"),
    ];
    for (code, value) in cases {
        let mut s = session();
        ok(&mut s, slow);
        // In one go, as a programmatic call runs it.
        assert_eq!(ok(&mut s, &format!("(setq calls 0) {code}")), value, "{code}");
        let all = calls(&s);
        // At Command:, a slice per frame.
        ok(&mut s, "(setq calls 0)");
        let r = s.lisp_eval(&format!("(setq result {code})"), false, false, Vec::new()).unwrap();
        assert!(r.is_none() && calls(&s) < all, "{code}: the first frame came before the last call");
        for _ in 0..100 {
            if !s.lisp_busy() {
                break;
            }
            s.lisp_tick();
        }
        assert!(!s.lisp_running(), "{code}: the routine ended");
        assert_eq!(to_text(&s.lisp_var("RESULT"), true), value, "{code}");
        assert_eq!(calls(&s), all, "{code}: the same calls");
    }
}

/// A function these call may ask for input, as `mapcar`'s may: a programmatic run answers it from
/// its inputs, and with none left it gets nil, as `mapcar`'s does.
#[test]
fn a_callback_may_ask_for_input() {
    let mut s = session();
    let inputs = vec![Value::Int(2), Value::Int(5), Value::Int(3)];
    assert_eq!(eval_with(&mut s, "(vl-remove-if '(lambda (x) (= x (getint))) '(1 2 3))", inputs), Ok("(1 2)".into()));
    let none_left = "(list (vl-remove-if '(lambda (x) (getint)) '(1 2)) (mapcar '(lambda (x) (getint)) '(1 2)))";
    assert_eq!(eval_with(&mut s, none_left, Vec::new()), Ok("((1 2) (nil nil))".into()));
}

/// A step that walks a long list counts its work: one `length` of 32768 cells is past a 1000-step
/// slice, so the slice yields after it.
#[test]
fn walking_a_long_list_counts_against_the_slice() {
    use super::eval::{Ctx, Machine, Need, Outcome};
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    let mut env = super::Env::default();
    let mut ctx = Ctx { s: &mut s, env: &mut env };
    // Built before the measured run, so only the `length` is counted.
    let mut build = Machine::forms(super::read::read_all("(setq l '(1)) (repeat 15 (setq l (append l l)))").unwrap());
    assert!(matches!(build.run(&mut ctx, u64::MAX), Outcome::Done(_)));
    let mut m = Machine::forms(super::read::read_all("(length l)").unwrap());
    // Counted as one step, the walk left the few steps of `(length l)` well inside the slice.
    assert!(matches!(m.run(&mut ctx, 1_000), Outcome::Wait(Need::Yield)), "the walk was not charged");
    assert!(m.used > 32_768, "{}", m.used);
    match m.run(&mut ctx, u64::MAX) {
        Outcome::Done(v) => assert_eq!(to_text(&v, true), "32768"),
        _ => panic!("the length did not finish"),
    }
    assert_eq!(super::value::take_work(), 0, "nothing is left for the next run");
}

/// A routine is charged the work its slice did, not the slice's length: one `length` of 2^19
/// cells is far past a 400000-step slice.
#[test]
fn a_routine_is_charged_the_work_of_its_slice() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    ok(&mut s, "(setq l '(1)) (repeat 19 (setq l (append l l))) nil");
    let r = s.lisp_eval("(length l) (repeat 10 (setq x 1))", false, false, Vec::new()).unwrap();
    assert!(r.is_none(), "the routine gave the interface a frame");
    assert!(s.lisp_busy());
    let steps = s.lisp.run.as_ref().map(|r| r.steps).unwrap_or(0);
    assert!(steps >= 1 << 19, "{steps}");
    for _ in 0..100 {
        if !s.lisp_busy() {
            break;
        }
        s.lisp_tick();
    }
    assert!(!s.lisp_running());
    ok(&mut s, "(setq l nil)");
}

/// A run's last step walking a long list is charged to that run, not left for the next one: here
/// it fails after the walk (a list of numbers isn't a list of strings), so no step follows it.
#[test]
fn the_last_steps_list_walk_is_charged_to_its_run() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    let mut env = super::Env::default();
    env.globals.insert(super::value::Sym::new("L"), Value::list(vec![Value::Int(1); 100_000]));
    let mut m = super::eval::Machine::forms(super::read::read_all("(acad_strlsort l)").unwrap());
    let mut ctx = super::eval::Ctx { s: &mut s, env: &mut env };
    assert!(matches!(m.run(&mut ctx, u64::MAX), super::eval::Outcome::Error(_)));
    assert!(m.used > 100_000, "{}", m.used);
    assert_eq!(super::value::take_work(), 0, "nothing is left for the next run");
}

/// A sort's comparisons are steps of the run that sorts: all their work reaches it.
#[test]
fn a_sorts_comparisons_are_steps_of_its_run() {
    let mut s = session();
    let mut env = super::Env::default();
    env.globals.insert(super::value::Sym::new("L"), Value::list((0..300).rev().map(Value::Int)));
    let mut m = super::eval::Machine::forms(super::read::read_all("(vl-sort l (function (lambda (a b) (< a b))))").unwrap());
    let mut ctx = super::eval::Ctx { s: &mut s, env: &mut env };
    let v = match m.run(&mut ctx, u64::MAX) {
        super::eval::Outcome::Done(v) => v,
        super::eval::Outcome::Error(e) => panic!("the sort failed: {e:?}"),
        super::eval::Outcome::Wait(_) => panic!("the sort waited"),
    };
    assert_eq!(to_text(&v, true), to_text(&Value::list((0..300).map(Value::Int)), true));
    // Over a thousand comparisons of several steps each.
    assert!(m.used > 3_000, "{}", m.used);
    assert_eq!(super::value::take_work(), 0, "nothing is left for the next run");
    // A built-in comparator is called inside the sort's own step: the sort costs its walks of the
    // list (in and out, about 600), not a step for each of its more than a thousand comparisons.
    let mut m = super::eval::Machine::forms(super::read::read_all("(vl-sort l '<)").unwrap());
    let v = match m.run(&mut ctx, u64::MAX) {
        super::eval::Outcome::Done(v) => v,
        _ => panic!("the sort did not finish"),
    };
    assert_eq!(to_text(&v, true), to_text(&Value::list((0..300).map(Value::Int)), true));
    assert!(m.used < 3 * 300, "{}", m.used);
}

/// A callback's steps are steps of the machine running its caller: a slice of no steps doesn't
/// start it, a slice of 1,000 ends inside one that counts to 1,000, sooner after an outer
/// callback's own steps, and the next slice carries on from there.
#[test]
fn a_callback_runs_within_its_callers_slice() {
    use super::eval::{Ctx, Machine, Need, Outcome};
    let count = |env: &super::Env| to_text(&env.get("C"), true).parse::<i64>().unwrap();
    let cases = [
        "(vl-remove-if '(lambda (x) (repeat 1000 (setq c (1+ c)))) '(1))",
        "(vl-remove-if '(lambda (x) (repeat 150 (setq a 1)) (vl-remove-if '(lambda (y) (repeat 1000 (setq c (1+ c)))) '(1)) nil) '(1))",
    ];
    let parts: Vec<i64> = cases
        .into_iter()
        .map(|code| {
            let mut s = session();
            let mut env = super::Env::default();
            env.set(&super::value::Sym::new("C"), Value::Int(0));
            let mut m = Machine::forms(super::read::read_all(code).unwrap());
            let mut ctx = Ctx { s: &mut s, env: &mut env };
            assert!(matches!(m.run(&mut ctx, 0), Outcome::Wait(Need::Yield)));
            assert_eq!(count(ctx.env), 0, "{code}: a slice of no steps didn't start it");
            assert!(matches!(m.run(&mut ctx, 1_000), Outcome::Wait(Need::Yield)));
            let part = count(ctx.env);
            assert!(part > 0 && part < 1_000, "{code}: {part}");
            assert!(matches!(m.run(&mut ctx, u64::MAX), Outcome::Done(_)));
            assert_eq!(count(ctx.env), 1_000, "{code}: the next slice carried on where it stopped");
            part
        })
        .collect();
    assert!(parts[1] < parts[0], "the outer callback's steps came out of the same slice: {parts:?}");
}

/// `vl-sort` asks its comparator what a recursive merge sort asks, in the same order: each half
/// sorted, left first, before the two merge, the right half's item first.
#[test]
fn vl_sort_compares_in_merge_sort_order() {
    let mut s = session();
    let code = "(setq asked nil) (vl-sort '(5 3 8 1 9 2 7) '(lambda (a b) (setq asked (cons (list a b) asked)) (< a b))) (reverse asked)";
    assert_eq!(ok(&mut s, code), "((8 3) (3 5) (8 5) (9 1) (7 2) (2 1) (2 9) (7 9) (1 3) (2 3) (7 3) (7 5) (7 8) (9 8))");
}

/// Callbacks nest only a few dozen deep (a `vl-sort` holds a copy of its list meanwhile): deeper
/// is the error deep recursion gets, long before the machine's stack is full. A callback an error
/// left, caught or not, no longer counts.
#[test]
fn callbacks_nest_a_bounded_depth() {
    let mut s = session();
    ok(&mut s, "(defun f (n) (if (> n 0) (vl-every '(lambda (x) (f (1- n))) '(1)) t))");
    assert_eq!(ok(&mut s, "(f 30)"), "T");
    assert_eq!(eval(&mut s, "(f 1000)"), Err("internal stack limit reached".into()));
    assert_eq!(ok(&mut s, "(f 2)"), "T");
    let caught = "(repeat 100 (vl-catch-all-apply 'vl-some (list '(lambda (x) (/ x 0)) '(1))))";
    assert_eq!(ok(&mut s, &format!("{caught} (f 30)")), "T");
}

/// System-variable conversion rejects a shared list whose owned JSON expansion would exceed its budget.
#[test]
fn setvar_rejects_an_oversized_shared_structure() {
    // A list repeatedly sharing its own contents expands exponentially; setvar's bounded JSON
    // conversion rejects it instead of allocating gigabytes (CWE-400, finding row 39).
    let mut s = session();
    let build = "(setq x '(1)) (repeat 40 (setq x (list x x))) (setvar \"GRIDUNIT\" x)";
    assert!(eval(&mut s, build).is_err());
}

#[test]
fn printing() {
    let mut s = session();
    let before = s.log.len();
    ok(&mut s, "(princ \"Hello\") (princ \" world\\n\") (prin1 \"q\") (terpri) (print 3) (princ)");
    let out: Vec<_> = s.log[before..].to_vec();
    assert_eq!(out, ["Hello world", "\"q\"", "", "3 "]);
    assert_eq!(ok(&mut s, "(vl-prin1-to-string '(1 \"a\"))"), "\"(1 \\\"a\\\")\"");
    assert_eq!(ok(&mut s, "(rtos 12.5 2 2)"), "\"12.50\"");
}

/// Output with many lines moves to the history in one pass, not one buffer shift per line.
#[test]
fn printing_many_lines_is_linear() {
    let mut s = session();
    let started = std::time::Instant::now();
    ok(&mut s, "(setq x \"a\\r\\n\") (repeat 17 (setq x (strcat x x))) (princ x) (princ)");
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "took {:?}", started.elapsed());
    assert_eq!(s.log.last().map(String::as_str), Some("a"));
}

#[test]
fn command_block_runs_the_command_line_form_and_erases_the_selection() {
    // #2990: `command` runs -BLOCK, which erases the selected objects once the block is defined.
    for name in ["_.block", "BLOCK", "'BLOCK", "'_.block", "b", "-block"] {
        let mut s = session();
        let code =
            format!("(command \"_.line\" (list 0 0) (list 10 0) \"\") (command \"{name}\" \"B1\" (list 0 0) (ssget \"_L\") \"\") (ssget \"_X\")");
        assert_eq!(ok(&mut s, &code), "nil", "{name}: the line is erased");
        assert!(s.doc().unwrap().blocks.contains_key("B1"), "{name}: the block is defined");
    }
    // Typed at Command:, BLOCK keeps converting the selection into a reference.
    let mut s = session();
    for t in ["line 0,0 10,0", "", "block", "B1", "0,0", "all", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(ok(&mut s, "(sslength (ssget \"_X\"))"), "1");
    assert_eq!(ok(&mut s, "(sslength (ssget \"_X\" '((0 . \"INSERT\"))))"), "1", "the line became a reference");
}

#[test]
fn lisp_pline_keeps_current_elevation() {
    let mut s = session();
    ok(&mut s, r#"(setvar "ELEVATION" 800.0)"#);
    ok(&mut s, r#"(command "_PLINE" '(0 0) '(1000 0) '(1000 100) "")"#);
    assert_eq!(ok(&mut s, "(cdr (assoc 38 (entget (entlast))))"), "800.0");

    ok(&mut s, r#"(setvar "ELEVATION" -2.5)"#);
    s.execute("pline", &serde_json::json!({"vertices": [[0, 0], [10, 0]], "width": 2})).unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 38 (entget (entlast))))"), "-2.5");
    assert_eq!(ok(&mut s, "(cdr (assoc 43 (entget (entlast))))"), "2.0");
}

#[test]
fn command_draws_and_one_routine_is_one_undo_step() {
    let mut s = session();
    let n = |s: &Session| s.doc().unwrap().model.handles().len();
    let undo_before = s.state().unwrap().undo.len();
    ok(&mut s, "(command \"_.LINE\" '(0 0) '(10 0) \"\") (command \"_.CIRCLE\" '(5 5) 2)");
    assert_eq!(n(&s), 2);
    assert_eq!(s.state().unwrap().undo.len(), undo_before + 1, "the whole routine undoes at once");
    // A command left open carries on in the next call.
    ok(&mut s, "(command \"_.LINE\" '(0 10) '(10 10)) (command '(10 20) \"\")");
    assert_eq!(n(&s), 4);
    assert!(s.running.is_none());
    // (defun c:…) makes a command.
    ok(&mut s, "(defun c:twolines () (command \"_.LINE\" '(0 0) '(0 5) '(5 5) \"\") (princ))");
    s.cmdline("TWOLINES").unwrap();
    assert_eq!(n(&s), 6);
    // An expression typed at Command: shows its value.
    s.cmdline("(+ 40 2)").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("42"));
    s.cmdline("(setq dist 7.5)").unwrap();
    s.cmdline("!dist").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("7.5"));
    // An expression at a command's prompt answers it.
    s.cmdline("CIRCLE 0,0 (* 2 dist)").unwrap();
    let r = s.doc().unwrap().model.iter().find_map(|e| match &e.kind {
        cadcraft_doc::EntityKind::Circle(c) if c.center.x == 0.0 && c.center.y == 0.0 => Some(c.radius),
        _ => None,
    });
    assert_eq!(r, Some(15.0));
}

#[test]
fn entity_lists_round_trip() {
    let mut s = session();
    let made = ok(&mut s, "(entmake '((0 . \"CIRCLE\") (8 . \"WALLS\") (10 1.0 2.0 0.0) (40 . 3.0)))");
    assert!(made.contains("CIRCLE"));
    assert!(s.doc().unwrap().layer("WALLS").is_some(), "entmake creates the layer");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (entlast))))"), "\"CIRCLE\"");
    assert_eq!(ok(&mut s, "(cdr (assoc 8 (entget (entlast))))"), "\"WALLS\"");
    assert_eq!(ok(&mut s, "(cdr (assoc 10 (entget (entlast))))"), "(1.0 2.0 0.0)");
    assert_eq!(ok(&mut s, "(cdr (assoc 410 (entget (entlast))))"), "\"Model\"");
    // entmod changes it in place.
    ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 40 9.0) (assoc 40 d) d))");
    assert_eq!(ok(&mut s, "(cdr (assoc 40 (entget (entlast))))"), "9.0");
    // A list without a layer uses the current one.
    ok(&mut s, "(setvar \"CLAYER\" \"WALLS\") (entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0)))");
    assert_eq!(ok(&mut s, "(cdr (assoc 8 (entget (entlast))))"), "\"WALLS\"");
    // entnext walks in creation order; entdel deletes and brings back.
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (entnext))))"), "\"CIRCLE\"");
    assert_eq!(ok(&mut s, "(entnext (entlast))"), "nil");
    ok(&mut s, "(setq e (entlast)) (entdel e)");
    assert_eq!(ok(&mut s, "(entget e)"), "nil");
    ok(&mut s, "(entdel e)");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget e)))"), "\"LINE\"");
    assert_eq!(ok(&mut s, "(entmake '((0 . \"NOSUCHTHING\")))"), "nil");
    assert_eq!(ok(&mut s, "(handent \"ZZZZZZ\")"), "nil");
}

/// `command` passes each argument to the command line before it evaluates the next, so an
/// `(entlast)` after LINE's closing "" is the new line (#2983). `vl-cmdf` evaluates them all first.
#[test]
fn command_evaluates_each_argument_after_the_previous_one_ran() {
    let mut s = session();
    let code = "(command \"_.-layer\" \"_m\" \"L1\" \"\") (setvar \"CLAYER\" \"0\") \
                (command \"_.line\" '(0 0) '(10 0) \"\" \"_.chprop\" (entlast) \"\" \"_la\" \"L1\" \"\") \
                (cdr (assoc 8 (entget (entlast))))";
    assert_eq!(ok(&mut s, code), "\"L1\"");
    assert!(s.running.is_none(), "CHPROP finished");
    // An argument may also see a variable an earlier command changed.
    assert_eq!(ok(&mut s, "(command \"_.-layer\" \"_m\" \"L2\" \"\" (setq c (getvar \"CLAYER\"))) c"), "\"L2\"");
    // `vl-cmdf` evaluates every argument before any runs: its `(entlast)` is the entity that was
    // last before the call, not the line the call makes.
    let code = "(setq before (entlast)) (vl-cmdf \"_.line\" '(0 0) '(0 10) \"\" (setq e (entlast))) \
                (list (eq e before) (eq e (entlast)))";
    assert_eq!(ok(&mut s, code), "(T nil)");
}

/// After a `pause` in `command`, the arguments still to come are evaluated once the user answered,
/// so an `(entlast)` among them is the line the answer finished. The routine resumes with nil,
/// which `command` drops: the answered point goes in once, from the user, and LINE makes one line.
#[test]
fn command_evaluates_the_arguments_after_a_pause_once_it_is_answered() {
    let mut s = session();
    let lines = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Line(_))).count();
    ok(&mut s, "(command \"_.-layer\" \"_m\" \"L1\" \"\") (setvar \"CLAYER\" \"0\")");
    s.cmdline("(command \"_.line\" \"0,0\" pause \"\" \"_.chprop\" (setq e (entlast)) \"\" \"_la\" \"L1\" \"\")").unwrap();
    assert!(s.lisp_running());
    assert_eq!(lines(&s), 0);
    assert!(s.lisp_var("E").is_nil(), "nothing after the pause ran yet");
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(7.0, 3.0))).unwrap();
    assert!(!s.lisp_running(), "{:?}", s.log);
    assert!(s.running.is_none(), "CHPROP finished");
    assert_eq!(lines(&s), 1, "{:?}", s.log);
    assert_eq!(ok(&mut s, "(eq e (entlast))"), "T");
    assert_eq!(ok(&mut s, "(cdr (assoc 11 (entget e)))"), "(7.0 3.0 0.0)");
    assert_eq!(ok(&mut s, "(cdr (assoc 8 (entget e)))"), "\"L1\"");
}

/// A routine that gives the interface a frame in the middle of `command` (a slow argument) has
/// LINE running already, but the routine is the one that feeds it: a click made meanwhile is not
/// an input of that command. Esc still stops the routine and the command.
#[test]
fn a_click_while_a_command_argument_is_still_evaluating_does_not_reach_the_command() {
    let mut s = session();
    let lines = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Line(_))).count();
    let slow = "(command \"_.LINE\" '(0 0) (progn (repeat 500000 (setq x 1)) '(10 0)) \"\")";
    assert!(s.lisp_eval(slow, false, false, Vec::new()).unwrap().is_none(), "the slow argument gave the interface a frame");
    assert!(s.lisp_busy());
    assert!(s.running.is_some(), "LINE already started");
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(5.0, 5.0))).unwrap();
    for _ in 0..100 {
        if !s.lisp_busy() {
            break;
        }
        s.lisp_tick();
    }
    assert!(!s.lisp_running(), "{:?}", s.log);
    assert!(s.running.is_none(), "the routine's own empty string ended LINE: {:?}", s.log);
    assert_eq!(lines(&s), 1, "only the scripted segment, not one for the click: {:?}", s.log);
    // Esc during the yield still stops the routine and the command.
    let mut s = session();
    assert!(s.lisp_eval(slow, false, false, Vec::new()).unwrap().is_none());
    s.cancel();
    assert!(!s.lisp_running());
    assert!(s.running.is_none());
    assert_eq!(lines(&s), 0);
}

/// entlast, entnext and (ssget "L") see what the routine itself just made, changed or deleted:
/// the order they share isn't kept past an edit, even one that leaves the drawing where it was.
#[test]
fn entlast_follows_edits_within_one_routine() {
    let mut s = session();
    assert_eq!(
        ok(
            &mut s,
            "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0))) (setq a (entlast))
             (entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 2.0 0.0 0.0))) (setq b (entlast))
             (list (eq a b) (cdr (assoc 11 (entget b))) (eq (entnext a) b) (eq (ssname (ssget \"L\") 0) b))"
        ),
        "(nil (2.0 0.0 0.0) T T)"
    );
    // Deleting the last makes the one before it last; entdel brings it back last again.
    assert_eq!(ok(&mut s, "(entdel b) (setq c (entlast)) (entdel b) (list (eq c a) (eq (entlast) b))"), "(T T)");
    // A command, an entmod and entlast, over and over in one routine: each entlast is the line
    // just drawn.
    assert_eq!(
        ok(
            &mut s,
            "(setq seen nil i 0)
             (repeat 40
               (command \"_.LINE\" (list i 10) (list i 20) \"\")
               (setq e (entlast) d (entget e))
               (entmod (subst (cons 8 \"MOVED\") (assoc 8 d) d))
               (if (and (not (member e seen)) (equal (cdr (assoc 10 (entget (entlast)))) (list (float i) 10.0 0.0) 1e-9))
                 (setq seen (cons e seen)))
               (setq i (1+ i)))
             (list (length seen) (cdr (assoc 8 (entget (entlast)))))"
        ),
        "(40 \"MOVED\")"
    );
    // The same across routines, with an undo between them.
    for i in 0..10 {
        ok(&mut s, &format!("(entmake '((0 . \"CIRCLE\") (10 {i}.0 50.0 0.0) (40 . 1.0)))"));
        assert_eq!(ok(&mut s, "(cadr (assoc 10 (entget (entlast))))"), format!("{i}.0"));
        s.undo().unwrap();
        ok(&mut s, &format!("(entmake '((0 . \"CIRCLE\") (10 {i}.0 60.0 0.0) (40 . 1.0)))"));
        assert_eq!(ok(&mut s, "(caddr (assoc 10 (entget (entlast))))"), "60.0");
    }
}

/// The groups of an application-defined group (`102 "{..."` to `102 "}"`) in a list are the
/// application's: they are not the entity's visibility or colour, whether they stand before or
/// after the entity's own marker. A group 60 outside one still hides the entity.
#[test]
fn application_groups_in_an_entity_list_are_not_common_groups() {
    let mut s = session();
    let line = |app: &str| {
        format!("(entmake '((0 . \"LINE\") (100 . \"AcDbEntity\") (8 . \"0\") {app} (100 . \"AcDbLine\") (10 0.0 0.0 0.0) (11 5.0 0.0 0.0)))")
    };
    let made = |s: &mut Session| s.doc().unwrap().model.iter().last().unwrap().handle;
    let inside = "(102 . \"{APP\") (60 . 1) (62 . 3) (102 . \"}\")";
    // After the entity's own marker.
    ok(
        &mut s,
        "(entmake '((0 . \"LINE\") (100 . \"AcDbEntity\") (8 . \"0\") (100 . \"AcDbLine\") (102 . \"{APP\") (60 . 1) (62 . 3) (102 . \"}\") (10 0.0 0.0 0.0) (11 5.0 0.0 0.0)))",
    );
    let h = made(&mut s);
    let c = s.doc().unwrap().entity(h).unwrap().common.clone();
    assert!(c.visible, "a 60 inside an application group does not hide the entity");
    assert_eq!(c.color, cadcraft_color::Color::ByLayer, "nor does its 62 colour it");
    // Before it, inside AcDbEntity.
    ok(&mut s, &line(inside));
    let h = made(&mut s);
    let c = s.doc().unwrap().entity(h).unwrap().common.clone();
    assert!(c.visible);
    assert_eq!(c.color, cadcraft_color::Color::ByLayer);
    // Outside an application group the late 60 is read.
    ok(
        &mut s,
        "(entmake '((0 . \"LINE\") (100 . \"AcDbEntity\") (8 . \"0\") (100 . \"AcDbLine\") (102 . \"{APP\") (62 . 3) (102 . \"}\") (60 . 1) (10 0.0 0.0 0.0) (11 5.0 0.0 0.0)))",
    );
    let h = made(&mut s);
    let c = s.doc().unwrap().entity(h).unwrap().common.clone();
    assert!(!c.visible, "a 60 after the group still counts");
    assert_eq!(c.color, cadcraft_color::Color::ByLayer);
    // entmod takes the same list the same way.
    ok(&mut s, "(setq d (entget (entlast)))");
    ok(&mut s, "(entmod (append (subst (cons 60 0) (assoc 60 d) d) '((100 . \"AcDbLine\") (102 . \"{APP\") (60 . 1) (102 . \"}\"))))");
    let c = s.doc().unwrap().entity(h).unwrap().common.clone();
    assert!(c.visible, "an entmod's 60 inside an application group does not hide the entity");
}

#[test]
fn entmod_replaces_common_groups_appended_to_an_entget_list() {
    let mut s = session();
    ok(&mut s, r#"(entmake '((0 . "LINE") (10 0.0 0.0) (11 5.0 0.0) (60 . 1) (48 . 1.5)))"#);
    ok(&mut s, r#"(entmod (append (entget (entlast)) '((8 . "Walls") (60 . 0) (48 . 2.5))))"#);
    assert_eq!(ok(&mut s, "(setq d (entget (entlast))) (list (cdr (assoc 8 d)) (assoc 60 d) (cdr (assoc 48 d)))"), r#"("Walls" nil 2.5)"#);
}

#[test]
fn entmod_refuses_common_groups_it_cannot_apply() {
    let mut s = session();
    ok(&mut s, r#"(entmake '((0 . "LINE") (10 0.0 0.0) (11 5.0 0.0))) (setq d (entget (entlast)))"#);
    for group in [r#"(430 . "Book$Blue")"#, r#"(390 . "1F")"#, r#"(347 . "1F")"#, "(284 . 1)"] {
        assert_eq!(ok(&mut s, &format!("(entmod (append d '((62 . 3) {group})))")), "nil", "{group}");
        // Before the entity's own marker too.
        assert_eq!(ok(&mut s, &format!("(entmod (append (list (assoc -1 d) (assoc 0 d) '(62 . 3) '{group}) (cddr d)))")), "nil", "{group}");
        assert_eq!(ok(&mut s, "(assoc 62 (entget (entlast)))"), "nil");
    }
}

/// `entmake` makes the entity without the properties a list cannot set.
#[test]
fn entmake_makes_an_entity_without_the_groups_it_cannot_apply() {
    let mut s = session();
    for group in [r#"(430 . "Book$Blue")"#, r#"(390 . "1F")"#, r#"(347 . "1F")"#, "(284 . 1)"] {
        let list = format!(r#"((0 . "LINE") (100 . "AcDbEntity") (8 . "0") (100 . "AcDbLine") (10 0.0 0.0) (11 5.0 0.0) (420 . 255) {group})"#);
        assert_ne!(ok(&mut s, &format!("(entmake '{list})")), "nil", "{group}");
        assert_eq!(ok(&mut s, "(cdr (assoc 420 (entget (entlast))))"), "255", "{group}");
    }
}

/// Of a common group appended more than once, the last counts, as when a routine keeps adding to
/// the list it holds.
#[test]
fn entmod_takes_the_last_of_a_common_group_appended_twice() {
    let mut s = session();
    ok(&mut s, r#"(entmake '((0 . "LINE") (10 0.0 0.0) (11 5.0 0.0)))"#);
    ok(&mut s, r#"(entmod (setq d (append (entget (entlast)) '((8 . "Walls") (60 . 1) (48 . 1.5)))))"#);
    ok(&mut s, r#"(entmod (append d '((8 . "0") (60 . 0) (48 . 2.5))))"#);
    assert_eq!(ok(&mut s, "(setq d (entget (entlast))) (list (cdr (assoc 8 d)) (assoc 60 d) (cdr (assoc 48 d)))"), r#"("0" nil 2.5)"#);
}

#[test]
fn entmod_keeps_mtext_column_width_separate_from_appended_scale() {
    let mut s = session();
    ok(
        &mut s,
        r#"(entmake '((0 . "MTEXT") (100 . "AcDbEntity") (8 . "0") (100 . "AcDbMText") (10 0.0 0.0) (40 . 1.0)
                            (1 . "Note") (75 . 1) (76 . 2) (48 . 12.0) (49 . 1.0)))"#,
    );
    ok(&mut s, "(entmod (append (entget (entlast)) '((48 . 2.5) (60 . 1))))");
    let e = s.doc().unwrap().model.iter().last().unwrap();
    let cadcraft_doc::EntityKind::MText(t) = &e.kind else { panic!("expected MTEXT") };
    assert_eq!(t.width, 12.0);
    assert_eq!(e.common.ltscale, 2.5);
    assert!(!e.common.visible);
}

/// A column type repeated in the list does not move the column width into the linetype scale,
/// nor hide an appended scale.
#[test]
fn entmod_keeps_mtext_column_width_with_a_repeated_column_type() {
    let mut s = session();
    ok(
        &mut s,
        r#"(entmake '((0 . "MTEXT") (100 . "AcDbEntity") (8 . "0") (100 . "AcDbMText") (10 0.0 0.0) (40 . 1.0)
                            (41 . 24.0) (1 . "Note") (75 . 1) (76 . 2) (75 . 0) (48 . 12.0)))"#,
    );
    ok(&mut s, "(entmod (append (entget (entlast)) '((75 . 2) (48 . 2.5))))");
    let e = s.doc().unwrap().model.iter().last().unwrap();
    let cadcraft_doc::EntityKind::MText(t) = &e.kind else { panic!("expected MTEXT") };
    assert_eq!(t.width, 12.0);
    assert_eq!(e.common.ltscale, 2.5);
}

/// entmake and entmod refuse a linetype that has no LTYPE record (#4540).
#[test]
fn entmake_and_entmod_refuse_a_linetype_without_a_record() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(entmake '((0 . \"LINE\") (6 . \"NOSUCH\") (10 0 0 0) (11 5 0 0)))"), "nil");
    assert_eq!(s.doc().unwrap().model.iter().count(), 0);
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0)))");
    // A group 6 is checked both among the common groups and appended after the line's own groups.
    assert_eq!(ok(&mut s, "(entmod (append (entget (entlast)) '((6 . \"NOSUCH\"))))"), "nil");
    assert_eq!(ok(&mut s, "(entmod (cons '(6 . \"NOSUCH\") (entget (entlast))))"), "nil");
    assert_eq!(ok(&mut s, "(assoc 6 (entget (entlast)))"), "nil");
    for name in ["ByBlock", "Continuous"] {
        let code = format!("(entmod (cons '(6 . \"{name}\") (entget (entlast))))");
        assert_ne!(ok(&mut s, &code), "nil", "{name}");
        let h = s.doc().unwrap().model.iter().next().unwrap().handle;
        assert!(s.doc().unwrap().entity(h).unwrap().common.linetype.eq_ignore_ascii_case(name), "{name}");
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.linetype = "ByLayer".into()).unwrap();
    }
    // A name the entity already has, as a file can give it, doesn't block other edits.
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.linetype = "GONE".into()).unwrap();
    ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 8 \"MOVED\") (assoc 8 d) d))");
    let e = s.doc().unwrap().entity(h).unwrap().clone();
    assert_eq!((e.common.layer.as_str(), e.common.linetype.as_str()), ("MOVED", "GONE"));
}

/// `entget` does not list a named plot style: an `entmod` for something else keeps it (#5268).
#[test]
fn entmod_keeps_the_plot_style_unless_the_list_gives_one() {
    let mut s = session();
    ok(&mut s, r#"(entmake '((0 . "LINE") (10 0.0 0.0) (11 5.0 0.0)))"#);
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    let style = |s: &Session| s.doc().unwrap().entity(h).unwrap().common.plot_style.clone();
    for (was, end) in [("Screened", 9.0), ("ByBlock", 12.0)] {
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.plot_style = was.into()).unwrap();
        assert_ne!(ok(&mut s, "(entmod (subst '(8 . \"Walls\") (assoc 8 (setq d (entget (entlast)))) d))"), "nil");
        assert_eq!(s.doc().unwrap().entity(h).unwrap().common.layer, "Walls");
        assert_eq!(style(&s), was);
        // A list without the property leaves it too.
        let edit = format!("(entmod (list (assoc -1 d) '(0 . \"LINE\") '(10 0.0 0.0) '(11 {end} 0.0)))");
        assert_ne!(ok(&mut s, &edit), "nil");
        let cadcraft_doc::EntityKind::Line(line) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("expected a line") };
        assert_eq!(line.b, cadcraft_geom::Vec3::new(end, 0.0, 0.0));
        assert_eq!(style(&s), was);
    }
    ok(&mut s, "(entmod (append (entget (entlast)) '((380 . 0))))");
    assert_eq!(style(&s), "ByLayer");
    ok(&mut s, "(entmod (append (entget (entlast)) '((380 . 1))))");
    assert_eq!(style(&s), "ByBlock");
    assert_ne!(ok(&mut s, "(entmod (cons '(380 . 0) (entget (entlast))))"), "nil");
    assert_eq!(style(&s), "ByLayer");
    // A value other than 0 or 1, a fraction included, is ignored: the style stays.
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.plot_style = "ByBlock".into()).unwrap();
    for value in ["1.5", "0.5", "-0.5", "2", "\"0\""] {
        assert_ne!(ok(&mut s, &format!("(entmod (append (entget (entlast)) '((380 . {value}))))")), "nil", "{value}");
        assert_eq!(style(&s), "ByBlock", "{value}");
    }
}

/// `entmake` of an entity's own list makes a copy with its ByBlock plot style (#5269).
#[test]
fn entmake_gives_the_byblock_plot_style_its_list_has() {
    let mut s = session();
    ok(&mut s, r#"(entmake '((0 . "LINE") (10 0.0 0.0) (11 5.0 0.0)))"#);
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.plot_style = "ByBlock".into()).unwrap();
    ok(&mut s, "(entmake (entget (entlast)))");
    let copy = s.doc().unwrap().model.iter().last().unwrap();
    assert_ne!(copy.handle, h);
    assert_eq!(copy.common.plot_style, "ByBlock");
    // A fraction or a text is neither 0 nor 1: the entity is made ByLayer, not cut to an integer
    // or read from the text.
    for value in ["1.5", "0.5", "-0.5", "\"1\""] {
        let before = s.doc().unwrap().model.iter().last().unwrap().handle;
        assert_ne!(ok(&mut s, &format!(r#"(entmake '((0 . "LINE") (10 0.0 0.0) (11 5.0 0.0) (380 . {value})))"#)), "nil", "{value}");
        let made = s.doc().unwrap().model.iter().last().unwrap();
        assert_ne!(made.handle, before, "{value}");
        assert_eq!(made.common.plot_style, "ByLayer", "{value}");
    }
}

/// entmod of a block reference keeps its attributes and their values: they aren't in its list
/// (in AutoCAD they are entities of their own, which entmod of the INSERT leaves alone).
#[test]
fn entmod_of_a_block_reference_keeps_its_attributes() {
    let mut s = session();
    ok(
        &mut s,
        "(entmake '((0 . \"BLOCK\") (2 . \"TAGGED\") (70 . 0) (10 0.0 0.0 0.0)))
         (entmake '((0 . \"CIRCLE\") (10 0.0 0.0 0.0) (40 . 1.0)))
         (entmake '((0 . \"ATTDEF\") (10 0.0 2.0 0.0) (40 . 1.0) (1 . \"\") (3 . \"Name\") (2 . \"PSTN\") (70 . 0)))
         (entmake '((0 . \"ENDBLK\")))",
    );
    s.execute("insert", &serde_json::json!({"name": "TAGGED", "at": [10, 10], "attribs": {"PSTN": "ARK1"}})).unwrap();
    let insert = |s: &Session| {
        s.doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| match &e.kind {
                cadcraft_doc::EntityKind::Insert(i) => {
                    Some((e.common.layer.clone(), i.attribs.iter().map(|a| (a.tag.clone(), a.text.value.clone())).collect::<Vec<_>>()))
                }
                _ => None,
            })
            .unwrap()
    };
    let want = vec![("PSTN".to_string(), "ARK1".to_string())];
    assert_eq!(insert(&s).1, want);
    ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 8 \"UGO\") (assoc 8 d) d))");
    assert_eq!(insert(&s), ("UGO".to_string(), want.clone()));
    // A new rotation keeps them too.
    ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 50 (/ pi 2)) (assoc 50 d) d))");
    let rotation = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Insert(i) => Some(i.rotation),
            _ => None,
        })
        .unwrap();
    assert!((rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "the entmod took: {rotation}");
    assert_eq!(insert(&s).1, want);
}

/// entmod of a leader keeps its own dimension style overrides: they come from its DSTYLE xdata,
/// read with the file's handle tables, and a list rebuilds the leader without them (#3721).
#[test]
fn entmod_of_a_leader_keeps_its_style_overrides() {
    let mut s = session();
    let overrides = serde_json::json!({ "arrowSize": 1.5, "leaderArrowBlock": "_ArchTick" });
    let overrides = overrides.as_object().cloned().unwrap();
    let leader = cadcraft_doc::Leader {
        vertices: vec![cadcraft_geom::Vec3::ZERO, cadcraft_geom::Vec3::new(10.0, 0.0, 0.0)],
        arrow: true,
        spline: false,
        style: "Standard".into(),
        overrides: overrides.clone(),
    };
    s.doc_mut().unwrap().add(&cadcraft_doc::Space::Model, cadcraft_doc::Common::default(), cadcraft_doc::EntityKind::Leader(leader)).unwrap();
    let leader = |s: &Session| {
        s.doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| match &e.kind {
                cadcraft_doc::EntityKind::Leader(l) => Some((e.common.layer.clone(), l.overrides.clone())),
                _ => None,
            })
            .unwrap()
    };
    ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 8 \"UGO\") (assoc 8 d) d))");
    assert_eq!(leader(&s), ("UGO".to_string(), overrides));
}

/// A session with one leader that has `overrides`.
fn session_with_leader(overrides: serde_json::Value) -> Session {
    let mut s = session();
    let leader = cadcraft_doc::Leader {
        vertices: vec![cadcraft_geom::Vec3::ZERO, cadcraft_geom::Vec3::new(10.0, 0.0, 0.0)],
        arrow: true,
        spline: false,
        style: "Standard".into(),
        overrides: overrides.as_object().cloned().unwrap(),
    };
    s.doc_mut().unwrap().add(&cadcraft_doc::Space::Model, cadcraft_doc::Common::default(), cadcraft_doc::EntityKind::Leader(leader)).unwrap();
    s
}

/// The overrides of the one leader of a drawing.
fn leader_overrides(d: &cadcraft_doc::Drawing) -> serde_json::Map<String, serde_json::Value> {
    d.model
        .iter()
        .find_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Leader(l) => Some(l.overrides.clone()),
            _ => None,
        })
        .unwrap()
}

/// A leader's DSTYLE list is its style overrides, written from the model: `ACAD` xdata that
/// holds one is refused by entmod and entmake (nil, nothing changes), with or without overrides
/// on the leader. Other `ACAD` data on a leader is taken and survives a save beside them.
#[test]
fn a_dstyle_list_in_a_leaders_acad_xdata_is_refused_and_other_acad_data_kept() {
    const DSTYLE: &str = "(-3 (\"ACAD\" (1000 . \"DSTYLE\") (1002 . \"{\") (1070 . 41) (1040 . 9.0) (1002 . \"}\")))";
    for overrides in [serde_json::json!({}), serde_json::json!({ "arrowSize": 1.5 })] {
        let mut s = session_with_leader(overrides.clone());
        let want = overrides.as_object().cloned().unwrap();
        let count = s.doc().unwrap().model.len();
        assert_eq!(ok(&mut s, &format!("(entmod (append (entget (entlast)) '({DSTYLE})))")), "nil", "{overrides}");
        assert_eq!(ok(&mut s, "(assoc -3 (entget (entlast) '(\"*\")))"), "nil", "{overrides}");
        assert_eq!(leader_overrides(s.doc().unwrap()), want);
        // The same list after other groups of the run, and a new leader made with it.
        let later = DSTYLE.replace("(\"ACAD\" ", "(\"ACAD\" (1000 . \"MINE\") ");
        assert_eq!(ok(&mut s, &format!("(entmod (append (entget (entlast)) '({later})))")), "nil", "{overrides}");
        assert_eq!(ok(&mut s, &format!("(entmake (append (entget (entlast)) '({DSTYLE})))")), "nil", "{overrides}");
        assert_eq!(s.doc().unwrap().model.len(), count, "nothing was made");
        // Other ACAD data, also a string that only reads DSTYLE, is foreign data and stays.
        let other = "(\"ACAD\" (1000 . \"DSTYLE\") (1000 . \"MINE\") (1070 . 42))";
        assert!(ok(&mut s, &format!("(entmod (append (entget (entlast)) '((-3 {other}))))")).contains("LEADER"));
        assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"ACAD\"))))"), format!("({other})"));
        assert_eq!(leader_overrides(s.doc().unwrap()), want);
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
        assert_eq!(leader_overrides(&back), want, "the overrides after a save and reopen");
        s.open_drawing(back, "back", None);
        assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"ACAD\"))))"), format!("({other})"), "{overrides}");
    }
}

/// An edit that leaves every handle where it was (a layer change) keeps entlast's cached order;
/// one that adds an entity rebuilds it.
#[test]
fn entlast_keeps_its_order_across_property_edits() {
    let mut s = session();
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0))) (entlast)");
    let uid = s.state().unwrap().uid;
    // The cached order itself is held, so a rebuilt one can't take its address.
    let order = |s: &Session| s.lisp.envs[&uid].order.as_ref().unwrap().1.clone();
    let before = order(&s);
    assert_eq!(
        ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 8 \"MOVED\") (assoc 8 d) d)) (cdr (assoc 8 (entget (entlast))))"),
        "\"MOVED\""
    );
    assert!(std::sync::Arc::ptr_eq(&order(&s), &before), "a layer change keeps the order");
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 2.0 0.0 0.0))) (entlast)");
    assert!(!std::sync::Arc::ptr_eq(&order(&s), &before), "a new entity rebuilds it");
}

/// Closing a drawing drops its LISP environment, and with it the entity stores its cached
/// order holds.
#[test]
fn closing_a_drawing_drops_its_environment() {
    let mut s = session();
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0))) (entlast)");
    let uid = s.state().unwrap().uid;
    assert!(s.lisp.envs.get(&uid).is_some_and(|e| e.order.is_some()));
    s.execute("close", &serde_json::json!({})).unwrap();
    assert!(!s.lisp.envs.contains_key(&uid));
}

/// HANDSEED is the next handle the drawing gives out, in hex, and moves as objects are made.
#[test]
fn handseed_follows_new_objects() {
    let mut s = session();
    let seed = |s: &Session| format!("\"{:X}\"", s.doc().unwrap().next_handle().0);
    let before = ok(&mut s, "(getvar \"HANDSEED\")");
    assert_eq!(before, seed(&s));
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0)))");
    let after = ok(&mut s, "(getvar \"HANDSEED\")");
    assert_eq!(after, seed(&s));
    assert_ne!(after, before);
    assert!(eval(&mut s, "(setvar \"HANDSEED\" \"FFFFFF\")").is_err(), "read-only");
    // A handle the file's own objects hold is skipped, as allocation skips it.
    let d = s.doc_mut().unwrap();
    let held = d.handseed;
    std::sync::Arc::make_mut(&mut d.foreign).handles.insert(cadcraft_doc::Handle(held), ("NOD".into(), String::new()));
    assert_eq!(ok(&mut s, "(getvar \"HANDSEED\")"), format!("\"{:X}\"", held + 1));
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0)))");
    assert_eq!(ok(&mut s, "(cdr (assoc 5 (entget (entlast))))"), format!("\"{:X}\"", held + 1));
}

#[test]
fn entity_lists_carry_xdata_in_group_minus_3() {
    let mut s = session();
    // entmake with a -3 group puts the xdata on the new entity; entget shows it only when asked.
    let made = ok(
        &mut s,
        "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0) (-3 (\"ACME\" (1000 . \"D-07\") (1070 . 3) (1040 . 2.5) (1010 1.0 2.0 0.0) (1005 . \"2A\") (1071 . 100000)) (\"PE_URL\" (1000 . \"https://example.com\")))))",
    );
    assert!(made.contains("LINE"));
    assert_eq!(ok(&mut s, "(assoc -3 (entget (entlast)))"), "nil");
    assert_eq!(
        ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"acme\"))))"),
        "((\"ACME\" (1000 . \"D-07\") (1070 . 3) (1040 . 2.5) (1010 1.0 2.0 0.0) (1005 . \"2A\") (1071 . 100000.0)))"
    );
    // Group 1070 is INT, whereas group 1071 is REAL in AutoLISP's entget while remaining a 32-bit
    // integer in the drawing/API and when written back with entmod.
    assert_eq!(
        ok(
            &mut s,
            "(setq g (cdr (car (cdr (assoc -3 (entget (entlast) '(\"ACME\"))))))) (list (type (cdr (assoc 1070 g))) (type (cdr (assoc 1071 g))))"
        ),
        "(INT REAL)"
    );
    assert!(ok(&mut s, "(entmod (entget (entlast) '(\"ACME\")))").contains("LINE"));
    assert_eq!(ok(&mut s, "(length (cdr (assoc -3 (entget (entlast) '(\"*\")))))"), "2");
    assert_eq!(ok(&mut s, "(length (cdr (assoc -3 (entget (entlast) '(\"PE_*\" \"nope\")))))"), "1");
    assert_eq!(ok(&mut s, "(assoc -3 (entget (entlast) '(\"nope\")))"), "nil");
    // The xdata is what the drawing holds (the API sees 1070 and 1071 as integers too).
    let x = s.execute("entities", &serde_json::json!({"xdata": "ACME"})).unwrap();
    assert_eq!(x["entities"][0]["xdata"]["ACME"][1], serde_json::json!([1070, 3]));
    assert_eq!(x["entities"][0]["xdata"]["ACME"][5], serde_json::json!([1071, 100000]));
    // entmod without -3 keeps the xdata; with -3 it replaces the named applications' data and
    // removes one listed without groups; the others stay.
    ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 8 \"WALLS\") (assoc 8 d) d))");
    assert_eq!(ok(&mut s, "(length (cdr (assoc -3 (entget (entlast) '(\"*\")))))"), "2");
    ok(&mut s, "(entmod (append (entget (entlast)) (list (list -3 (list \"ACME\" (cons 1070 9))))))");
    assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"ACME\"))))"), "((\"ACME\" (1070 . 9)))");
    assert_eq!(ok(&mut s, "(length (cdr (assoc -3 (entget (entlast) '(\"*\")))))"), "2");
    ok(&mut s, "(entmod (append (entget (entlast)) '((-3 (\"PE_URL\")))))");
    assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"*\"))))"), "((\"ACME\" (1070 . 9)))");
    // Bad xdata is refused as a bad list (nil), and nothing changes.
    for bad in [
        "(-3 (\"ACME\" (1002 . \"{\")))",
        "(-3 (\"ACME\" (8 . \"0\")))",
        "(-3 (\"ACME\" (1070 . 70000)))",
        "(-3 (\"ACME\" (1071 . 1.5)))",
        "(-3 (\"ACME\" (1071 . 2147483648.0)))",
        "(-3 (\"ACME\" (1071 . -2147483649.0)))",
        "(-3 (\"ACME\" (1010 1.0)))",
        "(-3 (\"CADCRAFT\" (1000 . \"x\")))",
        "(-3 (\"\" (1000 . \"x\")))",
        "(-3 (7 (1000 . \"x\")))",
        "(-3 (\"ACME\" 5))",
    ] {
        assert_eq!(ok(&mut s, &format!("(entmod (append (entget (entlast)) '({bad})))")), "nil", "{bad}");
        assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"*\"))))"), "((\"ACME\" (1070 . 9)))", "{bad}");
    }
    assert!(eval(&mut s, "(entget (entlast) \"ACME\")").is_err(), "the second argument is a list");
    // regapp: the name when new, nil once registered (by regapp or by xdata an object carries);
    // the APPID table lists both.
    assert_eq!(ok(&mut s, "(regapp \"ACME\")"), "nil");
    assert_eq!(ok(&mut s, "(regapp \"MYAPP\")"), "\"MYAPP\"");
    assert_eq!(ok(&mut s, "(regapp \"myapp\")"), "nil");
    assert_eq!(ok(&mut s, "(regapp \"bad*name\")"), "nil");
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (tblsearch \"APPID\" \"acme\")))"), "\"ACME\"");
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (tblsearch \"APPID\" \"MYAPP\")))"), "\"MYAPP\"");
    assert_eq!(ok(&mut s, "(tblsearch \"APPID\" \"PE_URL\")"), "nil");
}

#[test]
fn group_1071_boundary_reals_round_trip_as_32bit_integers() {
    let mut s = session();
    let made =
        ok(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0) (-3 (\"LIMITS\" (1071 . 2147483647.0) (1071 . -2147483648.0) (1071 . -0.0)))))");
    assert!(made.contains("LINE"));
    assert_eq!(ok(&mut s, "(type (cdr (assoc 1071 (cdr (car (cdr (assoc -3 (entget (entlast) '(\"LIMITS\")))))))))"), "REAL");
    assert!(ok(&mut s, "(entmod (entget (entlast) '(\"LIMITS\")))").contains("LINE"));
    let lim = s.execute("entities", &serde_json::json!({"xdata": "LIMITS"})).unwrap();
    assert_eq!(lim["entities"][0]["xdata"]["LIMITS"], serde_json::json!([[1071, 2147483647], [1071, -2147483648], [1071, 0]]));
}

#[test]
fn entmake_refuses_xdata_over_the_object_limit_across_applications() {
    // Each application's groups fit the per-application cap; together they exceed what an object
    // may hold, so the list is refused (nil) and nothing is made.
    let mut s = session();
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0)))");
    let last = ok(&mut s, "(entlast)");
    let groups = "(1000 . \"x\") ".repeat(cadcraft_doc::MAX_XDATA_GROUPS / 2 + 8);
    let code = format!("(entmake '((0 . \"LINE\") (10 0 0 0) (11 9 0 0) (-3 (\"A1\" {groups}) (\"A2\" {groups}))))");
    assert_eq!(ok(&mut s, &code), "nil");
    assert_eq!(ok(&mut s, "(entlast)"), last, "nothing was made");
    // Half of that on one application is within the limit and is made.
    let code = format!("(entmake '((0 . \"LINE\") (10 0 0 0) (11 9 0 0) (-3 (\"A1\" {groups}))))");
    assert!(ok(&mut s, &code).contains("LINE"));
    assert_ne!(ok(&mut s, "(entlast)"), last);
}

#[test]
fn a_dotted_minus_3_group_is_refused() {
    // `(-3 . 7)` names no applications; it is a bad list (nil), not an empty one.
    let mut s = session();
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0) (-3 (\"ACME\" (1070 . 9)))))");
    let last = ok(&mut s, "(entlast)");
    assert_eq!(ok(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 9 0 0) (-3 . 7)))"), "nil");
    assert_eq!(ok(&mut s, "(entlast)"), last, "nothing was made");
    assert_eq!(ok(&mut s, "(entmod (append (entget (entlast)) '((-3 . 7))))"), "nil");
    assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"*\"))))"), "((\"ACME\" (1070 . 9)))");
    // The same one level down: an application whose groups are not a proper list is refused,
    // not read as "no groups" (which would remove its data), and a dotted tail after real
    // groups is not dropped.
    for bad in ["(\"ACME\" . 7)", "(\"ACME\" (1070 . 1) . 5)", "(\"NEW\" . \"x\")"] {
        assert_eq!(ok(&mut s, &format!("(entmod (append (entget (entlast)) '((-3 {bad}))))")), "nil", "{bad}");
        assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"*\"))))"), "((\"ACME\" (1070 . 9)))", "{bad}");
        assert_eq!(ok(&mut s, &format!("(entmake '((0 . \"LINE\") (10 0 0 0) (11 9 0 0) (-3 {bad})))")), "nil", "{bad}");
        assert_eq!(ok(&mut s, "(entlast)"), last, "{bad}");
    }
}

#[test]
fn runs_of_one_application_in_any_case_are_one_list() {
    // A file with `ACME` and `acme` runs on one entity: entget shows one application with every
    // group, and writing that list back with entmod keeps them all.
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n2A\n8\n0\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n0\n\
        1001\nACME\n1070\n1\n1001\nacme\n1070\n2\n1001\nOTHER\n1000\nx\n0\nENDSEC\n0\nEOF\n";
    let mut s = session();
    s.open_drawing(cadcraft_io::read_dxf(dxf.as_bytes()).unwrap(), "runs", None);
    let want = "((\"ACME\" (1070 . 1) (1070 . 2)) (\"OTHER\" (1000 . \"x\")))";
    assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"*\"))))"), want);
    assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"acme\"))))"), "((\"ACME\" (1070 . 1) (1070 . 2)))");
    assert!(ok(&mut s, "(entmod (entget (entlast) '(\"*\")))").contains("LINE"));
    assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"*\"))))"), want);
}

#[test]
fn acad_xdata_of_a_dimension_is_refused_but_kept_on_other_entities() {
    // A dimension's ACAD run is its DSTYLE overrides, written from the model: raw ACAD groups
    // on it are refused (nil, nothing changes). On a line, ACAD is foreign data and stays.
    let mut s = session();
    s.script("dimlinear 0,0 10,0 5,-3\n").unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (entlast))))"), "\"DIMENSION\"");
    assert_eq!(ok(&mut s, "(entmod (append (entget (entlast)) '((-3 (\"ACAD\" (1070 . 1))))))"), "nil");
    assert_eq!(ok(&mut s, "(assoc -3 (entget (entlast) '(\"*\")))"), "nil");
    let made = ok(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0) (-3 (\"ACAD\" (1000 . \"MINE\") (1070 . 42)))))");
    assert!(made.contains("LINE"));
    assert_eq!(ok(&mut s, "(cdr (assoc -3 (entget (entlast) '(\"ACAD\"))))"), "((\"ACAD\" (1000 . \"MINE\") (1070 . 42)))");
}

#[test]
fn entity_lists_hold_angles_in_radians() {
    let mut s = session();
    let near = |s: &mut Session, expr: &str, want: &str| {
        let code = format!("(equal {expr} {want} 1e-9)");
        assert_eq!(ok(s, &code), "T", "{expr} is {}, not {want}", ok(s, expr));
    };
    // A DXF file holds an ARC's 50 and 51 in degrees; entget gives radians (#1165).
    s.script("ARC\nC\n0,0\n10,0\n0,10\n").unwrap();
    near(&mut s, "(cdr (assoc 50 (entget (entlast))))", "0.0");
    near(&mut s, "(cdr (assoc 51 (entget (entlast))))", "(/ pi 2)");
    // ssget filters compare against the values entget shows.
    assert_eq!(ok(&mut s, "(sslength (ssget \"X\" '((0 . \"ARC\") (-4 . \"<\") (51 . 2.0))))"), "1");
    // entmod takes radians.
    ok(&mut s, "(setq d (entget (entlast))) (entmod (subst (cons 51 pi) (assoc 51 d) d))");
    let end = s.doc().unwrap().model.iter().find_map(|e| match &e.kind {
        cadcraft_doc::EntityKind::Arc(a) => Some(a.end),
        _ => None,
    });
    assert!(end.is_some_and(|a| (a - std::f64::consts::PI).abs() < 1e-9), "{end:?}");

    // TEXT rotation (50) and oblique angle (51), through entmake.
    ok(&mut s, "(entmake (list '(0 . \"TEXT\") '(10 0.0 0.0 0.0) '(40 . 2.5) '(1 . \"abc\") (cons 50 (/ pi 6)) '(51 . 0.25)))");
    let text = s.doc().unwrap().model.iter().find_map(|e| match &e.kind {
        cadcraft_doc::EntityKind::Text(t) => Some((t.rotation, t.oblique)),
        _ => None,
    });
    assert!(text.is_some_and(|(r, o)| (r - std::f64::consts::FRAC_PI_6).abs() < 1e-9 && (o - 0.25).abs() < 1e-9), "{text:?}");
    near(&mut s, "(cdr (assoc 50 (entget (entlast))))", "(/ pi 6)");
    near(&mut s, "(cdr (assoc 51 (entget (entlast))))", "0.25");

    // HATCH pattern angle (52) and pattern line angle (53): ANSI31 at 0 has its lines at 45°.
    s.script("CIRCLE\n0,0\n10\n-HATCH\nP\nANSI31\n1\n0\n0,0\n\n").unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (entlast))))"), "\"HATCH\"");
    near(&mut s, "(cdr (assoc 52 (entget (entlast))))", "0.0");
    near(&mut s, "(cdr (assoc 53 (entget (entlast))))", "(/ pi 4)");

    // MTEXT: 50 before the column type (75) is the rotation, after it a column height.
    ok(
        &mut s,
        "(entmake (list '(0 . \"MTEXT\") '(10 0.0 0.0 0.0) '(40 . 2.5) '(41 . 10.0) '(1 . \"abc\") (cons 50 (/ pi 3)) '(75 . 2) '(76 . 2) '(79 . 0) '(48 . 10.0) '(49 . 1.0) '(50 . 2.0) '(50 . 30.0) '(50 . 20.0)))",
    );
    let mtext = s.doc().unwrap().model.iter().find_map(|e| match &e.kind {
        cadcraft_doc::EntityKind::MText(t) => Some((t.rotation, t.columns.as_ref().map(|c| c.heights.clone()))),
        _ => None,
    });
    assert!(
        mtext.as_ref().is_some_and(|(r, h)| (r - std::f64::consts::FRAC_PI_3).abs() < 1e-9 && h.as_deref() == Some(&[30.0, 20.0][..])),
        "{mtext:?}"
    );
    near(&mut s, "(cdr (assoc 50 (entget (entlast))))", "(/ pi 3)");
    let d = ok(&mut s, "(entget (entlast))");
    assert!(d.contains("(50 . 30.0) (50 . 20.0)"), "{d}");
}

#[test]
fn walking_a_selection_copies_at_most_linearly_many_handles() {
    use super::drawing::COPIED_HANDLES;
    let copies = |n: usize| {
        let mut s = session();
        let points: Vec<_> = (0..n).map(|x| [x, 0]).collect();
        s.execute("point", &json!({ "points": points })).unwrap();
        ok(&mut s, r#"(setq ss (ssget "X") i 0)"#);
        COPIED_HANDLES.set(0);
        let walk = "(while (< i (sslength ss)) (setq e (ssname ss i) i (1+ i))) (sssetfirst nil ss) i";
        assert_eq!(ok(&mut s, walk), n.to_string());
        COPIED_HANDLES.get()
    };
    let (small, large) = (copies(8), copies(64));
    assert!(large <= 8 * small, "copied {small} and {large} handles");
}

#[test]
fn selection_sets_and_filters() {
    let mut s = session();
    ok(&mut s, "(command \"_.CIRCLE\" '(0 0) 1) (command \"_.CIRCLE\" '(10 0) 2) (command \"_.LINE\" '(0 5) '(20 5) \"\")");
    assert_eq!(ok(&mut s, "(sslength (ssget \"_X\" '((0 . \"CIRCLE\"))))"), "2");
    assert_eq!(ok(&mut s, "(sslength (ssget \"X\" '((0 . \"CIRCLE,LINE\"))))"), "3");
    assert_eq!(ok(&mut s, "(sslength (ssget \"X\" '((-4 . \"<OR\") (0 . \"LINE\") (40 . 2.0) (-4 . \"OR>\"))))"), "2");
    assert_eq!(ok(&mut s, "(sslength (ssget \"X\" '((0 . \"CIRCLE\") (-4 . \">\") (40 . 1.5))))"), "1");
    assert_eq!(ok(&mut s, "(ssget \"X\" '((0 . \"ARC\")))"), "nil");
    assert_eq!(ok(&mut s, "(sslength (ssget \"_W\" '(-5 -5) '(5 5)))"), "1");
    assert_eq!(ok(&mut s, "(sslength (ssget \"_C\" '(-5 -5) '(5 6)))"), "2");
    assert_eq!(ok(&mut s, "(setq ss (ssadd)) (ssadd (entlast) ss) (sslength ss)"), "1");
    assert_eq!(ok(&mut s, "(ssdel (entlast) ss) (sslength ss)"), "0");
    assert_eq!(ok(&mut s, "(ssname (ssget \"X\") 99)"), "nil");
}

/// The layout tab (410) and the space (67) filter a selection, though a model space object has no
/// group 67 of its own (#4495).
#[test]
fn selection_filters_by_layout_and_space() {
    let mut s = session();
    ok(&mut s, "(command \"_.LINE\" '(0 0) '(1 0) \"\") (command \"_.LINE\" '(0 1) '(1 1) \"\")");
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    ok(&mut s, "(command \"_.LINE\" '(0 2) '(1 2) \"\")");
    let mut count = |filter: &str| ok(&mut s, &format!("(setq ss (ssget \"_X\" (list '(0 . \"LINE\") {filter}))) (if ss (sslength ss) 0)"));
    assert_eq!(count("'(410 . \"Model\")"), "2");
    assert_eq!(count("(cons 410 (getvar \"CTAB\"))"), "1");
    assert_eq!(count("'(410 . \"layout*\")"), "1", "a pattern, in any case");
    assert_eq!(count("'(410 . \"Layout2\")"), "0");
    assert_eq!(count("'(67 . 0)"), "2");
    assert_eq!(count("'(67 . 1)"), "1");
    assert_eq!(count("'(-4 . \"<NOT\") '(67 . 1) '(-4 . \"NOT>\")"), "2");
}

#[test]
fn tables_and_variables() {
    let mut s = session();
    ok(&mut s, "(command \"_.-LAYER\" \"_M\" \"DOORS\" \"_C\" \"1\" \"\" \"\")");
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (tblsearch \"LAYER\" \"doors\")))"), "\"DOORS\"");
    assert_eq!(ok(&mut s, "(tblsearch \"LAYER\" \"nope\")"), "nil");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (tblnext \"LAYER\" t)))"), "\"LAYER\"");
    assert_eq!(ok(&mut s, "(getvar \"CLAYER\")"), "\"DOORS\"");
    assert_eq!(ok(&mut s, "(setvar \"OSMODE\" 0)"), "0");
    assert_eq!(ok(&mut s, "(getvar \"OSMODE\")"), "0");
    assert_eq!(ok(&mut s, "(getvar \"NOSUCHVAR\")"), "nil");
}

#[test]
fn tblsearch_block_reports_xref_flags_and_path() {
    let mut s = session();
    let d = s.doc_mut().unwrap();
    d.blocks.insert("plain".to_string(), std::sync::Arc::new(cadcraft_doc::Block::new("plain")));
    let mut b = cadcraft_doc::Block::new("xr");
    b.xref_path = Some("c:/x/src.dxf".into());
    b.xref_overlay = true;
    b.xref_status = cadcraft_doc::XrefStatus::Loaded;
    d.blocks.insert("xr".to_string(), std::sync::Arc::new(b));
    let mut attached = cadcraft_doc::Block::new("xa");
    attached.xref_path = Some("c:/x/other.dxf".into());
    d.blocks.insert("xa".to_string(), std::sync::Arc::new(attached));
    assert_eq!(ok(&mut s, "(cdr (assoc 70 (tblsearch \"BLOCK\" \"xa\")))"), "4");
    assert_eq!(ok(&mut s, "(cdr (assoc 70 (tblsearch \"BLOCK\" \"xr\")))"), "44");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (tblsearch \"BLOCK\" \"xr\")))"), "\"c:/x/src.dxf\"");
    assert_eq!(ok(&mut s, "(cdr (assoc 70 (tblsearch \"BLOCK\" \"plain\")))"), "0");
    assert_eq!(ok(&mut s, "(assoc 1 (tblsearch \"BLOCK\" \"plain\"))"), "nil");
}

#[test]
fn getvar_drawing_and_session_variables() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(list (getvar \"DWGPREFIX\") (getvar \"DWGTITLED\"))"), "(\"\" 0)");
    assert_eq!(ok(&mut s, "(list (getvar \"FILEDIA\") (getvar \"CMDECHO\") (getvar \"TILEMODE\"))"), "(1 1 1)");
    assert_eq!(ok(&mut s, "(setvar \"FILEDIA\" 0) (setvar \"CMDECHO\" 0) (getvar \"FILEDIA\")"), "0");
    // Both belong to the session, so they survive a switch to another drawing.
    s.new_drawing(true);
    assert_eq!(ok(&mut s, "(list (getvar \"FILEDIA\") (getvar \"CMDECHO\"))"), "(0 0)");
    assert_eq!(ok(&mut s, "(getvar \"CMDACTIVE\")"), "0");
    let dir = std::env::temp_dir();
    let file = dir.join("lisp_getvar_test.dxf");
    s.state_mut().unwrap().path = Some(file.to_string_lossy().into_owned());
    let want = format!("{}{}", dir.to_string_lossy().trim_end_matches(std::path::MAIN_SEPARATOR), std::path::MAIN_SEPARATOR);
    assert_eq!(crate::sysvars::get(&s, "DWGPREFIX"), Some(serde_json::json!(want)));
    assert_eq!(ok(&mut s, "(getvar \"DWGTITLED\")"), "1");
}

/// LIMMIN, LIMMAX, SNAPBASE and HPORIGIN read as 2D point lists and INSBASE as a 3D one, not as JSON text (#2988).
#[test]
fn getvar_point_variables_are_point_lists() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(getvar \"LIMMIN\")"), "(0.0 0.0)");
    assert_eq!(ok(&mut s, "(getvar \"LIMMAX\")"), "(12.0 9.0)");
    assert_eq!(ok(&mut s, "(getvar \"SNAPBASE\")"), "(0.0 0.0)");
    assert_eq!(ok(&mut s, "(getvar \"INSBASE\")"), "(0.0 0.0 0.0)");
    assert_eq!(ok(&mut s, "(setvar \"HPORIGIN\" '(3.0 4.0)) (getvar \"HPORIGIN\")"), "(3.0 4.0)");
}

/// CECOLOR is a string in AutoCAD, whatever it was set from (#1999).
#[test]
fn getvar_cecolor_is_a_string() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(list (getvar \"CECOLOR\") (type (getvar \"CECOLOR\")))"), "(\"BYLAYER\" STR)");
    assert_eq!(ok(&mut s, "(setvar \"CECOLOR\" \"red\") (getvar \"CECOLOR\")"), "\"1\"");
    assert_eq!(ok(&mut s, "(setvar \"CECOLOR\" \"10,20,30\") (getvar \"CECOLOR\")"), "\"RGB:10,20,30\"");
}

#[test]
fn input_functions_take_supplied_answers() {
    let mut s = session();
    let r = eval_with(
        &mut s,
        "(list (getpoint \"\\nPick: \") (getreal) (getstring) (getint))",
        vec![Value::point(&[1.0, 2.0]), Value::Real(2.5), Value::str("hi"), Value::Int(3)],
    );
    assert_eq!(r, Ok("((1.0 2.0) 2.5 \"hi\" 3)".into()));
    // No answer in a programmatic run: nil.
    assert_eq!(eval(&mut s, "(getpoint)"), Ok("nil".into()));
}

#[test]
fn interactive_routine_waits_for_the_user() {
    let mut s = session();
    s.cmdline("(defun c:pt () (setq p (getpoint \"\\nWhere: \")) (command \"_.CIRCLE\" p 1) (princ))").unwrap();
    s.cmdline("PT").unwrap();
    assert!(s.lisp_running());
    assert_eq!(s.prompt_text(), "Where: ");
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(3.0, 4.0))).unwrap();
    assert!(!s.lisp_running());
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Circle(c) if c.center.x == 3.0 && c.center.y == 4.0)));
    // Typed answers and keywords.
    s.cmdline("(progn (initget 1 \"Yes No\") (setq ans (getkword \"\\nSure? [Yes/No]: \")))").unwrap();
    s.cmdline("n").unwrap();
    assert_eq!(to_text(&s.lisp_var("ANS"), true), "\"No\"");
    // Bit 128 lets getkword return arbitrary text; a keyword still wins.
    s.cmdline("(progn (initget 128 \"SElect CUrrent\") (setq ans (getkword \"\\nOption: \")))").unwrap();
    s.cmdline("banana").unwrap();
    assert_eq!(to_text(&s.lisp_var("ANS"), true), "\"banana\"");
    s.cmdline("(progn (initget 128 \"SElect CUrrent\") (setq ans (getkword \"\\nOption: \")))").unwrap();
    s.cmdline("cu").unwrap();
    assert_eq!(to_text(&s.lisp_var("ANS"), true), "\"CUrrent\"");
    s.cmdline("(setq d (getdist '(0 0)))").unwrap();
    s.cmdline("3,4").unwrap();
    assert_eq!(to_text(&s.lisp_var("D"), true), "5.0");
    // Esc cancels the routine.
    s.cmdline("(setq z (getint))").unwrap();
    s.cancel();
    assert!(!s.lisp_running());
    // `pause` lets the user answer one prompt of a command.
    s.cmdline("(command \"_.CIRCLE\" pause 2)").unwrap();
    assert!(s.lisp_running());
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(50.0, 50.0))).unwrap();
    assert!(!s.lisp_running());
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Circle(c) if c.center.x == 50.0 && c.radius == 2.0)));
}

#[test]
fn getangle_is_relative_to_angbase() {
    let mut s = session();
    // AutoLISP sets angle variables in radians: ANGBASE 90 degrees.
    s.cmdline("(setvar \"ANGBASE\" (/ pi 2))").unwrap();
    // A picked point at 180° in world terms is 90° from ANGBASE.
    s.cmdline("(setq a (getangle '(0 0)))").unwrap();
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(-1.0, 0.0))).unwrap();
    assert_eq!(to_text(&s.lisp_var("A"), true), "1.5708");
    // getorient ignores ANGBASE.
    s.cmdline("(setq o (getorient '(0 0)))").unwrap();
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(-1.0, 0.0))).unwrap();
    assert_eq!(to_text(&s.lisp_var("O"), true), "3.14159");
    // A typed angle is already measured from ANGBASE.
    s.cmdline("(setq t2 (getangle))").unwrap();
    s.cmdline("180").unwrap();
    assert_eq!(to_text(&s.lisp_var("T2"), true), "3.14159");
}

/// `getvar` and `setvar` take angle variables in radians, as AutoCAD 2024's do (each set to 30 by
/// SETVAR, or to `(/ pi 6)` by `setvar`, reads 0.5235987755982987; DIMJOGANG's 45 degrees reads
/// 0.785398), while the SETVAR command keeps degrees.
#[test]
fn getvar_and_setvar_take_angle_variables_in_radians() {
    let mut s = session();
    let degrees = |s: &Session, name: &str| crate::sysvars::get(s, name).and_then(|v| v.as_f64()).unwrap();
    // The defaults: polar tracking every 90 degrees, a 45-degree jog.
    assert_eq!(ok(&mut s, "(list (equal (getvar \"POLARANG\") (/ pi 2) 1e-12) (equal (getvar \"DIMJOGANG\") (/ pi 4) 1e-12))"), "(T T)");
    // Set from LISP in radians, shown by SETVAR in degrees.
    for (name, radians, deg) in
        [("SNAPANG", "(/ pi 6)", 30.0), ("CHAMFERD", "0.95993108859688", 55.0), ("ANGBASE", "(/ pi 2)", 90.0), ("POLARANG", "(/ pi 4)", 45.0)]
    {
        ok(&mut s, &format!("(setvar \"{name}\" {radians})"));
        assert!((degrees(&s, name) - deg).abs() < 1e-9, "{name}: {}", degrees(&s, name));
        assert_eq!(ok(&mut s, &format!("(equal (getvar \"{name}\") {radians} 1e-12)")), "T", "{name}");
    }
    // Set by the SETVAR command in degrees, read by LISP in radians.
    s.cmdline("SETVAR HPANG 45").unwrap();
    assert!((degrees(&s, "HPANG") - 45.0).abs() < 1e-9);
    assert_eq!(ok(&mut s, "(equal (getvar \"HPANG\") 0.7853981633974482 1e-12)"), "T");
    // DIMJOGANG set to a whole number of degrees still takes a fraction of one from LISP.
    s.cmdline("SETVAR DIMJOGANG 45").unwrap();
    ok(&mut s, "(setvar \"DIMJOGANG\" 0.5)");
    assert!((degrees(&s, "DIMJOGANG") - 0.5_f64.to_degrees()).abs() < 1e-9, "{}", degrees(&s, "DIMJOGANG"));
    // It takes the value the dimension style takes: `true` is a DIMSCALE of 1.
    crate::sysvars::set(&mut s, "DIMSCALE", &serde_json::json!(true)).unwrap();
    assert_eq!(crate::sysvars::get(&s, "DIMSCALE").and_then(|v| v.as_f64()), Some(1.0));
    // Other variables are as they were.
    assert_eq!(ok(&mut s, "(getvar \"ANGDIR\")"), "0");
}

#[test]
fn appload_and_load() {
    let mut s = session();
    let r =
        s.execute("appload", &serde_json::json!({"name": "tools.lsp", "text": "(defun c:hi () (princ \"hi\") (princ)) (setq loaded 1)"})).unwrap();
    assert!(r.get("error").is_none(), "{r}");
    assert!(s.log.iter().any(|l| l == "tools.lsp successfully loaded."));
    s.cmdline("HI").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("hi"));
    // (load) finds a file APPLOAD loaded, by name.
    assert_eq!(ok(&mut s, "(setq loaded 0) (load \"tools\") loaded"), "1");
    assert!(eval(&mut s, "(load \"no-such-file-anywhere\")").is_err());
    assert_eq!(ok(&mut s, "(load \"no-such-file-anywhere\" 'missing)"), "MISSING");
    let r = s.execute("lisp", &serde_json::json!({"code": "(princ \"x\") (* 6 7)"})).unwrap();
    assert_eq!(r["value"], "42");
    assert_eq!(r["output"][0], "x");
    let r = s.execute("lisp", &serde_json::json!({"code": "(car 1)"})).unwrap();
    assert!(r["error"].as_str().is_some_and(|e| e.contains("bad argument type")));
}

/// Echo lines until the next one trims the command history from the front.
fn fill_history(s: &mut Session) {
    // Grow it to its first trim, then back up to the length it had just before it.
    let mut top = 0;
    loop {
        let len = s.log.len();
        s.echo("filler");
        if s.log.len() < len {
            break;
        }
        top = s.log.len();
    }
    while s.log.len() < top {
        s.echo("filler");
    }
}

/// #3643: the `lisp` and `appload` JSON commands report the lines their run printed, also when
/// the command history is trimmed from the front while it runs.
#[test]
fn a_lisp_calls_output_survives_the_history_trim() {
    let mut s = session();
    // The `y` lines a reply reports; it reports nothing from before the call.
    let ys = |r: &serde_json::Value| {
        let out = r["output"].as_array().cloned().unwrap_or_default();
        assert!(!out.contains(&serde_json::json!("filler")), "{r}");
        out.iter().filter(|l| *l == "y").count()
    };
    let lines = |n: usize| format!("(repeat {n} (princ \"y\") (terpri))");
    fill_history(&mut s);
    let r = s.execute("lisp", &serde_json::json!({"code": lines(20)})).unwrap();
    assert_eq!(ys(&r), 20, "{r}");
    fill_history(&mut s);
    let r = s.execute("appload", &serde_json::json!({"name": "ys.lsp", "text": lines(20)})).unwrap();
    assert_eq!(ys(&r), 20, "{r}");
    // A run that prints more than the history holds reports every line still held: all its own.
    fill_history(&mut s);
    let held = s.log.len();
    let r = s.execute("lisp", &serde_json::json!({"code": lines(held + 100)})).unwrap();
    assert_eq!(ys(&r), s.log.len(), "{r}");
}

/// `command` gives an entity name, alone or as `entsel` returns it (name and point), to a prompt
/// picking one object: the point picks that object, and a bare name stands at its DXF group 10
/// point. Each call and its numbers are AutoCAD 2024's (accoreconsole, read back with `entget`);
/// AutoCAD ran TRIM and EXTEND in Standard mode there.
#[test]
fn command_names_objects_at_prompts_picking_one() {
    use cadcraft_doc::EntityKind;
    let near = |a: [f64; 2], b: [f64; 2]| (0..2).all(|i| (a[i] - b[i]).abs() <= 1e-9 * a[i].abs().max(1.0));
    // The drawing's points, lines and polyline widths after `forms`, each evaluated on its own.
    let run = |forms: &[&str]| {
        let mut s = session();
        ok(&mut s, "(setvar \"TRIMEXTENDMODE\" 0)");
        for f in forms {
            ok(&mut s, f);
        }
        assert!(s.running.is_none(), "{forms:?}: a command is still running");
        let (mut points, mut lines, mut widths) = (Vec::new(), Vec::new(), Vec::new());
        for e in s.doc().unwrap().model.iter() {
            match &e.kind {
                EntityKind::Point(p) => points.push([p.p.x, p.p.y]),
                EntityKind::Line(l) => lines.push(([l.a.x, l.a.y], [l.b.x, l.b.y])),
                EntityKind::LwPolyline(pl) => widths.push(pl.const_width),
                _ => {}
            }
        }
        (points, lines, widths)
    };
    let has_point = |points: &[[f64; 2]], p: [f64; 2]| points.iter().any(|q| near(*q, p));
    let has_line = |lines: &[([f64; 2], [f64; 2])], a: [f64; 2], b: [f64; 2]| lines.iter().any(|(p, q)| near(*p, a) && near(*q, b));
    let line = |name: &str, a: [f64; 2], b: [f64; 2]| {
        format!("(setq {name} (progn (entmake '((0 . \"LINE\") (10 {} {} 0.0) (11 {} {} 0.0))) (entlast)))", a[0], a[1], b[0], b[1])
    };

    // A circle named alone stands at its centre, where nothing is drawn.
    let (points, ..) = run(&[
        "(setq a (progn (entmake '((0 . \"CIRCLE\") (10 0.0 0.0 0.0) (40 . 15.0))) (entlast)))",
        "(command \"_.MEASURE\" a 10.275598705220492)",
    ]);
    assert!(points.len() == 9 && has_point(&points, [14.89599800946832, -1.763304653744166]), "{points:?}");
    // An arc named alone stands at its centre too, as near to either end: MEASURE runs from its
    // end (250°), so its points run from 233.4° down to 34.4°, not from 46.6° up.
    let (points, ..) = run(&[
        "(setq a (progn (entmake '((0 . \"ARC\") (10 -35000.0 81000.0 0.0) (40 . 1000.0) (50 . 0.5235987755982988) (51 . 4.363323129985824))) (entlast)))",
        "(command \"_.MEASURE\" a 289.4960530820059)",
    ]);
    assert!(points.len() == 13 && has_point(&points, [-35596.04133310627, 80197.0462471419]), "{points:?}");
    assert!(has_point(&points, [-34174.59349504207, 81564.53883973838]), "{points:?}");
    // PEDIT takes a polyline by name.
    let (_, _, widths) = run(&[
        "(setq a (progn (entmake '((0 . \"LWPOLYLINE\") (100 . \"AcDbEntity\") (100 . \"AcDbPolyline\") (90 . 3) (70 . 0) (10 0.0 0.0) (10 30.0 0.0) (42 . 0.4) (10 40.0 20.0))) (entlast)))",
        "(command \"_.PEDIT\" a \"_W\" 1.25 \"\")",
    ]);
    assert_eq!(widths, [1.25]);
    // `entsel` lists: the point picks the end LENGTHEN moves, BREAK's first point, the piece
    // TRIM removes and the end EXTEND moves.
    let (_, lines, _) = run(&[
        &line("a", [0.0, 0.0], [-11.745250375031729, -27.60523670660726]),
        "(command \"_.LENGTHEN\" \"_DE\" 5.0 (list a '(-10.962233683362948 -25.764887592833446)) \"\")",
    ]);
    assert!(has_line(&lines, [0.0, 0.0], [-13.70279210420368, -32.2061094910418]), "{lines:?}");
    let (_, lines, _) = run(&[
        &line("a", [0.0, 0.0], [-97.11873949964188, 23.831710765295487]),
        "(command \"_.BREAK\" (list a '(-19.77309329359773 4.852067095763353)) '(-77.20177993977879 18.94434070674469))",
    ]);
    assert!(lines.len() == 2 && has_line(&lines, [0.0, 0.0], [-19.77309329359773, 4.852067095763352]), "{lines:?}");
    assert!(has_line(&lines, [-77.20177993977879, 18.94434070674469], [-97.11873949964188, 23.83171076529548]), "{lines:?}");
    let (_, lines, _) = run(&[
        &line("a", [-38.39479850296135, -32.02872847799295], [38.39479850296135, 32.02872847799295]),
        &line("b", [-9.422796057479543, -30.193534825244917], [-15.589739201426854, 9.328216303207391]),
        &line("c", [35.428336962443794, 7.710053620262788], [-2.7893410422311042, 19.517216189270982]),
        "(command \"_.TRIM\" a b c \"\" (list a '(1.9066151653265737 1.5904878218740615)) \"\")",
    ]);
    assert!(lines.len() == 4 && has_line(&lines, [-38.39479850296135, -32.02872847799294], [-12.50626762945319, -10.43265926101876]), "{lines:?}");
    assert!(has_line(&lines, [16.31949796010634, 13.61363490476688], [38.39479850296135, 32.02872847799294]), "{lines:?}");
    let (_, lines, _) = run(&[
        &line("a", [0.0, 0.0], [18.819750237318146, -6.7688256739971955]),
        &line("b", [17.056820153998288, -35.36317014637398], [58.2221807952743, 8.2878674503852]),
        "(command \"_.EXTEND\" a b \"\" (list a '(14.11481267798861 -5.076619255497897)) \"\")",
    ]);
    assert!(has_line(&lines, [0.0, 0.0], [37.63950047463629, -13.53765134799439]), "{lines:?}");
}

/// WIPEOUT's Polyline option takes the polyline from a selection set or an entity name, as
/// `(command "_.wipeout" "_P" ss "_Y")` gives it (#2993).
#[test]
fn wipeout_polyline_takes_a_selection_set_or_a_name() {
    let pline = "(command \"_.pline\" (list 0 0) (list 10 0) (list 10 10) (list 0 10) \"_c\")";
    let kinds = |s: &Session| s.doc().unwrap().model.iter().map(|e| e.kind.dxf_name().to_string()).collect::<Vec<_>>();
    for (arg, erase, left) in [("(ssget \"_L\")", "_Y", vec!["WIPEOUT"]), ("(entlast)", "_N", vec!["LWPOLYLINE", "WIPEOUT"])] {
        let mut s = session();
        ok(&mut s, pline);
        ok(&mut s, &format!("(command \"_.wipeout\" \"_P\" {arg} \"{erase}\")"));
        assert!(s.running.is_none(), "{arg}: WIPEOUT is still running at {}", s.prompt_text());
        assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (entlast))))"), "\"WIPEOUT\"", "{arg}");
        assert_eq!(kinds(&s), left, "{arg}");
    }
    // A set saved in model space gives nothing on a layout: the prompt waits, the polyline stays.
    let mut s = session();
    ok(&mut s, pline);
    ok(&mut s, "(setq ss (ssget \"_L\"))");
    s.state_mut().unwrap().space = cadcraft_doc::Space::Paper("Layout1".into());
    let _ = eval(&mut s, "(command \"_.wipeout\" \"_P\" ss)");
    assert!(s.prompt_text().contains("Select a closed polyline"), "{}", s.prompt_text());
    assert_eq!(kinds(&s), ["LWPOLYLINE"]);
    s.cancel();
}

/// From a set that spans spaces, WIPEOUT takes the first object of the current space, and `_Y`
/// erases that one only (#2993).
#[test]
fn wipeout_polyline_passes_over_a_mixed_sets_objects_in_another_space() {
    use cadcraft_doc::{EntityKind, Space};
    let square = |x: i32| format!("(command \"_.pline\" (list {x} 0) (list {0} 0) (list {0} 10) (list {x} 10) \"_c\")", x + 10);
    let layout = Space::Paper("Layout1".into());
    for erase in ["_Y", "_N"] {
        let mut s = session();
        ok(&mut s, &square(0));
        ok(&mut s, "(setq foreign (entlast) ss (ssadd foreign))");
        s.state_mut().unwrap().space = layout.clone();
        for x in [100, 200] {
            ok(&mut s, &square(x));
            ok(&mut s, "(ssadd (entlast) ss)");
        }
        assert_eq!(ok(&mut s, "(list (sslength ss) (eq (ssname ss 0) foreign))"), "(3 T)");
        let all = |s: &Session, space: &Space| s.doc().unwrap().space(space).unwrap().iter().map(|e| (**e).clone()).collect::<Vec<_>>();
        let (model, paper) = (all(&s, &Space::Model), all(&s, &layout));
        assert_eq!((model.len(), paper.len()), (1, 2));
        ok(&mut s, &format!("(command \"_.wipeout\" \"_P\" ss \"{erase}\")"));
        assert!(s.running.is_none(), "{erase}: WIPEOUT is still running at {}", s.prompt_text());
        assert_eq!(all(&s, &Space::Model), model, "{erase}: the other space is unchanged");
        let mut after = all(&s, &layout);
        let EntityKind::Wipeout(w) = after.pop().unwrap().kind else { panic!("{erase}: no wipeout on the layout") };
        let EntityKind::LwPolyline(source) = &paper[0].kind else { panic!("{erase}: the source is a polyline") };
        assert_eq!(w.boundary, source.vertices.iter().map(|v| v.p).collect::<Vec<_>>(), "{erase}");
        assert_eq!(after, if erase == "_Y" { &paper[1..] } else { &paper[..] }, "{erase}");
    }
}

#[test]
fn a_named_object_holds_for_its_own_input_in_its_own_space() {
    use cadcraft_doc::Space;
    let mut s = session();
    ok(&mut s, "(setq a (progn (entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 10.0 0.0 0.0))) (entlast)))");
    // BREAK takes A at (5,3), off the line; a later pick there finds nothing.
    ok(&mut s, "(command \"_.BREAK\" (list a '(5.0 3.0)))");
    assert!(s.prompt_text().contains("Specify second break point"), "{}", s.prompt_text());
    let model = s.space();
    assert_eq!(s.pick_object(&model, cadcraft_geom::Vec2::new(5.0, 3.0), 0.5).unwrap(), None);
    s.cancel();
    // A paper-space copy of A named in model space picks nothing, not A under its start.
    let p = {
        let d = s.doc_mut().unwrap();
        let e = d.model.iter().next().unwrap();
        let (common, kind) = (e.common.clone(), e.kind.clone());
        d.add(&Space::Paper("Layout1".into()), common, kind).unwrap()
    };
    ok(&mut s, &format!("(command \"_.BREAK\" (handent \"{}\"))", p.hex()));
    assert!(s.prompt_text().contains("Select object"), "{}", s.prompt_text());
    s.cancel();
}

/// How many times `shown successfully loaded.` is in the log.
fn loaded_lines(s: &Session, shown: &str) -> usize {
    s.log.iter().filter(|l| **l == format!("{shown} successfully loaded.")).count()
}

/// A file that waits for input is not loaded yet: the line comes when its last form has run, and
/// not at all when the run ends in an error, in Esc or under an `*error*` handler (#4009).
#[test]
fn a_loaded_file_that_waits_reports_success_when_it_finishes() {
    let mut s = session();
    let r = s.lisp_load("wait.lsp", "(setq a (getint)) (setq b (* a 2))", false).unwrap();
    assert!(r.is_none() && s.lisp_running(), "the file does not wait");
    assert_eq!(loaded_lines(&s, "wait.lsp"), 0, "success reported while the file waits: {:?}", s.log);
    s.cmdline("7").unwrap();
    assert!(!s.lisp_running());
    assert_eq!(to_text(&s.lisp_var("B"), true), "14");
    assert_eq!(loaded_lines(&s, "wait.lsp"), 1, "{:?}", s.log);
    // A wait inside a function the file calls, and a second wait after the first.
    let r = s.lisp_load("two.lsp", "(defun f () (getint)) (setq c (+ (f) (getint)))", false).unwrap();
    assert!(r.is_none());
    s.cmdline("1").unwrap();
    assert_eq!(loaded_lines(&s, "two.lsp"), 0, "reported after the first of two waits: {:?}", s.log);
    s.cmdline("2").unwrap();
    assert_eq!(to_text(&s.lisp_var("C"), true), "3");
    assert_eq!(loaded_lines(&s, "two.lsp"), 1, "{:?}", s.log);
}

#[test]
fn a_loaded_file_that_waits_and_then_fails_is_not_reported_loaded() {
    // The error itself, then the same with an `*error*` handler that returns normally.
    for (name, text) in [("bad.lsp", "(getint) (/ 1 0)"), ("handled.lsp", "(defun *error* (m) (princ)) (getint) (/ 1 0)")] {
        let mut s = session();
        let r = s.lisp_load(name, text, false).unwrap();
        assert!(r.is_none() && s.lisp_running(), "{name} does not wait");
        s.cmdline("7").unwrap();
        assert!(!s.lisp_running(), "{name} still running");
        assert_eq!(loaded_lines(&s, name), 0, "{name} reported loaded after it failed: {:?}", s.log);
        if name == "bad.lsp" {
            assert!(s.log.iter().any(|l| l.contains("divide by zero")), "{:?}", s.log);
        }
    }
}

#[test]
fn a_loaded_file_that_waits_and_is_stopped_with_esc_is_not_reported_loaded() {
    let mut s = session();
    let r = s.lisp_load("esc.lsp", "(getint) (setq done 1)", false).unwrap();
    assert!(r.is_none());
    s.cancel();
    assert!(!s.lisp_running());
    assert_eq!(loaded_lines(&s, "esc.lsp"), 0, "{:?}", s.log);
    assert!(s.lisp_var("DONE").is_nil());
}

/// A file that finishes during the call keeps the line it has always had (once), and one that
/// fails during the call has none; a blocking load never waits.
#[test]
fn a_loaded_file_that_does_not_wait_is_reported_at_once() {
    let mut s = session();
    let r = s.lisp_load("now.lsp", "(setq a 1)", false).unwrap();
    assert!(matches!(r, Some(Ok(_))));
    assert_eq!(loaded_lines(&s, "now.lsp"), 1, "{:?}", s.log);
    let r = s.lisp_load("boom.lsp", "(/ 1 0)", false).unwrap();
    assert!(matches!(r, Some(Err(_))));
    assert_eq!(loaded_lines(&s, "boom.lsp"), 0, "{:?}", s.log);
    // Blocking: the wait is answered with nil, so the file ends and says so.
    let r = s.lisp_load("block.lsp", "(setq b (getint)) (setq c 1)", true).unwrap();
    assert!(matches!(r, Some(Ok(_))), "{r:?}");
    assert_eq!(loaded_lines(&s, "block.lsp"), 1, "{:?}", s.log);
}

/// The typed command, which reaches `lisp_load` through the command's own prompt.
#[test]
fn appload_typed_reports_a_waiting_file_when_it_finishes() {
    let dir = std::env::temp_dir().join(format!("cadcraft-appload-wait-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Wait.lsp");
    std::fs::write(&path, "(setq z (getint))").unwrap();
    let mut s = session();
    s.cmdline("APPLOAD").unwrap();
    s.cmdline(&path.to_string_lossy()).unwrap();
    assert!(s.lisp_running(), "the file does not wait");
    assert_eq!(loaded_lines(&s, "Wait.lsp"), 0, "{:?}", s.log);
    s.cmdline("5").unwrap();
    assert_eq!(to_text(&s.lisp_var("Z"), true), "5");
    assert_eq!(loaded_lines(&s, "Wait.lsp"), 1, "{:?}", s.log);
    let _ = std::fs::remove_dir_all(&dir);
}

fn var_text(s: &Session, name: &str) -> String {
    to_text(&s.lisp_var(name), true)
}

/// A script line that answers `(getstring T)` is the whole line, spaces included, as at a CAD
/// prompt for free text and as the command line takes it (#4011): at the top level of a routine, in
/// a `mapcar` lambda, in a function, after an earlier input on the same line, and with the rest of the
/// script going on after it.
#[test]
fn a_script_line_answers_getstring_t_whole() {
    let cases = [
        ("(setq r (getstring T \"Name: \"))", "hello big world", "\"hello big world\""),
        ("(mapcar '(lambda (x) (setq r (getstring T))) '(1))", "hello big world", "\"hello big world\""),
        ("(defun f () (setq r (getstring T))) (f)", "two  spaces here", "\"two  spaces here\""),
        ("(progn (setq n (getint)) (setq r (getstring T)))", "7 hello big world", "\"hello big world\""),
    ];
    let mut bad = Vec::new();
    for (code, line, want) in cases {
        let mut s = session();
        if let Err(e) = s.script(&format!("{code}\n{line}\n(setq after 1)\n")) {
            bad.push(format!("{code}: {e}"));
            continue;
        }
        let (r, a, n) = (var_text(&s, "R"), var_text(&s, "AFTER"), var_text(&s, "N"));
        if r != want || a != "1" || (code.contains("getint") && n != "7") {
            bad.push(format!("{code}: R = {r}, AFTER = {a}, N = {n}, wanted R = {want}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A file name with spaces typed by a script is one name (`getfiled`, new-file mode).
#[test]
fn a_script_line_answers_getfiled_whole() {
    let path = std::env::temp_dir().join("cadcraft 4011 no such file.txt").to_string_lossy().replace('\\', "/");
    let mut s = session();
    s.script(&format!("(setq f (getfiled \"Save\" \"\" \"txt\" 33))\n{path}\n")).unwrap();
    assert_eq!(var_text(&s, "F"), format!("\"{path}\""));
}

/// What must not change: `getstring` without T stops at the first space (the rest of the script
/// line is not its text), a prompt with keywords reads one word, numbers are read one a token, and
/// the typed command line and a programmatic run's `inputs` still give the whole text.
#[test]
fn other_lisp_input_is_read_as_before() {
    // `getstring` without T: a word is an answer, so two words are two answers.
    let mut s = session();
    s.script("(setq r (list (getstring) (getstring)))\nhello big\n").unwrap();
    assert_eq!(var_text(&s, "R"), "(\"hello\" \"big\")");
    // A keyword prompt takes the first word of the line, which is the keyword.
    let mut s = session();
    let _ = s.script("(initget 1 \"Yes No\")\n(setq r (getstring T))\nyes more words\n");
    assert_eq!(var_text(&s, "R"), "\"Yes\"");
    // Two integers on one line are two answers.
    let mut s = session();
    s.script("(setq r (list (getint) (getint)))\n5 6\n").unwrap();
    assert_eq!(var_text(&s, "R"), "(5 6)");
    // The command line takes the whole line at `(getstring T)`.
    let mut s = session();
    s.cmdline("(setq r (getstring T))").unwrap();
    s.cmdline("hello big world").unwrap();
    assert_eq!(var_text(&s, "R"), "\"hello big world\"");
    // A programmatic run gets its `inputs` as they are.
    let mut s = session();
    let r = s.lisp_eval("(getstring T)", false, true, vec![Value::str("hello big world")]).unwrap();
    assert!(matches!(&r, Some(Ok(v)) if to_text(v, true) == "\"hello big world\""), "{r:?}");
}

#[test]
fn appload_reads_a_lsp_path_and_reports_its_commands() {
    let dir = std::env::temp_dir().join(format!("cadcraft-appload-lisp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Tools.LSP");
    std::fs::write(&path, "(defun c:hi () (princ \"hi\") (princ)) (defun c:bye () (princ))").unwrap();
    let mut s = session();
    let r = s.execute("appload", &serde_json::json!({"path": path.to_string_lossy()})).unwrap();
    assert!(r.get("error").is_none(), "{r}");
    assert_eq!(r["commands"], serde_json::json!(["BYE", "HI"]));
    assert!(s.log.iter().any(|l| l == "Tools.LSP successfully loaded."));
    s.cmdline("HI").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("hi"));
    // Only `.lsp` files are APPLOADed, whatever the case of the extension.
    let txt = dir.join("notes.txt");
    std::fs::write(&txt, "(defun c:no () (princ))").unwrap();
    let e = s.execute("appload", &serde_json::json!({"path": txt.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains(".lsp"), "{e}");
    // A missing file and a file that fails to parse are ordinary errors.
    let missing = dir.join("missing.lsp");
    let e = s.execute("appload", &serde_json::json!({"path": missing.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("can't read"), "{e}");
    let broken = dir.join("broken.lsp");
    std::fs::write(&broken, "(defun c:oops (").unwrap();
    let e = s.execute("appload", &serde_json::json!({"path": broken.to_string_lossy()})).unwrap_err().to_string();
    assert!(!e.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn appload_keeps_the_whitespace_of_a_relative_path() {
    /// A folder in the test's current directory, removed even when an assertion fails.
    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    // A JSON call's path is read as it is given: a relative path whose folder starts with a
    // space names that folder, not the one its trimmed name would.
    let dir = TempDir(std::path::PathBuf::from(format!(" cadcraft-appload-space-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = dir.0.join("tools.lsp");
    std::fs::write(&path, "(setq space-loaded 1)").unwrap();
    let mut s = session();
    let r = s.execute("appload", &serde_json::json!({"path": path.to_string_lossy()})).unwrap();
    assert!(r.get("error").is_none(), "{r}");
    assert_eq!(ok(&mut s, "space-loaded"), "1");
    // A path of blanks only is still refused, not read as "".
    for blank in ["", " ", "\t "] {
        let e = s.execute("appload", &serde_json::json!({"path": blank})).unwrap_err().to_string();
        assert!(e.contains("`path`"), "{blank:?}: {e}");
    }
}

#[test]
fn hostile_lisp_never_panics() {
    let mut s = session();
    for code in [
        "(",
        ")",
        "'",
        "\"",
        "(1 . 2 3)",
        "(quote)",
        "(setq)",
        "(setq 1 2)",
        "(if)",
        "(defun)",
        "(defun f)",
        "(lambda)",
        "(repeat 1.5)",
        "(repeat -3 1)",
        "(foreach 1 2)",
        "(mapcar)",
        "(mapcar 'car 1)",
        "(apply 'car 1)",
        "(entget 1)",
        "(entmake '(1 2))",
        "(entmod nil)",
        "(ssget \"Q\")",
        "(ssget \"X\" '((-4 . \"<OR\")))",
        "(ssname 1 2)",
        "(command 1.5 nil '(a b))",
        "(tblsearch 1 2)",
        "(rtos 1 9)",
        "(getvar 1)",
        "(setvar \"OSMODE\" \"x\")",
        "(open \"\" \"z\")",
        "(read-line 5)",
        "(close 5)",
        "(vl-sort 1 2)",
        "(eval (read \"(\"))",
        "(substr \"\" 1 -1)",
        "(nth 99999999 '(1))",
        "(polar 1 2 3)",
        "(inters '(0 0) '(0 0) '(0 0) '(0 0))",
        "(chr 1114112)",
    ] {
        let _ = eval(&mut s, code);
    }
    assert!(!s.lisp_running());
}

/// `entsel` and `nentsel` pick one object, so the cursor shows the pick box at their prompt. It
/// was read off the message's first word, and a routine's own message begins with a newline -- so
/// the same call showed the pick box without a message and lost it with one (#1598).
#[test]
fn an_entsel_prompt_picks_objects_whatever_its_message_says() {
    let mut s = session();
    // No message: the default "Select object: ".
    s.cmdline("(nentsel)").unwrap();
    assert!(s.current_prompt().unwrap().picks_objects(), "{}", s.prompt_text());
    s.cancel();

    // The reported case: the routine's own message, starting with a newline.
    s.cmdline("(nentsel \"\nSelect second line or polyline: \")").unwrap();
    assert!(s.current_prompt().unwrap().picks_objects(), "{}", s.prompt_text());
    s.cancel();

    // Wording that never says "select" picks an object just the same.
    s.cmdline("(entsel \"\nPick a line: \")").unwrap();
    assert!(s.current_prompt().unwrap().picks_objects(), "{}", s.prompt_text());
    s.cancel();

    // A point prompt is not a pick, and keeps its point modifiers -- including one whose own
    // message happens to begin with the word the built-in commands are read by. `picks_one` says
    // which calls pick, so the wording is only ever read where the engine wrote it (#1635 review).
    for point in ["(getpoint \"\nSpecify a point: \")", "(getpoint \"\nSelect a point: \")", "(getpoint \"Select a point: \")"] {
        s.cmdline(point).unwrap();
        assert!(!s.current_prompt().unwrap().picks_objects(), "{point}: {}", s.prompt_text());
        s.cancel();
    }
}

#[test]
fn a_waiting_routine_is_a_prompt_with_a_rubber_band() {
    let mut s = session();
    assert!(!s.prompting());
    s.cmdline("(setq c (getcorner '(0 0) \"\nOther corner: \"))").unwrap();
    // No command runs, yet a prompt waits: clicks must answer it (not select).
    assert!(s.running.is_none() && s.prompting());
    let current = s.current_prompt().unwrap();
    assert!(current.raw && current.display() == "Other corner: ");
    // getcorner drags a rectangle from its corner.
    let band = s.preview(cadcraft_geom::Vec2::new(3.0, 2.0));
    assert_eq!(band.len(), 4);
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(3.0, 2.0))).unwrap();
    assert!(!s.prompting());
    // getpoint with a base point drags a line; without one, nothing.
    s.cmdline("(getpoint '(1 1))").unwrap();
    assert_eq!(s.preview(cadcraft_geom::Vec2::new(4.0, 5.0)).len(), 1);
    s.cancel();
    s.cmdline("(getpoint)").unwrap();
    assert!(s.preview(cadcraft_geom::Vec2::new(4.0, 5.0)).is_empty());
    s.cancel();
}

#[test]
fn a_leading_newline_ends_the_command_line_instead_of_adding_an_empty_one() {
    let mut s = session();
    let from = s.log.len();
    s.cmdline("(progn (princ \"\nHello\") (princ \"\n\nAfter a blank\") (princ))").unwrap();
    assert_eq!(&s.log[from..], ["Hello", "", "After a blank"]);
}

/// A module written on Windows names its include in one case and ships the file in another.
/// Windows resolved that for free; a case-sensitive file system does not.
#[test]
fn load_finds_a_support_file_named_in_another_case() {
    let dir = std::env::temp_dir().join(format!("cadcraft-lisp-case-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("UpperCase.lsp"), "(setq case-test-loaded 1)").unwrap();

    let mut s = session();
    s.set_lisp_support_dir(Some(dir.clone()));
    let _ = ok(&mut s, "(load \"uppercase\")");
    assert_eq!(to_text(&s.lisp_var("CASE-TEST-LOADED"), true), "1", "(load \"uppercase\") reads UpperCase.lsp");

    // An exact name still wins when the folder also holds a spelling that differs only by case.
    // Where the folder ignores case (Windows and macOS by default) the two names are one file, so
    // there is nothing to choose between.
    std::fs::write(dir.join("case-probe"), "").unwrap();
    if !dir.join("CASE-PROBE").exists() {
        std::fs::write(dir.join("variant.lsp"), "(setq picked 1)").unwrap();
        std::fs::write(dir.join("Variant.lsp"), "(setq picked 2)").unwrap();
        let _ = ok(&mut s, "(load \"variant\")");
        assert_eq!(to_text(&s.lisp_var("PICKED"), true), "1", "the exact name wins");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A support file may be a link: it counts as the file it leads to.
#[cfg(unix)]
#[test]
fn load_finds_a_linked_support_file_named_in_another_case() {
    let dir = std::env::temp_dir().join(format!("cadcraft-lisp-case-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("kept")).unwrap();
    std::fs::write(dir.join("kept/real.lsp"), "(setq linked-loaded 1)").unwrap();
    // The target is read from the link's own folder, so it holds even where `dir` is relative.
    std::os::unix::fs::symlink("kept/real.lsp", dir.join("Linked.lsp")).unwrap();

    let mut s = session();
    s.set_lisp_support_dir(Some(dir.clone()));
    let _ = ok(&mut s, "(load \"linked\")");
    assert_eq!(to_text(&s.lisp_var("LINKED-LOADED"), true), "1", "(load \"linked\") reads through Linked.lsp");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_files_load_from_the_support_folder() {
    let dir = std::env::temp_dir().join(format!("cadcraft-lisp-startup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("acad.lsp"), "(defun c:fromacad () (princ \"acad\") (princ))").unwrap();
    std::fs::write(
        dir.join("acaddoc.lsp"),
        "(setq docvar 1) (autoload \"lazy\" '(\"LAZY\")) (defun S::STARTUP () (setq started (1+ (if started started 0))))",
    )
    .unwrap();
    std::fs::write(dir.join("lazy.lsp"), "(defun c:lazy () (setq lazy-ran 1) (princ \"lazy ran\") (princ))").unwrap();
    // A drawing's own folder is never read: an acaddoc.lsp next to it must not run.
    let drawings = dir.join("drawings");
    std::fs::create_dir_all(&drawings).unwrap();
    std::fs::write(drawings.join("acaddoc.lsp"), "(setq evil 1)").unwrap();

    let mut s = session();
    s.set_lisp_support_dir(Some(dir.clone()));
    s.lisp_tick();
    let v = |s: &Session, n: &str| to_text(&s.lisp_var(n), true);
    assert_eq!(v(&s, "DOCVAR"), "1");
    assert_eq!(v(&s, "STARTED"), "1", "S::STARTUP ran once");
    assert!(matches!(s.lisp_var("C:FROMACAD"), Value::Func(_)));
    s.lisp_tick();
    assert_eq!(v(&s, "STARTED"), "1", "a drawing gets its startup files once");
    // autoload: the command loads its file on first use.
    s.cmdline("LAZY").unwrap();
    assert_eq!(v(&s, "LAZY-RAN"), "1");
    assert_eq!(s.log.last().map(String::as_str), Some("lazy ran"));

    // A new drawing: acaddoc.lsp again, acad.lsp only once per session...
    s.new_drawing(false);
    s.lisp_tick();
    assert_eq!(v(&s, "DOCVAR"), "1");
    assert!(s.lisp_var("C:FROMACAD").is_nil());
    // ...unless ACADLSPASDOC is on.
    crate::sysvars::set(&mut s, "ACADLSPASDOC", &serde_json::json!(1)).unwrap();
    s.new_drawing(false);
    s.lisp_tick();
    assert!(matches!(s.lisp_var("C:FROMACAD"), Value::Func(_)));

    // A drawing opened from a folder with its own acaddoc.lsp: only the support folder's runs.
    let path = drawings.join("plan.dxf").to_string_lossy().into_owned();
    s.open_drawing(cadcraft_doc::Drawing::new_metric(), "plan.dxf", Some(path));
    s.lisp_tick();
    assert_eq!(v(&s, "DOCVAR"), "1");
    assert!(s.lisp_var("EVIL").is_nil());

    // No support folder: nothing loads.
    let mut s = session();
    s.lisp_tick();
    assert!(s.lisp_var("DOCVAR").is_nil());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deeply_nested_lists_drop_without_overflowing_the_stack() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    // Nested in the car a million deep: dropping it must not recurse.
    let mut v = Value::Nil;
    for _ in 0..1_000_000 {
        v = Value::list(vec![v]);
    }
    drop(v);
    // Functions nested in function bodies too.
    let mut f = Value::Nil;
    for _ in 0..200_000 {
        f = Value::Func(std::sync::Arc::new(super::value::Func { name: None, params: Vec::new(), locals: Vec::new(), body: Value::list(vec![f]) }));
    }
    drop(f);
    // The same built by a routine and dropped when the variable is cleared.
    let mut s = session();
    assert_eq!(ok(&mut s, "(setq x nil) (repeat 100000 (setq x (list x))) (setq x nil) 1"), "1");
}

#[test]
fn too_many_list_cells_stop_the_routine() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    s.lisp.limits.cells = 50_000;
    let e = eval(&mut s, "(setq l nil) (repeat 2000000 (setq l (cons 1 l)))").unwrap_err();
    assert!(e.contains("too many list cells"), "{e}");
    // The variable still holds what was made, but the drawing's LISP stays usable.
    assert_eq!(ok(&mut s, "(setq l nil) (+ 1 2)"), "3");
    // A doubling list is stopped as well.
    let e = eval(&mut s, "(setq l '(1)) (repeat 100 (setq l (append l l)))").unwrap_err();
    assert!(e.contains("too many list cells"), "{e}");
    assert_eq!(ok(&mut s, "(setq l nil) (length '(1 2 3))"), "3");
}

#[test]
fn strings_are_capped() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    // A string doubled until it would not fit in memory.
    let e = eval(&mut s, "(setq s \"x\") (repeat 100 (setq s (strcat s s)))").unwrap_err();
    assert!(e.contains("string longer than"), "{e}");
    // Printing a list that shares its parts (exponentially long text) is cut.
    let t = ok(&mut s, "(setq x '(1 2)) (repeat 40 (setq x (list x x))) (strlen (vl-prin1-to-string x))");
    assert!(t.parse::<usize>().unwrap() <= super::value::MAX_STRING + 64, "{t}");
    ok(&mut s, "(setq x nil s nil)");
    // Many strings, each short, add up to the run's budget.
    s.lisp.limits.string_bytes = 1_000_000;
    let e = eval(&mut s, "(setq a \"0123456789\") (repeat 20000 (setq b (strcat a a a a a a a a a a)))").unwrap_err();
    assert!(e.contains("too much text"), "{e}");
    let e = eval(&mut s, "(repeat 200000 (princ \"0123456789\"))").unwrap_err();
    assert!(e.contains("too much text"), "{e}");
    // READ makes new strings inside the list it returns: they count, though the result is a list.
    let e = eval(&mut s, "(setq a \"(\\\"0123456789\\\")\") (repeat 100000 (setq b (read a)))").unwrap_err();
    assert!(e.contains("too much text"), "{e}");
    // The budget is per run: the next one starts afresh.
    assert_eq!(ok(&mut s, "(strcat \"a\" \"b\")"), "\"ab\"");
}

/// A built-in given to `vl-every`, `vl-sort` and the like is called inside the routine's step, and
/// the strings it makes count against the run's text budget as when the routine calls it itself.
#[test]
fn a_built_in_callbacks_strings_count_against_the_budget() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    s.lisp.limits.string_bytes = 1_000_000;
    let setup = "(setq a \"0123456789\") (repeat 3 (setq a (strcat a a a a))) (setq l nil) (repeat 2000 (setq l (cons a l))) (strlen a)";
    assert_eq!(ok(&mut s, setup), "640");
    // 2,000 copies of 640 bytes: more than the budget, though each call stays far under it.
    let e = eval(&mut s, "(vl-every 'strcat l)").unwrap_err();
    assert!(e.contains("too much text"), "{e}");
    let e = eval(&mut s, "(vl-sort l 'strcat)").unwrap_err();
    assert!(e.contains("too much text"), "{e}");
    // Under the budget it gives its value.
    assert_eq!(ok(&mut s, "(vl-every 'strcat (list a a))"), "T");
    ok(&mut s, "(setq l nil)");
}

/// A string a callback makes and `vl-some` returns is counted once, when the callback makes it,
/// as when the routine makes it itself: 640 bytes fit a budget of 640 and not one of 639.
#[test]
fn a_string_vl_some_returns_is_charged_once() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    let setup = "(setq a \"0123456789\") (repeat 3 (setq a (strcat a a a a))) (strlen a)";
    assert_eq!(ok(&mut s, setup), "640");
    for expr in ["(strlen (strcat a))", "(strlen (vl-some 'strcat (list a)))", "(strlen (vl-some '(lambda (x) (strcat x)) (list a)))"] {
        s.lisp.limits.string_bytes = 640;
        assert_eq!(ok(&mut s, expr), "640", "{expr}");
        s.lisp.limits.string_bytes = 639;
        let e = eval(&mut s, expr).unwrap_err();
        assert!(e.contains("too much text"), "{expr}: {e}");
    }
}

#[test]
fn a_panic_inside_a_routine_ends_it_with_an_error() {
    let mut s = session();
    let n = |s: &Session| s.doc().unwrap().model.handles().len();
    let before = n(&s);
    let e = eval(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0))) (cadcraft-test-panic)").unwrap_err();
    assert!(e.contains("internal error"), "{e}");
    assert_eq!(n(&s), before, "the drawing is put back");
    assert_eq!(ok(&mut s, "(+ 1 2)"), "3");

    // A routine carried on by the per-frame tick.
    let r = s.lisp_eval("(repeat 500000 (setq i 1)) (cadcraft-test-panic)", false, false, Vec::new()).unwrap();
    assert!(r.is_none(), "the routine gave the interface a frame");
    assert!(s.lisp_busy());
    for _ in 0..100 {
        if !s.lisp_busy() {
            break;
        }
        s.lisp_tick();
    }
    assert!(!s.lisp_running());
    assert!(s.log.iter().any(|l| l.contains("internal error")), "{:?}", s.log);
    assert_eq!(ok(&mut s, "(+ 1 2)"), "3");
}

/// The handle (group 5, a DIMSTYLE's 105) of the `kind` record named `name` (group 2, or 1 for a
/// LAYOUT; any for "") in DXF text.
fn dxf_handle(dxf: &str, kind: &str, name: &str) -> String {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| Some((*c.first()?, *c.get(1)?))).collect();
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i] == ("0", kind) {
            let rec: Vec<(&str, &str)> = pairs[i + 1..].iter().take_while(|p| p.0 != "0").copied().collect();
            let named = name.is_empty() || rec.iter().any(|p| (p.0 == "2" || (kind == "LAYOUT" && p.0 == "1")) && p.1 == name);
            if named {
                return rec.iter().find(|p| p.0 == "5" || p.0 == "105").unwrap().1.to_string();
            }
        }
        i += 1;
    }
    panic!("no {kind} {name}")
}

#[test]
fn namedobjdict_and_dictsearch_reach_the_layouts() {
    let mut s = session();
    assert!(ok(&mut s, "(namedobjdict)").starts_with("<Entity name: "));
    assert_eq!(ok(&mut s, "(eq (namedobjdict) (namedobjdict))"), "T");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (namedobjdict))))"), "\"DICTIONARY\"");
    // Keys in any case; the entry's own list, owned by the dictionary it is in.
    ok(&mut s, "(setq layouts (dictsearch (namedobjdict) \"acad_layout\"))");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 layouts))"), "\"DICTIONARY\"");
    assert_eq!(ok(&mut s, "(eq (cdr (assoc 330 layouts)) (namedobjdict))"), "T");
    ok(&mut s, "(setq l1 (dictsearch (cdr (assoc -1 layouts)) \"Layout1\"))");
    assert_eq!(ok(&mut s, "(list (cdr (assoc 0 l1)) (cdr (assoc 1 (member '(100 . \"AcDbLayout\") l1))))"), "(\"LAYOUT\" \"Layout1\")");
    // The plot settings are there to read; the layout's block record is an entity name.
    assert_eq!(ok(&mut s, "(cdr (assoc 2 l1))"), "\"none_device\"");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (cdr (assoc 330 (reverse l1))))))"), "\"BLOCK_RECORD\"");
    // The name in group 5 leads back to the object.
    assert_eq!(ok(&mut s, "(eq (handent (cdr (assoc 5 l1))) (cdr (assoc -1 l1)))"), "T");
    assert_eq!(ok(&mut s, "(dictsearch (namedobjdict) \"NO_SUCH_KEY\")"), "nil");
    // A layer is not a dictionary: nothing to search.
    assert_eq!(ok(&mut s, "(dictsearch (tblobjname \"LAYER\" \"0\") \"ACAD_LAYOUT\")"), "nil");
    assert!(eval(&mut s, "(dictsearch \"ACAD_LAYOUT\" \"x\")").unwrap_err().contains("lentityp"));
    assert!(eval(&mut s, "(namedobjdict 1)").is_err());
}

#[test]
fn dictnext_walks_a_dictionary() {
    let mut s = session();
    ok(&mut s, "(setq d (cdr (assoc -1 (dictsearch (namedobjdict) \"ACAD_LAYOUT\"))))");
    let names = "(progn (setq out nil e (dictnext d T)) (while e (setq out (cons (cdr (assoc 1 (member '(100 . \"AcDbLayout\") e))) out) e (dictnext d))) (reverse out))";
    assert_eq!(ok(&mut s, names), "(\"Model\" \"Layout1\" \"Layout2\")");
    // Past the end it stays nil until rewound.
    assert_eq!(ok(&mut s, "(dictnext d)"), "nil");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (dictnext d T)))"), "\"LAYOUT\"");
    // dictsearch with setnext: dictnext goes on after the entry found.
    ok(&mut s, "(dictsearch d \"Model\" T)");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (member '(100 . \"AcDbLayout\") (dictnext d))))"), "\"Layout1\"");
}

#[test]
fn tblobjname_names_table_records() {
    let mut s = session();
    ok(&mut s, "(setq l (tblobjname \"layer\" \"0\"))");
    assert_eq!(ok(&mut s, "(list (cdr (assoc 0 (entget l))) (cdr (assoc 2 (entget l))))"), "(\"LAYER\" \"0\")");
    // Its owner is the LAYER table.
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (entget (cdr (assoc 330 (entget l))))))"), "\"LAYER\"");
    // The BLOCK table gives the block's BLOCK entity.
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (tblobjname \"BLOCK\" \"*Model_Space\"))))"), "\"BLOCK\"");
    assert_eq!(ok(&mut s, "(tblobjname \"LAYER\" \"NO_SUCH_LAYER\")"), "nil");
    // Names outside ASCII: found in the case they have, ASCII letters in any case.
    s.execute("layer.new", &serde_json::json!({"name": "ébauche"})).unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (entget (tblobjname \"LAYER\" \"éBAUCHE\"))))"), "\"ébauche\"");
    assert_eq!(ok(&mut s, "(tblobjname \"NO_SUCH_TABLE\" \"0\")"), "nil");
    // A DIMSTYLE has its handle in group 105.
    ok(&mut s, "(setq ds (tblobjname \"DIMSTYLE\" (cdr (assoc 2 (tblnext \"DIMSTYLE\" T)))))");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget ds)))"), "\"DIMSTYLE\"");
    assert_eq!(ok(&mut s, "(eq ds (handent (cdr (assoc 105 (entget ds)))))"), "T");
    assert!(eval(&mut s, "(tblobjname \"LAYER\")").is_err());
    // The name holds while the drawing changes.
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 10.0 0.0 0.0)))");
    assert_eq!(ok(&mut s, "(eq l (tblobjname \"LAYER\" \"0\"))"), "T");
    assert_eq!(ok(&mut s, "(eq l (handent (cdr (assoc 5 (entget l)))))"), "T");
}

/// #1661: the handles of a layer and a layout in a file lead to them once the file is open.
#[test]
fn handent_names_a_files_layer_and_layout() {
    let mut s = session();
    ok(&mut s, "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 10.0 0.0 0.0)))");
    let bytes = cadcraft_io::write(s.doc().unwrap(), "h.dxf").unwrap();
    let dxf = String::from_utf8(bytes.clone()).unwrap();
    let (layer, layout) = (dxf_handle(&dxf, "LAYER", "0"), dxf_handle(&dxf, "LAYOUT", "Layout1"));
    let line = dxf_handle(&dxf, "LINE", "");
    let dimstyle = dxf_handle(&dxf, "DIMSTYLE", "Standard");
    let mut s = session();
    s.open_drawing(cadcraft_io::read(&bytes, "h.dxf").unwrap(), "h.dxf", None);
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 0 (entget (handent \"{line}\"))))")), "\"LINE\"");
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 2 (entget (handent \"{layer}\"))))")), "\"0\"");
    assert_eq!(ok(&mut s, &format!("(eq (handent \"{layer}\") (tblobjname \"LAYER\" \"0\"))")), "T");
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 0 (entget (handent \"{layout}\"))))")), "\"LAYOUT\"");
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 5 (entget (handent \"{layout}\"))))")), format!("\"{layout}\""));
    // A DIMSTYLE's handle is in group 105, in the file and in its list.
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 0 (entget (handent \"{dimstyle}\"))))")), "\"DIMSTYLE\"");
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 105 (entget (handent \"{dimstyle}\"))))")), format!("\"{dimstyle}\""));
    assert_eq!(ok(&mut s, &format!("(eq (handent \"{dimstyle}\") (tblobjname \"DIMSTYLE\" \"Standard\"))")), "T");
    assert_eq!(ok(&mut s, "(handent \"FFFFF\")"), "nil");
    assert_eq!(ok(&mut s, "(handent \"not hex\")"), "nil");
}

/// A drawing with a dictionary two levels below the named object dictionary (kept from its file):
/// NOD › MY_DICT › INNER › LEAF (an XRECORD).
fn nested_dictionary_file() -> Vec<u8> {
    let s = session();
    let bytes = cadcraft_io::write(s.doc().unwrap(), "n.dxf").unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let mut pairs: Vec<(String, String)> = lines.chunks(2).map(|c| (c[0].trim().to_string(), c[1].to_string())).collect();
    let objects = pairs.iter().position(|p| p.0 == "2" && p.1 == "OBJECTS").unwrap();
    let nod = objects + pairs[objects..].iter().position(|p| p.0 == "0" && p.1 == "DICTIONARY").unwrap();
    let nod_handle = pairs[nod + 1].1.clone();
    let after = nod + pairs[nod..].iter().position(|p| p.0 == "281").unwrap() + 1;
    pairs.splice(after..after, [("3".into(), "MY_DICT".into()), ("350".into(), "AAA1".into())]);
    let end = objects + pairs[objects..].iter().position(|p| p.0 == "0" && p.1 == "ENDSEC").unwrap();
    let p = |c: &str, v: &str| (c.to_string(), v.to_string());
    let added = vec![
        p("0", "DICTIONARY"),
        p("5", "AAA1"),
        p("330", &nod_handle),
        p("100", "AcDbDictionary"),
        p("281", "1"),
        p("3", "INNER"),
        p("350", "AAA2"),
        p("0", "DICTIONARY"),
        p("5", "AAA2"),
        p("330", "AAA1"),
        p("100", "AcDbDictionary"),
        p("281", "1"),
        p("3", "LEAF"),
        p("350", "AAA3"),
        p("0", "XRECORD"),
        p("5", "AAA3"),
        p("330", "AAA2"),
        p("100", "AcDbXrecord"),
        p("280", "1"),
        p("1", "hello"),
    ];
    pairs.splice(end..end, added);
    pairs.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect::<String>().into_bytes()
}

/// An object found below a dictionary entry has no role: once the drawing changes, its old name
/// finds nothing rather than whatever now has its written handle.
#[test]
fn a_deeper_objects_name_lapses_when_the_drawing_changes() {
    let mut s = session();
    s.open_drawing(cadcraft_io::read(&nested_dictionary_file(), "n.dxf").unwrap(), "n.dxf", None);
    ok(&mut s, "(setq inner (cdr (assoc -1 (dictsearch (cdr (assoc -1 (dictsearch (namedobjdict) \"MY_DICT\"))) \"INNER\"))))");
    ok(&mut s, "(setq leaf (cdr (assoc -1 (dictsearch inner \"LEAF\"))))");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget leaf)))"), "\"hello\"");
    // Unchanged drawing: the same name.
    assert_eq!(ok(&mut s, "(eq leaf (cdr (assoc -1 (dictsearch inner \"LEAF\"))))"), "T");
    s.execute("layer.new", &serde_json::json!({"name": "Walls"})).unwrap();
    assert_eq!(ok(&mut s, "(entget leaf)"), "nil");
    // Looked up again, it is there (under a new name); the entry with a role kept its name.
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (dictsearch inner \"LEAF\")))"), "\"hello\"");
}

// ---------------- entities of block definitions (#1700) ----------------

/// A drawing with one linear dimension measuring 100 whose `*D1` block, as stored in the file,
/// says 99.5 (a stale block: the defpoints moved, the block wasn't rebuilt).
fn stale_dimension() -> Session {
    let mut s = session();
    s.execute("dimlinear", &serde_json::json!({"p1": [0, 0], "p2": [100, 0], "at": [50, -20], "rotation": 0})).unwrap();
    let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
    // The *D1 block's MTEXT says 100 (100.0000 here); make the file say 99.5.
    let lines: Vec<&str> = dxf.lines().collect();
    let (mut kind, mut block, mut out, mut changed) = (String::new(), String::new(), Vec::new(), 0);
    for (i, l) in lines.iter().enumerate() {
        let code = if i % 2 == 0 { l.trim() } else { "" };
        let value = lines.get(i + 1).map(|v| v.trim()).unwrap_or("");
        if code == "0" {
            kind = value.to_string();
        }
        if code == "2" && kind == "BLOCK" {
            block = value.to_string();
        }
        if i % 2 == 1 && kind == "MTEXT" && block == "*D1" && lines.get(i - 1).map(|c| c.trim()) == Some("1") && l.trim().starts_with("100") {
            out.push("99.5".to_string());
            changed += 1;
            continue;
        }
        out.push(l.to_string());
    }
    assert_eq!(changed, 1, "the fixture found the *D1 text");
    let mut s = session();
    s.open_drawing(cadcraft_io::read_dxf(out.join("\n").as_bytes()).unwrap(), "stale", None);
    s
}

/// The issue's use: a routine reads the text a dimension's block stores and compares it with the
/// measurement, so it finds the stale block.
#[test]
fn a_routine_reads_the_text_a_dimension_block_stores() {
    let mut s = stale_dimension();
    let code = r#"(progn
      (defun dtext (dim / e txt)
        (setq e (cdr (assoc -2 (tblsearch "BLOCK" (cdr (assoc 2 (entget dim)))))))
        (while e
          (if (= (cdr (assoc 0 (entget e))) "MTEXT") (setq txt (cdr (assoc 1 (entget e)))))
          (setq e (entnext e)))
        txt)
      (setq dim (entlast))
      (list (dtext dim) (cdr (assoc 42 (entget dim)))))"#;
    assert_eq!(ok(&mut s, code), "(\"99.5\" 100.0)");
}

/// tblsearch names a block's first entity (-2); entnext walks the definition in order and ends
/// with nil; entget lists each one (without a layout); handent finds them by handle.
#[test]
fn entnext_and_entget_walk_a_block_definition() {
    let mut s = session();
    let l = s.execute("line", &serde_json::json!({"points": [[0, 0], [10, 0]]})).unwrap()["handles"][0].as_str().unwrap().to_string();
    let c = s.execute("circle", &serde_json::json!({"center": [5, 5], "radius": 2})).unwrap()["handle"].as_str().unwrap().to_string();
    s.execute("block", &serde_json::json!({"name": "B", "base": [0, 0], "handles": [l, c], "keep": "delete"})).unwrap();
    s.execute("line", &serde_json::json!({"points": [[50, 0], [60, 0]]})).unwrap();
    let walk = r#"(progn (setq e (cdr (assoc -2 (tblsearch "BLOCK" "B"))) types nil)
      (while e (setq types (cons (cdr (assoc 0 (entget e))) types) e (entnext e)))
      (reverse types))"#;
    assert_eq!(ok(&mut s, walk), "(\"LINE\" \"CIRCLE\")", "the block's own entities, not the drawing's");
    let first = "(cdr (assoc -2 (tblsearch \"BLOCK\" \"B\")))";
    assert_eq!(ok(&mut s, &format!("(assoc 410 (entget {first}))")), "nil", "no layout");
    assert_eq!(ok(&mut s, &format!("(equal (handent (cdr (assoc 5 (entget {first})))) {first})")), "T");
    // The drawing's own entities walk as before.
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (entnext))))"), "\"LINE\"");
    assert_eq!(ok(&mut s, "(entnext (entlast))"), "nil");
    // Editing a block's entity through entmod or entdel isn't offered: nil, nothing changes.
    assert_eq!(ok(&mut s, &format!("(entdel {first})")), "nil");
    assert_eq!(ok(&mut s, &format!("(entmod (entget {first}))")), "nil");
    assert_eq!(s.doc().unwrap().block("B").unwrap().entities.len(), 2);
}

#[test]
fn an_empty_block_has_no_first_entity() {
    let mut s = session();
    s.doc_mut().unwrap().blocks.insert("EMPTY".into(), std::sync::Arc::new(cadcraft_doc::Block::new("EMPTY")));
    assert_eq!(ok(&mut s, "(assoc -2 (tblsearch \"BLOCK\" \"EMPTY\"))"), "nil");
}

#[test]
fn close_reports_a_failed_write_and_keeps_the_stream() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-lisp-close-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.to_string_lossy().replace('\\', "/");
    // A directory cannot be opened for writing, so the buffered output cannot be saved.
    ok(&mut s, &format!("(setq f (open \"{path}\" \"w\"))"));
    ok(&mut s, "(write-line \"data\" f)");
    let err = eval(&mut s, "(close f)").unwrap_err();
    assert!(err.contains("cannot write file"), "{err}");
    // The stream is still open, so closing it again reports the same failure instead of "bad argument".
    let err = eval(&mut s, "(close f)").unwrap_err();
    assert!(err.contains("cannot write file"), "{err}");
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn angtof_reads_the_string_in_the_given_units() {
    let mut s = Session::new();
    assert_eq!(ok(&mut s, "(angtof \"1.5\" 3)"), "1.5");
    assert_eq!(ok(&mut s, "(angtof \"180\" 0)"), "3.14159");
    assert_eq!(ok(&mut s, "(angtof \"180\" 7)"), "nil");
    assert_eq!(ok(&mut s, "(angtof \"180\" \"x\")"), "nil");
}

/// #1920: the value of an expression typed at a prompt is the answer, not another expression.
/// `(setq q "!q")` returned `"!q"`, which was evaluated again as `!q`, forever, until the stack
/// overflowed and the process aborted (no `catch_unwind` catches that).
#[test]
fn a_lisp_value_at_a_prompt_is_not_evaluated_again() {
    let mut s = session();
    s.cmdline("circle (setq q \"!q\")").unwrap();
    assert_eq!(ok(&mut s, "q"), "\"!q\"");
    // "!q" is no centre point, so CIRCLE still asks for one; the session carries on.
    assert!(s.running.is_some());
    s.cancel();
    // A value that is itself an expression stays text too: `(+ 1 2)` is not evaluated to 3.
    s.cmdline("circle 0,0 (setq r \"(+ 1 2)\")").unwrap();
    assert!(s.running.is_some(), "\"(+ 1 2)\" is no radius");
    s.cancel();
    // Values that answer the prompt still do.
    s.cmdline("(setq r \"4\")").unwrap();
    s.cmdline("circle 0,0 !r").unwrap();
    let r = s.doc().unwrap().model.iter().find_map(|e| match &e.kind {
        cadcraft_doc::EntityKind::Circle(c) => Some(c.radius),
        _ => None,
    });
    assert_eq!(r, Some(4.0));
}

/// #1926: an expression typed at a command's prompt runs to the end before the prompt takes its
/// value, so the interface waits for it: it gets a far smaller allowance than a programmatic run,
/// and the callbacks it runs share that allowance instead of each taking a callback's own.
#[test]
fn an_expression_at_a_prompt_has_a_short_allowance() {
    let mut s = session();
    let circles = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Circle(_))).count();
    let last_error = |s: &Session, from: usize| s.log.get(from..).and_then(|l| l.iter().rev().find(|l| l.starts_with("; error:")).cloned());
    let endless = "(while (< i 2000000000) (setq i (1+ i)))";
    s.cmdline(&format!("circle 0,0 (progn (setq i 0) {endless} 5)")).unwrap();
    let typed: i64 = ok(&mut s, "i").parse().unwrap();
    let stopped = last_error(&s, 0);
    assert!(typed > 0 && stopped.is_some(), "the loop ran and was stopped");
    assert_eq!(circles(&s), 0, "the stopped expression gave no radius");
    assert!(s.running.is_none(), "CIRCLE ends with the failed expression");
    // The same loop run programmatically goes on to twice as far.
    let further = format!("(setq i 0) (while (< i {}) (setq i (1+ i))) i", typed * 2);
    assert_eq!(ok(&mut s, &further), (typed * 2).to_string());
    // Half the loop, then a comparator's endless loop: the comparator gets what the expression
    // has left, not a callback's own allowance, and the expression stops as the loop alone did.
    let half = format!("(while (< i {}) (setq i (1+ i)))", typed / 2);
    let from = s.log.len();
    s.cmdline(&format!("circle 0,0 (progn (setq i 0) {half} (vl-sort '(1 2) '(lambda (a b) {endless} (< a b))) 5)")).unwrap();
    let with_callback: i64 = ok(&mut s, "i").parse().unwrap();
    assert!(with_callback > typed / 2 && with_callback < typed * 5 / 4, "{with_callback} against {typed}");
    assert_eq!(last_error(&s, from), stopped);
    assert_eq!(circles(&s), 0);
}

/// #3635: a script's next input goes to a routine an earlier input started only once that routine
/// has run on to its end or to the input it waits for: where there is no window, nothing else
/// carries on a routine that gave the interface a frame. Each loop here takes more than a slice.
#[test]
fn a_script_runs_a_long_routine_on_before_its_next_input() {
    let mut s = session();
    let circles = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Circle(_))).count();
    let n = super::SLICE;
    // CIRCLE's radius (a `pause`) and the `getint` answer come on the next lines, after a loop
    // each; the last line's routine runs on before the script returns.
    let script = format!(
        "(progn (repeat {n} (setq x 1)) (command \"circle\" \"0,0\" pause) (setq k (getint \"Count: \")) (repeat {n} (setq x 2)))\n\
         5\n\
         42\n\
         (setq after (list x k))\n\
         (progn (repeat {n} (setq x 3)) (setq last x))\n"
    );
    s.script(&script).unwrap();
    assert!(!s.lisp_running(), "{:?}", s.log);
    assert_eq!(circles(&s), 1, "{:?}", s.log);
    assert_eq!(ok(&mut s, "after"), "(2 42)");
    assert_eq!(ok(&mut s, "last"), "3");
}

/// #3635: a routine a script runs on gets no frames, so nothing can stop it by hand: an endless
/// one is stopped with an error once it has taken the steps it may, an endless `*error*` handler
/// in turn, and the script goes on.
#[test]
fn a_script_stops_an_endless_routine() {
    let mut s = session();
    let slice = super::SLICE;
    // How far an endless count gets with a cap of `cap` steps; the line after it still runs.
    let count = |s: &mut Session, cap: u64| {
        s.lisp.limits.frameless_steps = cap;
        s.script("(setq i 0)\n(while T (setq i (1+ i)))\n(setq after i)\n").unwrap();
        assert!(!s.lisp_running(), "{:?}", s.log);
        ok(s, "after").parse::<i64>().unwrap()
    };
    // Stopped after its first slice, and after five: about five times as far, not unbounded.
    let first = count(&mut s, 0);
    let five = count(&mut s, 4 * slice);
    assert!(first > 0 && five > 3 * first && five < 7 * first, "{first} {five}");
    assert!(s.log.iter().any(|l| l.starts_with("; error: routine stopped after")), "{:?}", s.log);
    s.script("(defun *error* (msg) (setq caught msg) (while T))\n(while T)\n").unwrap();
    assert!(!s.lisp_running(), "the routine and its handler were stopped: {:?}", s.log);
    assert!(ok(&mut s, "caught").contains("routine stopped after"));
}

/// #3634: a routine a script runs on that is stuck in a callback (`vl-sort`'s comparator) is
/// stopped the same way, at the steps it may take, since the callback's steps are the routine's;
/// the script goes on.
#[test]
fn a_script_stops_a_routine_stuck_in_a_callback() {
    let mut s = session();
    s.lisp.limits.frameless_steps = 4 * super::SLICE;
    let lines = "(setq i 0)\n(vl-sort '(1 2) '(lambda (a b) (while T (setq i (1+ i)))))\n(setq after i)\n";
    s.script(lines).unwrap();
    assert!(!s.lisp_running(), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.starts_with("; error: routine stopped after")), "{:?}", s.log);
    assert!(ok(&mut s, "after").parse::<i64>().unwrap() > 0, "the comparator ran, then the next line");
}

/// #1933: a whole number past 32 bits is a real, as the reader and `fix` make one, not a wrapped
/// or clamped integer: `atoi` gives the number its digits read as, `gcd` the true divisor.
#[test]
fn atoi_and_gcd_past_32_bits_give_reals() {
    let mut s = session();
    for digits in ["2147483648", "-2147483649", "99999999999", "99999999999999999999"] {
        assert_eq!(ok(&mut s, &format!("(= (atoi \"{digits}\") (read \"{digits}\"))")), "T", "{digits}");
    }
    // Past every real too: the largest, as `atof` reads it.
    let huge = "9".repeat(400);
    assert_eq!(ok(&mut s, &format!("(= (atoi \"{huge}\") (atof \"{huge}\"))")), "T");
    // Within the range, integers as before.
    assert_eq!(ok(&mut s, "(list (atoi \" -2147483648x\") (atoi \"+2147483647\") (atoi \"-\"))"), "(-2147483648 2147483647 0)");
    let past = "(abs (float -2147483648))";
    assert_eq!(ok(&mut s, &format!("(= (gcd -2147483648 0) (gcd 0 -2147483648) (gcd -2147483648 -2147483648) {past})")), "T");
    assert_eq!(ok(&mut s, "(list (gcd -2147483648 6) (gcd 2147483647 0))"), "(2 2147483647)");
}

#[test]
fn atof_out_of_range_exponent_reads_whole_token() {
    let mut s = Session::new();
    // Overflow must not fall back to a shorter prefix such as "1e40".
    assert_eq!(ok(&mut s, "(> (atof \"1e400\") 1e300)"), "T");
    assert_eq!(ok(&mut s, "(< (atof \"-1e400\") -1e300)"), "T");
    assert_eq!(ok(&mut s, "(= (atof \"1e-400\") 0.0)"), "T");
}

/// #3002: routines that update menus or the status line called `menucmd` and `grtext`, which were
/// undefined, so the routine stopped with "no function definition". Headless they show nothing but
/// return as AutoLISP does: `grtext` its text, `menucmd` nil (or the text of a plain `M=` string).
#[test]
fn menucmd_and_grtext_are_defined() {
    let mut s = session();
    assert_eq!(ok(&mut s, "(list (type menucmd) (type grtext))"), "(SUBR SUBR)");
    assert_eq!(ok(&mut s, "(grtext -1 \"Working...\")"), "\"Working...\"");
    assert_eq!(ok(&mut s, "(grtext -2 \"x\" 1)"), "\"x\"");
    assert_eq!(ok(&mut s, "(grtext)"), "nil");
    assert_eq!(eval(&mut s, "(grtext -1)"), Err("too few arguments".into()));
    assert_eq!(eval(&mut s, "(grtext \"a\" \"b\")"), Err("bad argument type: fixnump: \"a\"".into()));
    assert_eq!(eval(&mut s, "(grtext -1 2)"), Err("bad argument type: stringp: 2".into()));
    assert_eq!(ok(&mut s, "(menucmd \"P1=*\")"), "nil");
    assert_eq!(ok(&mut s, "(menucmd \"M=plain\")"), "\"plain\"");
    assert_eq!(ok(&mut s, "(menucmd \"m=\")"), "\"\"");
    assert_eq!(eval(&mut s, "(menucmd 1)"), Err("bad argument type: stringp: 1".into()));
    assert_eq!(eval(&mut s, "(menucmd)"), Err("too few arguments".into()));
}

/// What `(menucmd "M=...")` gives for `expr`.
fn macro_value(s: &mut Session, expr: &str) -> String {
    let quoted = expr.replace('\\', "\\\\").replace('"', "\\\"");
    let shown = ok(s, &format!("(menucmd \"M={quoted}\")"));
    shown[1..shown.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
}

/// #3002: the values and the examples of Autodesk's guide.
#[test]
fn menucmd_evaluates_macro_expressions() {
    let mut s = session();
    ok(
        &mut s,
        "(progn (setvar \"USERS1\" \"PART12\") (setvar \"USERR1\" 2.5) (setenv \"CADCRAFT_TEST_3002\" \"set\") (setenv \" CADCRAFT_TEST_3002 \" \"blanks\"))",
    );
    let cases = [
        ("Layer: $(getvar, clayer).", "Layer: 0."),
        // Quoted text is copied, not evaluated.
        ("\"$(getvar,clayer)=\"\"\"$(getvar,clayer)\"\"\"\"", "$(getvar,clayer)=\"0\""),
        ("$(+,$(getvar,userr1),10)", "12.5"),
        ("$(-,10,1,2) $(*,2,3,4) $(/,1,4) $(+,0.1,0.2)", "7 24 0.25 0.3"),
        ("$(=,2,2.0)$(!=,1,2)$(<,1,2)$(>,1,2)$(<=,2,2)$(>=,1,2)", "111010"),
        ("$(and,7,5,4) $(or,1,4) $(xor,7,2)", "4 5 5"),
        ("$(eq,$(getvar,users1),PART12)$(eq,a,A)", "10"),
        ("$(if,$(=,$(getvar,tilemode),1),model,paper)", "model"),
        ("$(if,0,yes)", ""),
        // The branches and items not chosen are not evaluated.
        ("$(if,1,a,$(nosuch)) $(nth,1,$(nosuch),b)", "a b"),
        ("$(index,1,\"4,5,6\") $(index,0,$(getvar,limmin))", "5 0"),
        ("$(fix,-3.7) $(strlen,abcd) $(upper,abc)", "-3 4 ABC"),
        ("$(substr,abcdef,2,3) $(substr,abcdef,5)", "bcd ef"),
        ("$(eval,\"$(+,1,2)\")", "3"),
        ("$(rtos,1.23456,2,2) $(angtos,3.14159265359,0,1)", "1.23 180.0"),
        ("$(getenv,CADCRAFT_TEST_3002)$(getenv,CADCRAFT_TEST_NONE_3002)", "set"),
        ("$(getenv,\" CADCRAFT_TEST_3002 \")", "blanks"),
        ("$(edtime,2451062.20367484,DDD\",\" DD MON YYYY - H:MMam/pm)", "Sat, 05 Sep 1998 - 4:53am"),
        ("$(edtime,2451062.70367484,DDDD D MONTH M/MO/YY HH:MM:SS.MSEC)", "Saturday 5 September 9/09/98 16:53:17.506"),
        ("$(edtime,2451062.01,HH:MM A/P)", "12:14 A"),
    ];
    for (expr, want) in cases {
        assert_eq!(macro_value(&mut s, expr), want, "{expr}");
    }
    // The clock: the DATE variable and time 0 are the same moment within one expression.
    let same = "$(eq,$(edtime,0,YYYYMODDHHMMSSMSEC),$(edtime,$(getvar,date),YYYYMODDHHMMSSMSEC))";
    assert_eq!(macro_value(&mut s, same), "1");
}

/// #3002: a mistake is marked in the text, and no expression runs away.
#[test]
fn a_wrong_macro_expression_is_marked_in_its_text() {
    let mut s = session();
    let cases = [
        ("a$(+,1", "a$?"),
        ("a\"b", "a$?"),
        ("x$(nosuch,1)y", "x$(nosuch)??y"),
        ("$(+,1,b)", "$(+,??)"),
        ("$(/,1,0)", "$(/,??)"),
        ("$(+,1,2,3,4,5,6,7,8,9,10)", "$(+,??)"),
        ("$(getvar,nosuchvar)", "$(getvar,??)"),
        ("$(nth,2,a,b)", "$(nth,??)"),
        ("$(nth)", "$(nth,??)"),
        ("$(if,1)", "$(if,??)"),
        ("$(+,1.7976931348623157e308)", "$(+,??)"),
        ("$(substr,abc,0)", "$(substr,??)"),
        ("$(edtime,1e300,D)", "$(edtime,??)"),
        ("$(edtime,-1e300,D)", "$(edtime,??)"),
        ("$(rtos,1,9)", "$(rtos,??)"),
        ("$", "$"),
        ("$()", "$()??"),
    ];
    for (expr, want) in cases {
        assert_eq!(macro_value(&mut s, expr), want, "{expr}");
    }
    // Text past the limit is not read, or is cut there when an expression made it.
    assert_eq!(macro_value(&mut s, &format!("{}$(", "a".repeat(20_000))), "$(++)");
    let half = "a".repeat(10_000);
    ok(&mut s, &format!("(setvar \"USERS2\" \"{half}\")"));
    let long = macro_value(&mut s, "$(getvar,users2)$(getvar,users2)$(");
    assert!(long.len() < 20_000 && long.ends_with("$(++)"), "{} bytes", long.len());
    // A variable that evaluates itself twice, and one that doubles its text.
    for v in ["$(eval,$(getvar,users1))$(eval,$(getvar,users1))", "é$(eval,$(getvar,users1))é"] {
        ok(&mut s, &format!("(setvar \"USERS1\" \"{v}\")"));
        assert!(macro_value(&mut s, "$(eval,$(getvar,users1))").contains("$(++)"), "{v}");
    }
}

/// #3002: an expression reads no more of the computer's environment than `(getenv)` does.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_macro_expression_held_to_folders_reads_no_process_variable() {
    let mut s = session();
    assert!(!macro_value(&mut s, "$(getenv,PATH)").is_empty());
    let dir = std::env::temp_dir();
    let roots = crate::file_access::AutomationRoots::new(Some(&dir), Some(&dir)).unwrap();
    crate::file_access::confine(roots.as_ref(), || assert_eq!(macro_value(&mut s, "$(getenv,PATH)"), ""));
}

/// #1927: with a support folder, a relative `load` name is found there, never through the
/// process working folder; an absolute path is still read as given.
#[cfg(unix)]
#[test]
fn relative_load_uses_the_support_folder_not_the_working_folder() {
    let base = std::env::temp_dir().join(format!("cadcraft-lisp-loadpath-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (support, other) = (base.join("support"), base.join("other"));
    std::fs::create_dir_all(&support).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(support.join("tools.lsp"), "(setq which \"support\")").unwrap();
    std::fs::write(other.join("tools.lsp"), "(setq which \"other\")").unwrap();
    std::fs::write(other.join("only.lsp"), "(setq only 1)").unwrap();
    // `other/…` as a path relative to the working folder.
    let cwd = std::env::current_dir().unwrap();
    let up = "../".repeat(cwd.components().count().saturating_sub(1));
    let rel = |f: &str| format!("{up}{}", other.join(f).to_string_lossy().trim_start_matches('/'));

    let mut s = session();
    s.set_lisp_support_dir(Some(support.clone()));
    assert_eq!(ok(&mut s, "(load \"tools\") which"), "\"support\"");
    let r = eval(&mut s, &format!("(load \"{}\") only", rel("only.lsp")));
    assert!(!matches!(r.as_deref(), Ok("1")), "not read through the working folder: {r:?}");
    assert_eq!(ok(&mut s, &format!("(load \"{}\") which", other.join("tools.lsp").to_string_lossy())), "\"other\"");
    let _ = std::fs::remove_dir_all(&base);
}

/// #1927 on Windows: a rooted name (`\folder\tools.lsp`, no drive) or a drive-relative one
/// (`C:tools`) is not absolute, but joined to the support folder it replaces that folder; such a
/// name is refused rather than read from outside the support folder.
#[cfg(windows)]
#[test]
fn rooted_and_drive_relative_load_names_stay_in_the_support_folder() {
    let base = std::env::temp_dir().join(format!("cadcraft-lisp-rooted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (support, other) = (base.join("support"), base.join("other"));
    std::fs::create_dir_all(&support).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let outside = other.join("only.lsp");
    std::fs::write(&outside, "(setq only 1)").unwrap();
    // The same file without its drive (`\Users\...\other\only.lsp`), escaped for a LISP string.
    let full = outside.to_string_lossy().into_owned();
    let rooted = full.get(full.find('\\').unwrap()..).unwrap().replace('\\', "\\\\");
    let drive = full.get(..2).unwrap().to_string();

    let mut s = session();
    s.set_lisp_support_dir(Some(support.clone()));
    let r = eval(&mut s, &format!("(load \"{rooted}\") only"));
    assert!(!matches!(r.as_deref(), Ok("1")), "a rooted name is not read outside the support folder: {r:?}");
    let r = eval(&mut s, &format!("(load \"{drive}only\") only"));
    assert!(!matches!(r.as_deref(), Ok("1")), "a drive-relative name is refused: {r:?}");
    std::fs::write(support.join("only.lsp"), "(setq only 2)").unwrap();
    assert_eq!(ok(&mut s, "(load \".\\\\only\") only"), "2", "a plain relative name is still read from the support folder");
    let _ = std::fs::remove_dir_all(&base);
}

/// #1930: `append` over many references to one long list is refused before it builds the
/// result, not after it has filled memory.
#[test]
fn append_checks_the_cell_cap_before_building_its_result() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    s.lisp.limits.cells = 50_000;
    let before = super::value::live_cells();
    let e =
        eval(&mut s, "(setq l nil) (repeat 10000 (setq l (cons 1 l))) (setq m nil) (repeat 1000 (setq m (cons l m))) (apply 'append m)").unwrap_err();
    assert!(e.contains("too many list cells"), "{e}");
    assert!(super::value::live_cells() < before + 50_000, "no oversized result was built");
    assert_eq!(ok(&mut s, "(setq l nil m nil) (length (append '(1) '(2 3)))"), "3");
}

// ---------------- an INSERT's ATTRIBs and SEQEND (#1660) ----------------

/// A session with block K: a circle and attributes (tag, DXF flags, default value). `entmake`
/// goes through the DXF codec, as in the app.
fn with_attributes(defs: &[(&str, i32, &str)]) -> Session {
    let mut s = session();
    let mut code =
        String::from("(entmake '((0 . \"BLOCK\") (2 . \"K\") (70 . 2) (10 0.0 0.0 0.0))) (entmake '((0 . \"CIRCLE\") (10 0.0 0.0 0.0) (40 . 3.0)))");
    for (i, (tag, flags, default)) in defs.iter().enumerate() {
        let y = 5.0 + 3.0 * i as f64;
        code += &format!(
            " (entmake '((0 . \"ATTDEF\") (10 0.0 {y:.1} 0.0) (40 . 2.5) (1 . \"{default}\") (3 . \"P{tag}\") (2 . \"{tag}\") (70 . {flags})))"
        );
    }
    code += " (entmake '((0 . \"ENDBLK\")))";
    s.cmdline(&format!("(progn {code})")).unwrap();
    s.log.clear();
    s
}

/// `s` with one reference of K at (10,10), its values `attribs`, and the reference's handle; the
/// LISP global `i` names it.
fn inserted(s: &mut Session, attribs: serde_json::Value) -> Handle {
    s.execute("insert", &json!({ "name": "K", "at": [10, 10], "attribs": attribs })).unwrap();
    let h = *s.doc().unwrap().model.handles().last().unwrap();
    ok(s, &format!("(setq i (handent \"{}\")) i", h.hex()));
    h
}

/// Every reference's attributes (tag, value) from the model, in order.
fn attribute_values(s: &Session) -> Vec<(String, String)> {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Insert(i) => Some(i.attribs.iter().map(|a| (a.tag.clone(), a.text.value.clone())).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The records from `i` in order: (type, tag, value) and the SEQEND's owner.
const WALK: &str = r#"(progn
  (setq e (entnext i) out nil)
  (while (and e (= "ATTRIB" (cdr (assoc 0 (setq ed (entget e))))))
    (setq out (append out (list (list (cdr (assoc 0 ed)) (cdr (assoc 2 ed)) (cdr (assoc 1 ed))
                                     (if (equal (cdr (assoc -2 ed)) i) T nil))))
          e (entnext e)))
  (list out (cdr (assoc 0 ed)) (equal (cdr (assoc -2 ed)) i)))"#;

#[test]
fn entnext_walks_an_inserts_attribs_then_the_seqend_then_the_next_entity() {
    let mut s = with_attributes(&[("T1", 0, "D1"), ("T2", 8, "P2"), ("T3", 0, "D3")]);
    inserted(&mut s, json!({ "T1": "A1", "T3": "A3" }));
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget i)))"), "\"INSERT\"");
    assert_eq!(ok(&mut s, "(cdr (assoc 66 (entget i)))"), "1");
    assert_eq!(ok(&mut s, WALK), "(((\"ATTRIB\" \"T1\" \"A1\" T) (\"ATTRIB\" \"T2\" \"P2\" T) (\"ATTRIB\" \"T3\" \"A3\" T)) \"SEQEND\" T)");
    // After the SEQEND the main order goes on: a line made later is next, then nil.
    s.execute("line", &json!({ "points": [[0, -10], [10, -10]] })).unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget (entnext (entnext (entnext (entnext (entnext i))))))))"), "\"LINE\"");
    assert_eq!(ok(&mut s, "(entnext (entlast))"), "nil");
    // A reference of a block without attributes is followed by the next main entity, no SEQEND.
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    s.cmdline("(progn (entmake '((0 . \"BLOCK\") (2 . \"E\") (70 . 2) (10 0.0 0.0 0.0))) (entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0))) (entmake '((0 . \"ENDBLK\"))))").unwrap();
    s.execute("insert", &json!({ "name": "E", "at": [0, 0] })).unwrap();
    let plain = *s.doc().unwrap().model.handles().last().unwrap();
    s.execute("line", &json!({ "points": [[0, -20], [10, -20]] })).unwrap();
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 0 (entget (entnext (handent \"{}\")))))", plain.hex())), "\"LINE\"");
    // The owner is group -2 in a record's list and not 330, and the reference's own list has
    // neither (as `entity_groups` keeps it).
    inserted(&mut s, json!({ "T1": "A1" }));
    assert_eq!(ok(&mut s, "(assoc 330 (entget (entnext i)))"), "nil");
    assert!(attribute_values(&s).iter().any(|(t, v)| t == "T1" && v == "A1"));
}

#[test]
fn entmod_of_an_attrib_changes_only_its_value() {
    let mut s = with_attributes(&[("T1", 0, "D1"), ("T2", 8, "P2")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i) d (entget a) seq (entnext (entnext a)))");
    // The value (group 1) is the one edit an ATTRIB's list takes.
    let r = ok(&mut s, "(entmod (subst (cons 1 \"A2\") (assoc 1 d) d))");
    assert!(r.contains("(1 . \"A2\")"), "{r}");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget a)))"), "\"A2\"");
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (entget a)))"), "\"T1\"");
    assert_eq!(attribute_values(&s), [("T1".into(), "A2".into()), ("T2".into(), "P2".into())]);
    // A list asking for anything else, and any edit of the SEQEND, is refused and changes nothing.
    for code in [
        "(entmod (subst (cons 2 \"X\") (assoc 2 d) d))",
        "(entmod (subst (cons 40 9.0) (assoc 40 d) d))",
        "(entmod (subst (cons 8 \"L\") (assoc 8 d) d))",
        "(entmod (subst (cons 0 \"SEQEND\") (assoc 0 d) d))",
        "(entmod (entget seq))",
        // Groups `list_to_groups` does not keep are still the reference's: an edit (or an added
        // group) is refused, also when the same list changes group 1.
        "(entmod (subst (cons 410 \"Layout2\") (assoc 410 d) d))",
        "(entmod (subst (cons -2 a) (assoc -2 d) d))",
        "(entmod (append d (list (cons 5 \"FF\"))))",
        "(entmod (append d (list (cons 330 a))))",
        "(entmod (append d (list (cons 360 \"FF\"))))",
        "(entmod (append d (list (cons 102 \"{X\"))))",
        "(entmod (subst (cons 1 \"A2\") (assoc 1 d) (subst (cons 410 \"Layout2\") (assoc 410 d) d)))",
        // The same items, but the outer list ends in an atom: iterating it would drop the tail
        // and accept a list `entget` never returned.
        "(progn (setq r \"X\" p (reverse d)) (while p (setq r (cons (car p) r) p (cdr p))) (entmod r))",
    ] {
        assert_eq!(ok(&mut s, code), "nil", "{code}");
    }
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget a)))"), "\"A2\"", "no refused edit changed the value");
    // `entdel` of a record, and `entdel` of the SEQEND, do nothing either.
    assert_eq!(ok(&mut s, "(progn (entdel a) (entdel seq))"), "nil");
    assert_eq!(attribute_values(&s), [("T1".into(), "A2".into()), ("T2".into(), "P2".into())]);
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget a)))"), "\"A2\"", "the name still holds: nothing changed");
    // The edit is one undo step: the value goes back with it.
    s.undo().unwrap();
    assert_eq!(attribute_values(&s), [("T1".into(), "A1".into()), ("T2".into(), "P2".into())]);
}

/// entmod of a centred ATTRIB returns the record as it now stands: the value
/// edit spends its baseline, so the returned group 10 is the recomputed start
/// for the new value, not the submitted list's stored point.
#[test]
fn entmod_of_a_centred_attrib_returns_the_refreshed_baseline() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A" }));
    // Centre the attribute on its insertion point, as a centred ATTDEF reads.
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind {
                let a = &mut i.attribs[0];
                a.text.halign = cadcraft_doc::HAlign::Center;
                a.text.align_pt = Some(a.text.insert);
            }
        })
        .unwrap();
    ok(&mut s, "(setq a (entnext i) d (entget a))");
    let submitted_x: f64 = ok(&mut s, "(car (cdr (assoc 10 d)))").parse().unwrap();
    let returned_x: f64 = ok(&mut s, "(car (cdr (assoc 10 (entmod (subst (cons 1 \"WW\") (assoc 1 d) d)))) )").parse().unwrap();
    assert!(returned_x < submitted_x - 1.0, "returned group 10 {returned_x} is the recomputed baseline, submitted {submitted_x}");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget a)))"), "\"WW\"");
}

#[test]
fn a_subentity_name_expires_when_its_record_is_rebuilt() {
    let mut s = with_attributes(&[("T1", 0, "D1"), ("T2", 8, "P2")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    // Erased: the records go with the reference.
    s.execute("erase", &json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!(ok(&mut s, "(list (entget a) (entnext a))"), "(nil nil)");
    // Undone: the reference is back, the name given before the Undo is not.
    s.undo().unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    assert_eq!(ok(&mut s, &format!("(cdr (assoc 1 (entget (entnext (handent \"{}\")))))", h.hex())), "\"A1\"");
    // ATTSYNC rebuilds the attributes in place: the old name names nothing, the values stay.
    ok(&mut s, "(setq b (entnext i))");
    s.execute("attsync", &json!({ "name": "K" })).unwrap();
    assert_eq!(ok(&mut s, "(entget b)"), "nil");
    assert_eq!(attribute_values(&s), [("T1".into(), "A1".into()), ("T2".into(), "P2".into())]);
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"A1\"");
    // A name never resolves to another attribute: when the record at its place has another tag
    // now, it names nothing (the change makes no new epoch), and a new walk reaches the new tag.
    ok(&mut s, "(setq c (entnext i))");
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (entget c)))"), "\"T1\"");
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind
                && let Some(a) = i.attribs.first_mut()
            {
                a.tag = "T9".into();
            }
        })
        .unwrap();
    assert_eq!(ok(&mut s, "(entget c)"), "nil", "the record at that place has another tag now");
    assert_eq!(ok(&mut s, "(list (cdr (assoc 0 (entget (entnext i)))) (cdr (assoc 2 (entget (entnext i)))))"), "(\"ATTRIB\" \"T9\")");
}

#[test]
fn an_empty_attrib_and_a_seqend_have_distinct_names() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i) end (entnext a))");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget end)))"), "\"SEQEND\"");
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind {
                let mut blank = i.attribs[0].clone();
                blank.tag.clear();
                i.attribs.push(blank);
            }
        })
        .unwrap();
    assert_eq!(ok(&mut s, "(entget end)"), "nil");
    assert_eq!(ok(&mut s, "(setq b (entnext a)) (list (cdr (assoc 0 (entget b))) (eq b (entnext a)))"), "(\"ATTRIB\" T)");
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind {
                i.attribs.truncate(1);
            }
        })
        .unwrap();
    assert_eq!(ok(&mut s, "(list (entget b) (cdr (assoc 0 (entget (entnext a)))))"), "(nil \"SEQEND\")");
}

#[test]
fn explode_and_burst_retire_the_removed_inserts_record_names() {
    for command in ["explode", "burst"] {
        let mut s = with_attributes(&[("T1", 0, "D1"), ("T2", 0, "D2")]);
        let h = inserted(&mut s, json!({ "T1": "A1" }));
        ok(&mut s, "(setq a (entnext i) end (entnext (entnext a)))");
        let original = s.doc().unwrap().entity(h).unwrap().as_ref().clone();
        inserted(&mut s, json!({ "T1": "B1" }));
        ok(&mut s, "(setq b (entnext i))");
        // A host can shorten the run before removal and later reuse the handle.
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind {
                    i.attribs.truncate(1);
                }
            })
            .unwrap();
        let result = s.execute(command, &json!({ "handles": [h.hex()] })).unwrap();
        assert!(!result["handles"].as_array().unwrap().is_empty(), "{command} creates pieces");
        assert!(s.doc().unwrap().entity(h).is_none(), "{command} removes the reference");
        s.doc_mut().unwrap().model.push(original);
        assert_eq!(ok(&mut s, "(list (entget a) (entget end) (cdr (assoc 1 (entget b))))"), "(nil nil \"B1\")", "{command}");
    }
}

/// An object a routine made while a reference is being edited can be changed by the routine.
#[test]
fn entmod_changes_what_entmake_made_during_refedit() {
    let mut s = with_attributes(&[]);
    let editing = inserted(&mut s, json!({}));
    s.execute("refedit", &json!({ "handle": editing.hex() })).unwrap();
    ok(&mut s, r#"(entmake '((0 . "LINE") (10 0.0 0.0) (11 5.0 0.0)))"#);
    ok(&mut s, r#"(entmod (append (entget (entlast)) '((8 . "Walls"))))"#);
    assert_eq!(ok(&mut s, "(cdr (assoc 8 (entget (entlast))))"), r#""Walls""#);
}

#[test]
fn entmod_obeys_the_refedit_working_set_for_attrib_owners() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let editing = inserted(&mut s, json!({ "T1": "E1" }));
    let outside = inserted(&mut s, json!({ "T1": "A1" }));
    s.execute("refedit", &json!({ "handle": editing.hex() })).unwrap();
    let read = "(cdr (assoc 1 (entget (entnext i))))";
    let edit = r#"(progn (setq d (entget (entnext i))) (entmod (subst (cons 1 "A2") (assoc 1 d) d)))"#;
    assert_eq!(ok(&mut s, read), "\"A1\"");
    assert_eq!(ok(&mut s, edit), "nil");
    assert_eq!(ok(&mut s, read), "\"A1\"");
    s.execute("refset", &json!({ "add": [outside.hex()] })).unwrap();
    assert_ne!(ok(&mut s, edit), "nil");
    assert_eq!(ok(&mut s, read), "\"A2\"");
}

#[test]
fn a_restored_reference_does_not_revive_an_old_name() {
    // entdel of the reference, then entdel again to bring it back: the name given before the
    // first entdel names nothing, also after the reference returns.
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    assert_eq!(ok(&mut s, "(progn (entdel i) (entget a))"), "nil");
    assert_eq!(ok(&mut s, "(progn (entdel i) (entget a))"), "nil", "the name must not come back");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"A1\"");
    // ERASE, then OOPS: the same. Erasing expires the names it took with it.
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    s.execute("erase", &json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    s.execute("oops", &json!({})).unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil", "OOPS must not revive the name");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"A1\"");
}

#[test]
fn erasing_another_object_keeps_an_attrib_name() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i) d (entget a))");
    s.execute("line", &json!({ "points": [[0, -10], [10, -10]] })).unwrap();
    let line = *s.doc().unwrap().model.handles().last().unwrap();
    // Erasing another object leaves the reference and its records as they were: the name holds
    // and takes the value edit it always took.
    s.execute("erase", &json!({ "handles": [line.hex()] })).unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 2 (entget a)))"), "\"T1\"");
    let r = ok(&mut s, "(entmod (subst (cons 1 \"A2\") (assoc 1 d) d))");
    assert!(r.contains("(1 . \"A2\")"), "{r}");
    assert_eq!(attribute_values(&s), [("T1".into(), "A2".into())]);
    // Erasing the reference itself ends its names, and OOPS bringing it back revives none.
    s.execute("erase", &json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    s.execute("oops", &json!({})).unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil", "the name of an erased reference stays dead");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"A2\"");
}

#[test]
fn entdel_of_another_object_keeps_an_attrib_name() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    s.execute("line", &json!({ "points": [[0, -10], [10, -10]] })).unwrap();
    ok(&mut s, "(setq line (entlast))");
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget line)))"), "\"LINE\"");
    ok(&mut s, "(entdel line)");
    assert_eq!(ok(&mut s, "(entget line)"), "nil");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget a)))"), "\"A1\"");
}

#[test]
fn a_name_given_in_the_block_editor_never_resolves_in_the_host() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    s.execute("bedit", &json!({ "name": "K" })).unwrap();
    // A reference made in the editor's drawing, named there. The editor starts from the host's
    // drawing, so its handle is the one the host would have given its next new object.
    s.execute("insert", &json!({ "name": "K", "at": [40, 40], "attribs": { "T1": "E1" } })).unwrap();
    let editor = *s.doc().unwrap().model.handles().last().unwrap();
    ok(&mut s, &format!("(setq a (entnext (handent \"{}\")))", editor.hex()));
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget a)))"), "\"E1\"");
    s.execute("bclose", &json!({ "save": false })).unwrap();
    // The host's next reference gets a handle of its own, not the one the editor's reference had
    // (#4010): the name given in the editor must not reach its ATTRIB, or `entmod` through it
    // would edit the wrong one.
    s.execute("insert", &json!({ "name": "K", "at": [80, 80], "attribs": { "T1": "H1" } })).unwrap();
    let host = *s.doc().unwrap().model.handles().last().unwrap();
    assert_ne!(host, editor, "the host does not take the handle the editor's reference had");
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    assert_eq!(ok(&mut s, "(entdel a)"), "nil");
    assert_eq!(
        ok(&mut s, &format!("(cdr (assoc 1 (entget (entnext (handent \"{}\")))))", host.hex())),
        "\"H1\"",
        "the host's own attribute is untouched"
    );
}

#[test]
fn without_a_record_provider_entnext_walks_the_next_entity() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    s.execute("line", &json!({ "points": [[0, -20], [10, -20]] })).unwrap();
    // A host that installed no provider has no records to name: the walk goes on to the next
    // main entity as it always did, rather than answering nil at the reference.
    let next = crate::cmd::file::without_entity_sub_record(|| ok(&mut s, "(entnext i)"));
    assert_ne!(next, "nil");
    assert_eq!(crate::cmd::file::without_entity_sub_record(|| ok(&mut s, "(cdr (assoc 0 (entget (entnext i))))")), "\"LINE\"");
}

#[test]
fn a_redo_does_not_revive_an_old_name() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i) d (entget a))");
    ok(&mut s, "(entmod (subst (cons 1 \"A2\") (assoc 1 d) d))");
    s.undo().unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    s.redo().unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil", "Redo must not revive the name");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"A2\"");
}

#[test]
fn a_block_replace_expires_an_old_attrib_name() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    // A replacement block with the same tag as K's first attribute: without the expiry, the old
    // name would keep naming that place and return the new record.
    s.cmdline(
        "(progn (entmake '((0 . \"BLOCK\") (2 . \"L\") (70 . 2) (10 0.0 0.0 0.0))) \
         (entmake '((0 . \"ATTDEF\") (10 0.0 0.0 0.0) (40 . 2.5) (1 . \"Z1\") (3 . \"P\") (2 . \"T1\") (70 . 0))) \
         (entmake '((0 . \"ENDBLK\"))))",
    )
    .unwrap();
    inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    s.execute("blockreplace", &json!({ "block": "K", "with": "L" })).unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil", "-BLOCKREPLACE rebuilt the record");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"A1\"");
}

#[test]
fn a_reinsert_after_undo_takes_a_new_handle_and_no_old_name() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    // U takes the reference back; INSERT then gives a new one a handle of its own (#4010).
    s.undo().unwrap();
    assert!(s.doc().unwrap().entity(h).is_none());
    let again = inserted(&mut s, json!({ "T1": "B1" }));
    assert_ne!(again, h, "a handle of its own");
    assert_eq!(ok(&mut s, "(list (entget a) (cdr (assoc 1 (entget (entnext i)))))"), "(nil \"B1\")");
}

/// A drawing with one reference of `attribs` attributes (all value V), for the bounds.
fn drawing_with_attributes(attribs: usize) -> (Session, Handle) {
    let text = |v: &str| cadcraft_doc::Text {
        insert: cadcraft_geom::Vec3::ZERO,
        align_pt: None,
        height: 1.0,
        value: v.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: cadcraft_doc::HAlign::Left,
        valign: cadcraft_doc::VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let mut d = cadcraft_doc::Drawing::new_metric();
    let list = (0..attribs)
        .map(|i| cadcraft_doc::Attrib {
            tag: format!("T{i}"),
            text: text("V"),
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: cadcraft_doc::AttribProps::default(),
            multiline: None,
            modes: cadcraft_doc::AttribModes::default(),
        })
        .collect();
    let insert = cadcraft_doc::Insert { block: "B".into(), attribs: list, ..cadcraft_doc::Insert::default() };
    let h = d.add(&cadcraft_doc::Space::Model, cadcraft_doc::Common::default(), cadcraft_doc::EntityKind::Insert(insert)).expect("add");
    let mut s = session();
    s.open_drawing(d, "attributes", None);
    ok(&mut s, &format!("(setq i (handent \"{}\"))", h.hex()));
    (s, h)
}

/// The number of records a walk from `i` names.
const COUNT: &str = "(progn (setq e (entnext i) n 0) (while e (setq n (1+ n) e (entnext e))) n)";

#[test]
fn a_session_names_at_most_65536_records_and_nothing_changes() {
    let (mut s, h) = drawing_with_attributes(65_537);
    assert_eq!(ok(&mut s, COUNT), "65536");
    // The names given hold: a second walk is the same, and the drawing kept every attribute.
    assert_eq!(ok(&mut s, COUNT), "65536");
    // Erasing and bringing the reference back frees the 65,536 names it held: the old name names
    // nothing, and a new walk can name the records again.
    ok(&mut s, "(setq a (entnext i))");
    ok(&mut s, "(progn (entdel i) (entdel i))");
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    assert_eq!(ok(&mut s, COUNT), "65536");
    let d = s.doc().unwrap();
    let kept = d.entity(h).and_then(|e| match &e.kind {
        cadcraft_doc::EntityKind::Insert(i) => Some(i.attribs.len()),
        _ => None,
    });
    assert_eq!(kept, Some(65_537));
}

#[test]
fn a_new_object_at_any_handle_is_never_a_record() {
    // A hostile $HANDSEED at the top of the range: the line made after the walk takes that
    // handle, and the record keeps its own name, which is no handle.
    let (mut s, _) = drawing_with_attributes(1);
    s.doc_mut().unwrap().handseed = u64::MAX - 1;
    ok(&mut s, "(setq a (entnext i))");
    assert_eq!(
        ok(&mut s, r#"(progn (entmake '((0 . "LINE") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0))) (cdr (assoc 5 (entget (entlast)))))"#),
        "\"FFFFFFFFFFFFFFFE\""
    );
    assert_eq!(
        ok(&mut s, "(list (cdr (assoc 0 (entget a))) (eq a (entlast)) (entdel a) (cdr (assoc 0 (entget (entlast)))))"),
        "(\"ATTRIB\" nil nil \"LINE\")"
    );
}

#[test]
fn objects_at_the_top_of_the_handle_range_walk_as_objects() {
    let (mut s, _) = drawing_with_attributes(1);
    {
        let d = s.doc_mut().unwrap();
        d.handseed = u64::MAX;
        for handle in [Handle(u64::MAX - 1), Handle(u64::MAX)] {
            let line =
                cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(1.0, 0.0, 0.0) });
            d.model.push(cadcraft_doc::Entity { handle, common: cadcraft_doc::Common::default(), kind: line });
        }
    }
    ok(&mut s, "(setq a (entnext i))");
    // The lines' handles are theirs: `entnext` of the first finds the second, then the end.
    assert_eq!(ok(&mut s, "(equal (entnext (handent \"FFFFFFFFFFFFFFFE\")) (handent \"FFFFFFFFFFFFFFFF\"))"), "T");
    assert_eq!(ok(&mut s, "(entnext (handent \"FFFFFFFFFFFFFFFF\"))"), "nil");
    // The record, a table record and the lines each keep their own name.
    assert_eq!(
        ok(&mut s, "(list (cdr (assoc 0 (entget a))) (equal a (tblobjname \"LAYER\" \"0\")) (equal a (handent \"FFFFFFFFFFFFFFFE\")))"),
        "(\"ATTRIB\" nil nil)"
    );
}

#[test]
fn a_record_name_is_an_entity_name_but_no_handle() {
    let mut s = with_attributes(&[("T1", 0, "D1"), ("T2", 0, "D2")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i) b (entnext a))");
    assert_eq!(ok(&mut s, "(type a)"), "ENAME");
    // The same record has the same name on every walk; another record and the reference have
    // their own.
    assert_eq!(ok(&mut s, "(list (eq a (entnext i)) (equal a (entnext i)) (eq a b) (eq a i) (equal a i))"), "(T T nil nil nil)");
    // It prints as the reference's handle, a dot and its number: never a handle's text.
    let printed = ok(&mut s, "a");
    assert!(printed.starts_with(&format!("<Entity name: {:x}.", h.0)) && printed.ends_with('>'), "{printed}");
    // No handle reaches it: its list has no group 5, and `handent` of the reference's handle is
    // the reference.
    assert_eq!(ok(&mut s, "(list (assoc 5 (entget a)) (eq a (handent (cdr (assoc 5 (entget i))))))"), "(nil nil)");
    // A DXF group cannot point at it: `entmake` of a list that does is refused.
    assert_eq!(ok(&mut s, "(entmake (list '(0 . \"LINE\") '(10 0.0 0.0 0.0) '(11 1.0 0.0 0.0) (cons 340 a)))"), "nil");
}

#[test]
fn selection_sets_and_commands_take_no_record() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i) ss (ssadd i))");
    // A selection set holds objects of the drawing; a record is not one on its own.
    assert_eq!(ok(&mut s, "(list (ssadd a) (ssadd a ss) (sslength ss) (ssmemb a ss) (ssdel a ss) (sslength ss))"), "(nil nil 1 nil nil 1)");
    // A command given the name picks nothing: the reference stays, and the name holds.
    ok(&mut s, "(command \"_.ERASE\" a \"\")");
    assert!(s.doc().unwrap().entity(h).is_some());
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget a)))"), "\"A1\"");
}

#[test]
fn entupd_of_a_record_answers_its_name_while_it_holds() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i) d (entget a))");
    assert_eq!(ok(&mut s, "(progn (entmod (subst (cons 1 \"A2\") (assoc 1 d) d)) (eq (entupd a) a))"), "T");
    s.execute("erase", &json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!(ok(&mut s, "(entupd a)"), "nil");
}

#[test]
fn a_record_name_holds_while_commands_keep_its_record() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    // Moving the reference, or changing its colour, keeps its records in their places.
    s.execute("move", &json!({ "handles": [h.hex()], "delta": [5, 5] })).unwrap();
    s.execute("chprop", &json!({ "handles": [h.hex()], "color": 1 })).unwrap();
    assert_eq!(ok(&mut s, "(list (cdr (assoc 1 (entget a))) (eq a (entnext i)))"), "(\"A1\" T)");
}

#[test]
fn each_record_name_is_one_entry_and_walking_again_adds_none() {
    const N: usize = 64;
    let (mut s, _) = drawing_with_attributes(N);
    let before = s.state().unwrap().doc.clone();
    ok(&mut s, "(setq e nil)");
    // The R3 pattern: each new name, then state access. Nothing is copied or replayed.
    for _ in 0..=N {
        ok(&mut s, "(setq e (if e (entnext e) (entnext i)))");
        let _ = s.state_mut().unwrap();
    }
    let uid = s.state().unwrap().uid;
    let held = |s: &Session| s.lisp.records.get(&uid).map_or(0, super::drawing::RecordNames::count);
    assert_eq!(held(&s), N + 1, "the attributes and the SEQEND, one entry each");
    assert_eq!(ok(&mut s, COUNT), (N + 1).to_string());
    assert_eq!(held(&s), N + 1, "a walk again gives the same names");
    assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc), "naming changes nothing in the drawing");
    // Undo or redo ends them: the next walk starts over with as many.
    s.execute("line", &json!({ "points": [[0, -4], [1, -4]] })).unwrap();
    s.undo().unwrap();
    assert_eq!(ok(&mut s, COUNT), (N + 1).to_string());
    assert_eq!(held(&s), N + 1);
}

/// A saved drawing with one named attribute. The name comes from the command line, which does
/// not run the after-command pass.
fn clean_named() -> Session {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    {
        let st = s.state_mut().unwrap();
        st.saved = st.doc.clone();
        st.undo.clear();
        st.redo.clear();
    }
    s.cmdline("(setq a (entnext i))").unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 0 (entget a)))"), "\"ATTRIB\"");
    assert!(!s.state().unwrap().is_dirty(), "naming from the command line saves nothing");
    s
}

#[test]
fn issued_name_reads_keep_the_drawing_clean() {
    let mut s = clean_named();
    s.cmdline("(getvar \"DBMOD\")").unwrap();
    assert_eq!(ok(&mut s, "(getvar \"DBMOD\")"), "0");
    assert!(std::sync::Arc::ptr_eq(&s.state().unwrap().doc, &s.state().unwrap().saved));
    // A programmatic read runs the after-command pass. That pass must not make a saved drawing dirty.
    s.execute("lisp", &json!({ "code": "(entget a)" })).unwrap();
    assert_eq!(ok(&mut s, "(getvar \"DBMOD\")"), "0");
    assert!(std::sync::Arc::ptr_eq(&s.state().unwrap().doc, &s.state().unwrap().saved));
    assert_eq!(s.state().unwrap().undo.len(), 0, "a read is not an undo step");
}

#[test]
fn issued_name_selection_keeps_the_drawing_clean() {
    let mut s = clean_named();
    let saved = s.state().unwrap().saved.clone();
    s.execute("select", &json!({ "clear": true })).unwrap();
    assert!(s.state().unwrap().selection.is_empty());
    assert!(std::sync::Arc::ptr_eq(&s.state().unwrap().doc, &saved));
    assert!(!s.state().unwrap().is_dirty());
    assert_eq!(ok(&mut s, "(getvar \"DBMOD\")"), "0");
    assert_eq!(s.state().unwrap().undo.len(), 0, "clearing an empty selection is not an undo step");
}

#[test]
fn issued_name_undo_restores_the_saved_drawing() {
    let mut s = clean_named();
    let saved = s.state().unwrap().saved.clone();
    // A selection change writes no undo step. If it also changes the drawing, the next command
    // records that copy, and undo cannot return to the saved drawing.
    s.execute("select", &json!({ "clear": true })).unwrap();
    assert_eq!(s.state().unwrap().undo.len(), 0);
    s.execute("line", &json!({ "points": [[0, -3], [1, -3]] })).unwrap();
    assert!(s.undo().unwrap().is_some());
    assert!(std::sync::Arc::ptr_eq(&s.state().unwrap().doc, &saved), "undo returns the saved drawing, not a reservation copy");
    assert!(!s.state().unwrap().is_dirty());
    assert_eq!(ok(&mut s, "(getvar \"DBMOD\")"), "0");
}

#[test]
fn a_name_given_in_the_host_never_resolves_in_the_block_editor() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    let mut same = cadcraft_doc::Entity::clone(s.doc().unwrap().entity(h).unwrap());
    if let cadcraft_doc::EntityKind::Insert(ins) = &mut same.kind
        && let Some(at) = ins.attribs.first_mut()
    {
        at.text.value = "E1".into();
    }
    s.execute("bedit", &json!({ "name": "K" })).unwrap();
    // An object of the editor's drawing with the handle the host's reference has: the host's
    // name must not reach its ATTRIB.
    s.doc_mut().unwrap().model.push(same);
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"A1\"");
}

#[test]
fn a_drawing_put_back_after_a_refused_change_ends_its_names() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let before = s.state().unwrap().doc.clone();
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    ok(&mut s, "(setq a (entnext i))");
    // A change with a number that is not finite: the drawing goes back as it was, without the
    // reference the name was given for.
    let bad = cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(f64::NAN, 0.0, 0.0), b: cadcraft_geom::Vec3::ZERO });
    s.doc_mut().unwrap().add(&cadcraft_doc::Space::Model, cadcraft_doc::Common::default(), bad).unwrap();
    assert!(s.refuse_non_finite(None, &before, &[], "line").is_err());
    assert!(s.doc().unwrap().entity(h).is_none());
    // The next reference gets a handle of its own (#4010): the old name names nothing in it.
    assert_ne!(inserted(&mut s, json!({ "T1": "B1" })), h);
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    assert_eq!(ok(&mut s, "(cdr (assoc 1 (entget (entnext i))))"), "\"B1\"");
}

/// MOCORO's own Undo puts the drawing from before the Copy back, handle seed included.
/// The next Copy is still given a new handle (#4010). The name of the removed copy's attribute
/// must not read it, walk from it, or change it.
#[test]
fn mocoro_undo_does_not_let_an_old_record_name_reach_the_next_copy() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    inserted(&mut s, json!({ "T1": "A1" }));
    ok(
        &mut s,
        r#"(progn
        (sssetfirst nil nil)
        (command "_.MOCORO" i "" '(0 0) "_Copy" '(10 0))
        (setq c (entlast) ch (cdr (assoc 5 (entget c))) a (entnext c) v (cdr (assoc 1 (entget a))))
        (command "_Undo" "_Copy" '(20 0) "_eXit"))"#,
    );
    // The name was given for a copy with a handle of its own, and it read that copy's attribute.
    // The copy made after the Undo has a handle of its own, not the removed copy's.
    assert_eq!(ok(&mut s, "(list (= ch (cdr (assoc 5 (entget i)))) v (= ch (cdr (assoc 5 (entget (entlast))))))"), "(nil \"A1\" nil)");
    assert_eq!(
        ok(
            &mut s,
            r#"(progn
            (setq d (entget a) w (entnext a))
            (if d (entmod (subst (cons 1 "WRONG") (assoc 1 d) d)))
            (list (null d) (null w) (cdr (assoc 1 (entget (entnext (entlast)))))))"#
        ),
        "(T T \"A1\")"
    );
}

/// A grip Copy's Undo is the same kind of restore: the next copy still gets a new handle.
#[test]
fn grip_copy_undo_does_not_let_an_old_record_name_reach_the_next_copy() {
    let mut s = with_attributes(&[("T1", 0, "D1")]);
    let h = inserted(&mut s, json!({ "T1": "A1" }));
    s.start_grip_edit(&[(h, 0)]).unwrap();
    // Enter leaves STRETCH for MOVE, which copies the reference whole.
    s.input(crate::Input::Enter).unwrap();
    s.input(crate::Input::Keyword("Copy".into())).unwrap();
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(20.0, 10.0))).unwrap();
    // The name is given for a copy with a handle of its own, and it reads that copy's attribute.
    assert_eq!(
        ok(
            &mut s,
            r#"(progn
            (setq c (entlast) ch (cdr (assoc 5 (entget c))) a (entnext c))
            (list (= ch (cdr (assoc 5 (entget i)))) (cdr (assoc 1 (entget a)))))"#
        ),
        "(nil \"A1\")"
    );
    s.input(crate::Input::Keyword("Undo".into())).unwrap();
    s.input(crate::Input::Point(cadcraft_geom::Vec2::new(30.0, 10.0))).unwrap();
    assert_eq!(ok(&mut s, "(= ch (cdr (assoc 5 (entget (entlast)))))"), "nil", "the next copy does not take the removed copy's handle");
    assert_eq!(
        ok(
            &mut s,
            r#"(progn
            (setq d (entget a) w (entnext a))
            (if d (entmod (subst (cons 1 "WRONG") (assoc 1 d) d)))
            (list (null d) (null w) (cdr (assoc 1 (entget (entnext (entlast)))))))"#
        ),
        "(T T \"A1\")"
    );
}

/// An undone object's name stays with it: the object made after the undo gets a handle of its
/// own, so the old name reads nothing (#4010). Both for U after the routine and U inside one.
#[test]
fn an_undone_objects_name_does_not_reach_the_next_object() {
    let mut s = session();
    ok(&mut s, "(command \"_.LINE\" '(0 0) '(10 0) \"\") (setq a (entlast) ah (cdr (assoc 5 (entget a))))");
    s.execute("u", &json!({})).unwrap();
    assert_eq!(ok(&mut s, "(entget a)"), "nil");
    ok(&mut s, "(command \"_.LINE\" '(0 5) '(10 5) \"\")");
    assert_eq!(ok(&mut s, "(list (entget a) (= ah (cdr (assoc 5 (entget (entlast))))))"), "(nil nil)");
    let mut s = session();
    assert_eq!(
        ok(
            &mut s,
            "(command \"_.LINE\" '(0 0) '(10 0) \"\") (setq a (entlast) ah (cdr (assoc 5 (entget a))))
             (command \"_.U\") (command \"_.LINE\" '(0 5) '(10 5) \"\")
             (list (entget a) (= ah (cdr (assoc 5 (entget (entlast))))))"
        ),
        "(nil nil)"
    );
}

/// The least text budget `expr` runs under (it must fit 64 KiB).
fn least_budget(s: &mut Session, expr: &str) -> u64 {
    let (mut lo, mut hi) = (0, 1 << 16);
    s.lisp.limits.string_bytes = hi;
    assert!(eval(s, expr).is_ok(), "{expr}: {:?}", eval(s, expr));
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        s.lisp.limits.string_bytes = mid;
        match eval(s, expr) {
            Ok(_) => hi = mid,
            Err(e) if e.contains("too much text") => lo = mid,
            Err(e) => panic!("{expr} at {mid}: {e}"),
        }
    }
    hi
}

/// A Ctx built-in that hands back its argument (`princ` and the other printers, `write-line`,
/// `setvar`, `load`'s failure value) returns a string the routine already paid for when it made
/// it: only the text it prints is new. Handing it a string just made costs what handing it the
/// same string kept in a variable costs, not that plus the string once more.
#[test]
fn a_string_a_ctx_built_in_hands_back_is_charged_once() {
    let _heavy = super::value::HEAVY_CELLS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = session();
    let setup = "(setq a \"0123456789\") (repeat 3 (setq a (strcat a a a a))) (strlen a)";
    assert_eq!(ok(&mut s, setup), "640");
    // Each expression, and the same work with the string kept in variable `c` (charged once).
    let cases = [
        ("(strlen (princ (strcat a)))", "(setq c (strcat a)) (strlen (princ c))"),
        ("(strlen (prin1 (strcat a)))", "(setq c (strcat a)) (strlen (prin1 c))"),
        ("(strlen (print (strcat a)))", "(setq c (strcat a)) (strlen (print c))"),
        ("(strlen (write-line (strcat a)))", "(setq c (strcat a)) (strlen (write-line c))"),
        ("(strlen (load \"cadcraft-no-such-file\" (strcat a)))", "(setq c (strcat a)) (strlen (load \"cadcraft-no-such-file\" c))"),
        ("(strlen (set 'b (strcat a)))", "(setq c (strcat a)) (strlen c)"),
        ("(setvar \"OSMODE\" (itoa 33))", "(setq c (itoa 33)) (setvar \"OSMODE\" c)"),
    ];
    let mut wrong = Vec::new();
    for (expr, kept) in cases {
        let (got, want) = (least_budget(&mut s, expr), least_budget(&mut s, kept));
        if got != want {
            wrong.push(format!("{expr} needs {got} bytes, {want} with the string kept"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A string a Ctx built-in makes itself is still charged: its length, and no less.
    s.lisp.limits.string_bytes = 1 << 16;
    let n: u64 = ok(&mut s, "(strlen (rtos 1.5 2 2))").parse().unwrap();
    assert_eq!(least_budget(&mut s, "(strlen (rtos 1.5 2 2))"), n);
    ok(&mut s, "(setq b nil c nil)");
}

/// A load the start refuses leaves the source registered under its name as it was (#4012): a
/// second file of the same name dropped while the first waits is refused and does not replace the
/// first's source, and a file that does not read leaves no source behind.
#[test]
fn a_refused_load_leaves_the_registered_source_as_it_was() {
    let mut s = session();
    let r = s.lisp_load("same.lsp", "(setq a (getint)) (setq which 1)", false).unwrap();
    assert!(r.is_none() && s.lisp_running(), "the first file does not wait");
    // The second is refused while the first waits, and the first's source stays.
    assert!(s.lisp_load("same.lsp", "(setq which 2)", false).is_err());
    s.cmdline("7").unwrap();
    assert!(!s.lisp_running());
    assert_eq!(to_text(&s.lisp_var("WHICH"), true), "1");
    ok(&mut s, "(load \"same\")");
    assert_eq!(to_text(&s.lisp_var("WHICH"), true), "1", "a later load ran the refused text");
}

/// A file that does not read, under a name nothing was registered under, leaves no source behind.
#[test]
fn an_unreadable_load_registers_nothing() {
    let mut s = session();
    assert!(s.lisp_load("unread.lsp", "(setq x", false).is_err());
    assert!(s.lisp_file("unread").is_none(), "a source that did not read stayed registered");
}

#[test]
fn startup_suite_persists_and_loads_in_every_drawing_before_s_startup() {
    let dir = std::env::temp_dir().join(format!("cadcraft-startup-suite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first = dir.join("first.lsp");
    let second = dir.join("second.lsp");
    let suite_file = dir.join(crate::lisp::STARTUP_SUITE_FILE);
    std::fs::write(&first, "(setq order (list \"first\")) (defun c:suitecmd () (princ \"from-suite\") (princ))").unwrap();
    std::fs::write(&second, "(setq order (append order (list \"second\"))) (defun S::STARTUP () (setq order (append order (list \"s-startup\"))))")
        .unwrap();

    // Manage the list via headless JSON `appload {startup: ...}` API.
    let mut s = session();
    s.set_lisp_startup_file(Some(suite_file.clone()));
    assert_eq!(s.execute("appload", &serde_json::json!({"startup": "list"})).unwrap()["startup"], serde_json::json!([]));

    let first_s = first.to_string_lossy().to_string();
    let second_s = second.to_string_lossy().to_string();
    let r = s.execute("appload", &serde_json::json!({"startup": "add", "path": &first_s})).unwrap();
    assert_eq!(r["added"], serde_json::json!(true));
    // Adding the same file twice deduplicates instead of duplicating.
    let r2 = s.execute("appload", &serde_json::json!({"startup": "add", "path": &first_s})).unwrap();
    assert_eq!(r2["added"], serde_json::json!(false));
    s.execute("appload", &serde_json::json!({"startup": "add", "path": &second_s})).unwrap();
    assert_eq!(s.lisp_startup_suite(), &[first_s.clone(), second_s.clone()]);

    // A fresh session reading the same startup-suite.json loads both routines into every drawing.
    let mut s2 = session();
    s2.set_lisp_startup_file(Some(suite_file.clone()));
    s2.lisp_tick();
    assert_eq!(to_text(&s2.lisp_var("ORDER"), true), "(\"first\" \"second\" \"s-startup\")");
    s2.cmdline("SUITECMD").unwrap();
    assert_eq!(s2.log.last().map(String::as_str), Some("from-suite"));

    // Opening a second drawing loads the Startup Suite there too.
    s2.new_drawing(true);
    s2.lisp_tick();
    assert_eq!(to_text(&s2.lisp_var("ORDER"), true), "(\"first\" \"second\" \"s-startup\")");

    // Remove and clear persist back to disk.
    let rm = s2.execute("appload", &serde_json::json!({"startup": "remove", "path": &first_s})).unwrap();
    assert_eq!(rm["removed"], serde_json::json!(true));
    assert_eq!(rm["startup"], serde_json::json!([second_s]));
    let clr = s2.execute("appload", &serde_json::json!({"startup": "clear"})).unwrap();
    assert_eq!(clr["removed"], serde_json::json!(1));
    assert_eq!(clr["startup"], serde_json::json!([]));

    let mut s3 = session();
    s3.set_lisp_startup_file(Some(suite_file));
    assert!(s3.lisp_startup_suite().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_suite_handles_missing_broken_corrupt_and_compiled_files_safely() {
    let dir = std::env::temp_dir().join(format!("cadcraft-startup-safety-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let missing = dir.join("missing.lsp");
    let broken = dir.join("broken.lsp");
    let good = dir.join("good.lsp");
    let compiled = dir.join("plugin.fas");
    std::fs::write(&broken, "(setq oops (").unwrap();
    std::fs::write(&good, "(setq survived 42)").unwrap();
    std::fs::write(&compiled, b"binary").unwrap();

    let mut s = session();
    // Compiled add-ons get an explicit explanation and are rejected from both APPLOAD and Startup Suite.
    let e = s.execute("appload", &serde_json::json!({"path": compiled.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("compiled add-ons") && e.contains(".lsp"), "{e}");
    let e2 = s.execute("appload", &serde_json::json!({"startup": "add", "path": compiled.to_string_lossy()})).unwrap_err().to_string();
    assert!(e2.contains("compiled add-ons") && e2.contains(".lsp"), "{e2}");

    // A missing or broken Startup Suite file is reported but does not block subsequent routines.
    s.add_lisp_startup_file(&missing.to_string_lossy()).unwrap();
    s.add_lisp_startup_file(&broken.to_string_lossy()).unwrap();
    s.add_lisp_startup_file(&good.to_string_lossy()).unwrap();
    s.lisp_tick();
    assert_eq!(to_text(&s.lisp_var("SURVIVED"), true), "42");
    assert!(s.log.iter().any(|l| l.contains("missing.lsp: can't read")), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.contains("broken.lsp:")), "{:?}", s.log);

    // An unreadable/corrupt startup-suite.json is never overwritten.
    let corrupt_file = dir.join("corrupt.json");
    std::fs::write(&corrupt_file, b"{not valid json").unwrap();
    let mut s2 = session();
    s2.set_lisp_startup_file(Some(corrupt_file.clone()));
    assert!(s2.lisp_startup_suite_error().is_some());
    assert!(s2.add_lisp_startup_file(&good.to_string_lossy()).is_err());
    assert_eq!(std::fs::read(&corrupt_file).unwrap(), b"{not valid json");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_suite_respects_automation_roots() {
    let base = std::env::temp_dir().join(format!("cadcraft-startup-roots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (inside, outside) = (base.join("in"), base.join("out"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let in_lsp = inside.join("ok.lsp");
    let out_lsp = outside.join("secret.lsp");
    std::fs::write(&in_lsp, "(setq inside-ok 1)").unwrap();
    std::fs::write(&out_lsp, "(setq escaped 1)").unwrap();

    let roots = crate::file_access::AutomationRoots::new(Some(&inside), Some(&inside)).unwrap();
    crate::file_access::confine(roots.as_ref(), || {
        let mut s = session();
        s.set_lisp_startup_file(Some(inside.join(crate::lisp::STARTUP_SUITE_FILE)));
        let err = s.execute("appload", &serde_json::json!({"startup": "add", "path": out_lsp.to_string_lossy()})).unwrap_err().to_string();
        assert!(err.contains("automation"), "{err}");
        assert!(s.execute("appload", &serde_json::json!({"startup": "add", "path": in_lsp.to_string_lossy()})).is_ok());
        s.lisp_tick();
        assert_eq!(to_text(&s.lisp_var("INSIDE-OK"), true), "1");
        // A startup-suite.json outside the roots is refused on `list` as well as `add`.
        let mut s_out = session();
        s_out.set_lisp_startup_file(Some(outside.join(crate::lisp::STARTUP_SUITE_FILE)));
        let list_err = s_out.execute("appload", &serde_json::json!({"startup": "list"})).unwrap_err().to_string();
        assert!(list_err.contains("automation"), "{list_err}");
    });
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn startup_suite_does_not_load_relative_modules_from_working_dir() {
    let dir = std::env::temp_dir().join(format!("cadcraft-startup-cwe427-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let suite_lsp = dir.join("runner.lsp");
    // Even without a support_dir configured, a Startup Suite file calling `(load "helper")` must
    // not fall back to the process working directory (CWE-427).
    let cwd = std::env::current_dir().unwrap();
    let probe_name = format!("cadcraft_cwe427_probe_{}", std::process::id());
    let cwd_probe = cwd.join(format!("{probe_name}.lsp"));
    std::fs::write(&cwd_probe, "(setq cwe427-leaked 1)").unwrap();
    std::fs::write(&suite_lsp, format!("(load \"{probe_name}\" 'blocked) (setq after-load 1)")).unwrap();

    let mut s = session();
    s.add_lisp_startup_file(&suite_lsp.to_string_lossy()).unwrap();
    s.lisp_tick();
    let _ = std::fs::remove_file(&cwd_probe);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(to_text(&s.lisp_var("AFTER-LOAD"), true), "1");
    assert_eq!(to_text(&s.lisp_var("CWE427-LEAKED"), true), "nil", "relative load must not read from CWD during startup");
}

#[test]
fn startup_suite_list_reports_corrupt_file_and_revalidates_before_write() {
    let dir = std::env::temp_dir().join(format!("cadcraft-startup-corrupt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let suite_file = dir.join(crate::lisp::STARTUP_SUITE_FILE);
    let a = dir.join("a.lsp");
    let b = dir.join("b.lsp");
    std::fs::write(&a, "(setq a 1)").unwrap();
    std::fs::write(&b, "(setq b 1)").unwrap();

    let mut s = session();
    s.set_lisp_startup_file(Some(suite_file.clone()));
    s.execute("appload", &serde_json::json!({"startup": "add", "path": a.to_string_lossy()})).unwrap();

    // Corrupt the file on disk AFTER the session already loaded it.
    std::fs::write(&suite_file, b"{corrupt after load").unwrap();
    let err = s.execute("appload", &serde_json::json!({"startup": "add", "path": b.to_string_lossy()})).unwrap_err().to_string();
    assert!(err.contains("cannot be read"), "{err}");
    assert_eq!(std::fs::read(&suite_file).unwrap(), b"{corrupt after load");

    // Listing a corrupt suite also reports the error instead of returning an empty list.
    let list_err = s.execute("appload", &serde_json::json!({"startup": "list"})).unwrap_err().to_string();
    assert!(list_err.contains("cannot be read"), "{list_err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_suite_resolves_relative_paths_against_current_dir() {
    let mut s = session();
    let (stored, added) = s.add_lisp_startup_file("relative_tool.lsp").unwrap();
    assert!(added);
    assert!(std::path::Path::new(&stored).is_absolute(), "relative path resolved before storing: {stored}");
    assert!(stored.ends_with("relative_tool.lsp"), "{stored}");
    // `./` spelling normalizes to the same absolute path and deduplicates.
    let (_, added_again) = s.add_lisp_startup_file("./relative_tool.lsp").unwrap();
    assert!(!added_again, "./relative_tool.lsp should deduplicate with relative_tool.lsp");
    // Removing by either relative or stored spelling removes the entry.
    assert!(s.remove_lisp_startup_file("relative_tool.lsp").unwrap());
    assert!(s.lisp_startup_suite().is_empty());
}

#[test]
fn startup_suite_runtime_error_names_file_and_corrupt_file_reports_once_and_recovers() {
    let dir = std::env::temp_dir().join(format!("cadcraft-startup-runtime-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bad_rt = dir.join("boom.lsp");
    let ok_rt = dir.join("ok.lsp");
    let suite_file = dir.join(crate::lisp::STARTUP_SUITE_FILE);
    std::fs::write(&bad_rt, "(no-such-fn-xyz)").unwrap();
    std::fs::write(&ok_rt, "(setq ok-loaded 1)").unwrap();

    // Runtime error includes the routine's file name and does not stop subsequent routines.
    let mut s = session();
    s.set_lisp_startup_file(Some(suite_file.clone()));
    s.add_lisp_startup_file(&bad_rt.to_string_lossy()).unwrap();
    s.add_lisp_startup_file(&ok_rt.to_string_lossy()).unwrap();
    s.lisp_tick();
    assert_eq!(to_text(&s.lisp_var("OK-LOADED"), true), "1");
    assert!(s.log.iter().any(|l| l.starts_with("boom.lsp:")), "runtime error names file: {:?}", s.log);

    // Lexical `..` normalization deduplicates `/dir/sub/../ok.lsp` with `/dir/ok.lsp`.
    let with_parent = dir.join("sub").join("..").join("ok.lsp");
    let (_, added_dup) = s.add_lisp_startup_file(&with_parent.to_string_lossy()).unwrap();
    assert!(!added_dup, "lexical .. path must deduplicate");

    // Deleting startup-suite.json clears the cached list before the next add so deleted entries do
    // not come back.
    std::fs::remove_file(&suite_file).unwrap();
    s.add_lisp_startup_file(&ok_rt.to_string_lossy()).unwrap();
    assert_eq!(s.lisp_startup_suite().len(), 1, "deleted entries must not resurrect");

    // A corrupt startup-suite.json is reported once during autoload, and repairing it allows
    // mutations to succeed again without restarting.
    std::fs::write(&suite_file, b"{broken").unwrap();
    let mut s2 = session();
    s2.set_lisp_startup_file(Some(suite_file.clone()));
    s2.lisp_tick();
    let warns = s2.log.iter().filter(|l| l.contains("Startup Suite: cannot read list")).count();
    assert_eq!(warns, 1, "corrupt list reported once on startup: {:?}", s2.log);
    s2.new_drawing(true);
    s2.lisp_tick();
    assert_eq!(s2.log.iter().filter(|l| l.contains("Startup Suite: cannot read list")).count(), 1);
    std::fs::write(&suite_file, b"[]").unwrap();
    let (_, added_after_repair) = s2.add_lisp_startup_file(&ok_rt.to_string_lossy()).unwrap();
    assert!(added_after_repair, "repaired startup-suite.json recovers on next mutation");

    // Session::script("NEW") also autoloads the newly created final drawing before returning.
    s2.script("NEW").unwrap();
    assert_eq!(to_text(&s2.lisp_var("OK-LOADED"), true), "1", "final drawing of script autoloaded");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_suite_stops_loop_on_drawing_switch_and_normalizes_on_read() {
    let tmp = crate::temp_dir::TempDir::new("startup-switch");
    let dir: &std::path::Path = &tmp;
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let a = dir.join("a.lsp");
    let b = dir.join("b.lsp");
    let suite_file = dir.join(crate::lisp::STARTUP_SUITE_FILE);
    // Switch drawing only from Drawing1 so Drawing2 runs its own Startup Suite to completion.
    std::fs::write(&a, r#"(if (= (getvar "DWGNAME") "Drawing1") (command "NEW"))"#).unwrap();
    std::fs::write(&b, "(setq b-count (1+ (if b-count b-count 0)))").unwrap();

    // Hand-edited startup-suite.json ignores relative entries and collapses duplicate `..` entries on read.
    let dup = dir.join("sub").join("..").join("b.lsp");
    std::fs::write(
        &suite_file,
        serde_json::to_vec(&vec![
            "relative/evil.lsp".to_string(),
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
            dup.to_string_lossy().into_owned(),
        ])
        .unwrap(),
    )
    .unwrap();
    let mut s = session();
    s.set_lisp_startup_file(Some(suite_file.clone()));
    assert_eq!(s.lisp_startup_suite().len(), 2, "relative entries ignored and duplicate .. collapsed: {:?}", s.lisp_startup_suite());

    // When `a.lsp` creates a new drawing mid-autoload, `b.lsp` does not run in the new drawing during Drawing1's loop.
    s.lisp_tick();
    assert_eq!(s.docs.len(), 2);
    assert_eq!(to_text(&s.lisp_var("B-COUNT"), true), "nil", "b.lsp stopped after drawing switch");
    s.lisp_tick();
    assert_eq!(to_text(&s.lisp_var("B-COUNT"), true), "1", "new drawing runs b.lsp once on its own autoload");

    // Denied startup-suite.json refusal omits the host settings path.
    let roots = crate::file_access::AutomationRoots::new(Some(&dir.join("sub")), Some(&dir.join("sub"))).unwrap();
    crate::file_access::confine(roots.as_ref(), || {
        let mut s2 = session();
        s2.set_lisp_startup_file(Some(suite_file.clone()));
        let err = s2.lisp_startup_suite_visible().unwrap_err();
        assert!(err.contains("automation"), "{err}");
        assert!(!err.contains(&suite_file.to_string_lossy().to_string()), "host path must not leak: {err}");
    });

    #[cfg(unix)]
    {
        let other = dir.join("other");
        std::fs::create_dir_all(other.join("nested")).unwrap();
        let target_tool = other.join("tool.lsp");
        let base_tool = dir.join("tool.lsp");
        std::fs::write(&target_tool, "(setq which \"other\")").unwrap();
        std::fs::write(&base_tool, "(setq which \"base\")").unwrap();
        std::os::unix::fs::symlink(other.join("nested"), dir.join("link")).unwrap();
        let via_link = dir.join("link").join("..").join("tool.lsp");
        let mut s3 = session();
        let (stored, _) = s3.add_lisp_startup_file(&via_link.to_string_lossy()).unwrap();
        assert_eq!(
            std::path::Path::new(&stored),
            std::fs::canonicalize(&target_tool).unwrap().as_path(),
            "symlink parent normalization preserves target identity"
        );
        // Non-existent intermediate directory + `..` still peels back to `link/..` -> `other/`.
        let via_missing = dir.join("link").join("..").join("missing").join("..").join("future.lsp");
        let (stored_future, _) = s3.add_lisp_startup_file(&via_missing.to_string_lossy()).unwrap();
        assert_eq!(
            std::path::Path::new(&stored_future),
            std::fs::canonicalize(&other).unwrap().join("future.lsp").as_path(),
            "missing tail with .. still follows symlink ancestor"
        );
    }
}
