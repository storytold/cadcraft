//! Visual LISP ActiveX (`vla-`, `vlax-`) for the object model of #2997: identity, names resolved
//! through mapcar and apply, writes through the entmod path (undo, locked layers), erased and
//! released objects, safearrays and variants, and `vlax-for`.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::Linetype;
use serde_json::json;

fn session() -> Session {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 10], [10, 10]] })).unwrap();
    s
}

/// The value of `code` as LISP prints it, or the error text.
fn lisp(s: &mut Session, code: &str) -> Result<String, String> {
    let r = s.execute("lisp", &json!({ "code": code })).map_err(|e| format!("{e}"))?;
    match r["error"].as_str() {
        Some(e) => Err(e.to_string()),
        None => Ok(r["value"].as_str().unwrap_or_default().to_string()),
    }
}

/// `code` is true in LISP (`(T)` or `T`).
fn is_t(s: &mut Session, code: &str) -> bool {
    lisp(s, &format!("(if {code} T nil)")).unwrap_or_else(|e| panic!("{code} raised: {e}")) == "T"
}

/// The first line's entity name, bound to `e`, and the active document bound to `doc`.
const PRELUDE: &str = "(setq e (entlast)) (setq doc (vla-get-ActiveDocument (vlax-get-acad-object)))";

#[test]
fn the_same_entity_is_the_same_object() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq a (vlax-ename->vla-object e)) (setq b (vlax-ename->vla-object e))");
    lisp(&mut s, &code).unwrap();
    assert!(is_t(&mut s, "(eq a b)"));
    assert!(is_t(&mut s, "(equal a b)"));
    // A different entity is a different object.
    lisp(&mut s, "(setq c (vlax-ename->vla-object (entnext nil)))").unwrap();
    assert!(!is_t(&mut s, "(equal a c)"));
}

#[test]
fn objects_work_as_association_keys() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq a (vlax-ename->vla-object e)) (setq tbl (list (cons a \"found\")))");
    lisp(&mut s, &code).unwrap();
    assert!(is_t(&mut s, "(equal (cdr (assoc (vlax-ename->vla-object e) tbl)) \"found\")"));
}

#[test]
fn a_vla_name_works_through_mapcar_and_apply() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq a (vlax-ename->vla-object e))");
    lisp(&mut s, &code).unwrap();
    // mapcar with the name quoted, and the same name through `function`.
    assert!(is_t(&mut s, "(equal (mapcar 'vla-get-Layer (list a)) '(\"0\"))"));
    assert!(is_t(&mut s, "(equal (mapcar (function vla-get-Layer) (list a)) '(\"0\"))"));
    // apply with a put, then the read back through the same routes.
    lisp(&mut s, "(apply 'vla-put-Layer (list a \"WALLS\"))").unwrap();
    assert!(is_t(&mut s, "(equal (apply 'vla-get-Layer (list a)) \"WALLS\")"));
}

#[test]
fn an_unknown_vla_name_is_unbound() {
    let mut s = session();
    // A vla- name is a function, not a variable: boundp (which asks about variables) is nil for it.
    assert!(!is_t(&mut s, "(boundp 'vla-get-Layer)"));
    assert!(lisp(&mut s, "(vla-get-NoSuchThing nil)").unwrap_err().contains("no function definition"));
}

#[test]
fn a_put_is_one_undo_step_as_entmod_is() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq a (vlax-ename->vla-object e)) (vla-put-Layer a \"WALLS\")");
    lisp(&mut s, &code).unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Layer (vlax-ename->vla-object (entlast))) \"WALLS\")"));
    s.execute("undo", &json!({})).unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Layer (vlax-ename->vla-object (entlast))) \"0\")"));
}

#[test]
fn a_locked_layer_refuses_the_write_with_an_error() {
    let mut s = session();
    lisp(&mut s, "(setq e (entlast))").unwrap();
    s.execute("layer.set", &json!({ "name": "0", "locked": true })).unwrap();
    let err = lisp(&mut s, "(vla-put-Color (vlax-ename->vla-object (entlast)) 1)").unwrap_err();
    assert!(err.contains("locked"), "{err}");
    // The drawing is unchanged: the colour is still ByLayer (256).
    assert!(is_t(&mut s, "(equal (vla-get-Color (vlax-ename->vla-object (entlast))) 256)"));
}

#[test]
fn an_erased_entity_reports_erased_and_refuses_a_read() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast))) (entdel (entlast))").unwrap();
    assert!(is_t(&mut s, "(vlax-erased-p o)"));
    let err = lisp(&mut s, "(vla-get-Layer o)").unwrap_err();
    assert!(err.contains("erased"), "{err}");
    let err = lisp(&mut s, "(vla-put-Layer o \"WALLS\")").unwrap_err();
    assert!(err.contains("erased"), "{err}");
}

#[test]
fn a_released_object_refuses_access() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast))) (vlax-release-object o)").unwrap();
    assert!(is_t(&mut s, "(vlax-object-released-p o)"));
    assert!(lisp(&mut s, "(vla-get-Layer o)").unwrap_err().contains("released"));
}

#[test]
fn a_released_reference_leaves_other_references_to_the_entity_usable() {
    let mut s = session();
    // The case the review found: release one reference, then ask for the entity again.
    lisp(&mut s, "(setq e (entlast) o (vlax-ename->vla-object e)) (vlax-release-object o)").unwrap();
    lisp(&mut s, "(setq o2 (vlax-ename->vla-object e))").unwrap();
    assert!(is_t(&mut s, "(vlax-object-released-p o)"));
    assert!(is_t(&mut s, "(null (vlax-object-released-p o2))"));
    assert!(is_t(&mut s, "(equal (vla-get-Layer o2) \"0\")"));
    // The released reference still refuses; the new one is not affected by it.
    assert!(lisp(&mut s, "(vla-get-Layer o)").unwrap_err().contains("released"));
    // The two references are the same object for `equal`, and a third one is independent too.
    assert!(is_t(&mut s, "(equal o2 (vlax-ename->vla-object e))"));
    lisp(&mut s, "(setq o3 (vlax-ename->vla-object e)) (vlax-release-object o2)").unwrap();
    assert!(is_t(&mut s, "(null (vlax-object-released-p o3))"));
    assert!(is_t(&mut s, "(equal (vla-get-Layer o3) \"0\")"));
    // Every way to get an object makes a fresh reference: through the ObjectID and through a
    // collection too (the document's ModelSpace item and a vlax-for pass).
    lisp(&mut s, "(setq doc (vla-get-ActiveDocument (vlax-get-acad-object)) id (vla-get-ObjectID o3)) (vlax-release-object o3)").unwrap();
    lisp(&mut s, "(setq o4 (vla-ObjectIDToObject doc id))").unwrap();
    assert!(is_t(&mut s, "(null (vlax-object-released-p o4))"));
    assert!(is_t(&mut s, "(equal (vla-get-Layer o4) \"0\")"));
    lisp(&mut s, "(vlax-release-object o4) (setq ms (vla-get-ModelSpace doc) n 0)").unwrap();
    lisp(&mut s, "(vlax-for item ms (vlax-release-object item))").unwrap();
    lisp(&mut s, "(setq o5 (vla-Item ms 0))").unwrap();
    assert!(is_t(&mut s, "(null (vlax-object-released-p o5))"));
    assert!(is_t(&mut s, "(equal (vla-get-Layer o5) \"0\")"));
}

#[test]
fn a_bare_property_name_is_not_a_function() {
    let mut s = session();
    lisp(&mut s, "(setq a (vlax-ename->vla-object (entlast)))").unwrap();
    // A property is read with vla-get-X; a bare vla-X name is only a method name.
    assert!(lisp(&mut s, "(vla-layer a)").unwrap_err().contains("no function definition"));
    assert!(is_t(&mut s, "(equal (vla-get-Layer a) \"0\")"));
}

#[test]
fn numeric_safearrays_fill_with_zero_for_every_numeric_type() {
    let mut s = session();
    // Each numeric VARIANT type (vlax-vbInteger, vlax-vbDouble) fills with zero, of its own kind.
    assert!(is_t(
        &mut s,
        "(equal (mapcar '(lambda (x) (and (= (type x) 'INT) (= x 0))) (vlax-safearray->list (vlax-make-safearray vlax-vbinteger '(0 . 2)))) '(T T T))"
    ));
    assert!(is_t(
        &mut s,
        "(equal (mapcar '(lambda (x) (and (= (type x) 'REAL) (= x 0.0))) (vlax-safearray->list (vlax-make-safearray vlax-vbdouble '(0 . 2)))) '(T T T))"
    ));
    // The other installed types: a string array is empty strings, objects and variants are nil.
    assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-make-safearray vlax-vbstring '(0 . 1))) '(\"\" \"\"))"));
    assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-make-safearray vlax-vbobject '(0 . 1))) '(nil nil))"));
    assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-make-safearray vlax-vbvariant '(0 . 1))) '(nil nil))"));
}

#[test]
fn a_second_dimension_is_refused() {
    let mut s = session();
    // Only one-dimensional safearrays are supported, as the docs say: refused, not half-made.
    let err = lisp(&mut s, "(vlax-make-safearray vlax-vbdouble '((0 . 1) (0 . 1)))").unwrap_err();
    assert!(err.contains("one-dimensional"), "{err}");
    assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-make-safearray vlax-vbdouble '(0 . 1))) '(0.0 0.0))"));
}

#[test]
fn a_safearray_cannot_hold_a_function_that_holds_it() {
    let mut s = session();
    lisp(&mut s, "(setq sa (vlax-make-safearray vlax-vbvariant '(0 . 0)))").unwrap();
    // A function whose body holds the array would make a cycle that nothing frees.
    let err = lisp(&mut s, "(vlax-safearray-put-element sa 0 (eval (list 'function (list 'lambda nil (list 'quote sa)))))").unwrap_err();
    assert!(err.contains("cannot hold itself"), "{err}");
    // The same function over something else is fine.
    lisp(&mut s, "(vlax-safearray-put-element sa 0 (eval (list 'function (list 'lambda nil (list 'quote 5)))))").unwrap();
}

#[test]
fn a_fill_is_checked_as_one_value_within_one_budget() {
    let mut s = session();
    // Three distinct arrays of 400,000 elements (1.2 million nodes together) are more than one check
    // may walk; two (800,000) are not. Checking each element on its own would let all three through.
    let code = "(setq a (vlax-make-safearray vlax-vbdouble '(0 . 399999)) b (vlax-make-safearray vlax-vbdouble '(0 . 399999)) c (vlax-make-safearray vlax-vbdouble '(0 . 399999)))";
    lisp(&mut s, code).unwrap();
    lisp(&mut s, "(setq t2 (vlax-make-safearray vlax-vbvariant '(0 . 1)) t3 (vlax-make-safearray vlax-vbvariant '(0 . 2)))").unwrap();
    lisp(&mut s, "(vlax-safearray-fill t2 (list a b))").unwrap();
    let err = lisp(&mut s, "(vlax-safearray-fill t3 (list a b c))").unwrap_err();
    assert!(err.contains("too large to check"), "{err}");
}

#[test]
fn an_object_id_belongs_to_the_drawing_it_was_given_for() {
    let mut s = session();
    let handle = lisp(&mut s, "(vla-get-Handle (vlax-ename->vla-object (entlast)))").unwrap();
    let id = lisp(&mut s, "(vla-get-ObjectID (vlax-ename->vla-object (entlast)))").unwrap();
    // A second drawing whose last entity has the same handle.
    s.execute("new", &json!({})).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 10], [10, 10]] })).unwrap();
    assert_eq!(lisp(&mut s, "(vla-get-Handle (vlax-ename->vla-object (entlast)))").unwrap(), handle, "the two entities share a handle");
    let err = lisp(&mut s, &format!("(vla-ObjectIDToObject (vla-get-ActiveDocument (vlax-get-acad-object)) {id})")).unwrap_err();
    assert!(err.contains("no object has ObjectID"), "{err}");
}

#[test]
fn an_unknown_safearray_type_is_refused() {
    let mut s = session();
    // A type code the subset does not have is an error, not an array of nil.
    let err = lisp(&mut s, "(vlax-make-safearray 99 '(0 . 1))").unwrap_err();
    assert!(err.contains("invalid safearray type"), "{err}");
}

#[test]
fn the_document_object_id_round_trips() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq a (vlax-ename->vla-object e))");
    lisp(&mut s, &code).unwrap();
    assert!(is_t(&mut s, "(eq (vla-ObjectIDToObject doc (vla-get-ObjectID a)) a)"));
    assert!(is_t(&mut s, "(equal (vla-ObjectIDToObject doc (vla-get-ObjectID a)) a)"));
}

#[test]
fn a_point_property_is_a_variant_of_three_doubles() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq a (vlax-ename->vla-object e))");
    lisp(&mut s, &code).unwrap();
    // The entity is the second line, from (0,10) to (10,10).
    assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-variant-value (vla-get-StartPoint a))) '(0.0 10.0 0.0) 1e-9)"));
    assert!(is_t(&mut s, "(equal (car (vlax-safearray->list (vlax-variant-value (vla-get-EndPoint a)))) 10.0 1e-9)"));
    // A put takes the same variant back, and changes the entity.
    lisp(&mut s, "(vla-put-EndPoint a (vlax-3d-point 20 0 0))").unwrap();
    assert!(is_t(&mut s, "(equal (car (vlax-safearray->list (vlax-variant-value (vla-get-EndPoint a)))) 20.0 1e-9)"));
}

#[test]
fn safearrays_fill_and_read_back_in_order() {
    let mut s = session();
    let sa = "(setq sa (vlax-make-safearray vlax-vbDouble '(0 . 2)))";
    lisp(&mut s, sa).unwrap();
    lisp(&mut s, "(vlax-safearray-fill sa '(1.5 2.5 3.5))").unwrap();
    assert!(is_t(&mut s, "(equal (vlax-safearray->list sa) '(1.5 2.5 3.5) 1e-9)"));
    assert!(is_t(&mut s, "(equal (vlax-safearray-get-u-bound sa 1) 2)"));
    assert!(is_t(&mut s, "(equal (vlax-safearray-get-l-bound sa 1) 0)"));
    // A list of the wrong length is refused, and the array is unchanged.
    assert!(lisp(&mut s, "(vlax-safearray-fill sa '(1.0 2.0))").is_err());
    assert!(is_t(&mut s, "(equal (vlax-safearray->list sa) '(1.5 2.5 3.5) 1e-9)"));
}

#[test]
fn a_variant_wraps_a_value() {
    let mut s = session();
    assert!(is_t(&mut s, "(equal (vlax-variant-value (vlax-make-variant 42)) 42)"));
}

#[test]
fn vlax_for_visits_every_entity_of_model_space() {
    let mut s = session();
    let code = "(setq ms (vla-get-ModelSpace (vla-get-ActiveDocument (vlax-get-acad-object)))) \
                (setq n 0) (vlax-for x ms (setq n (1+ n))) (= n (vla-get-Count ms))";
    assert_eq!(lisp(&mut s, code).unwrap(), "T");
    assert!(is_t(&mut s, "(> (vla-get-Count ms) 1)"));
}

#[test]
fn an_item_of_a_collection_is_an_object_of_the_drawing() {
    let mut s = session();
    let code = "(setq ms (vla-get-ModelSpace (vla-get-ActiveDocument (vlax-get-acad-object)))) (vla-item ms 0)";
    let first = lisp(&mut s, code).unwrap();
    assert!(first.starts_with("#<VLA-OBJECT"), "{first}");
    assert!(is_t(&mut s, "(equal (vlax-vla-object->ename (vla-item ms 0)) (entnext nil))"));
}

#[test]
fn regen_is_a_document_method() {
    let mut s = session();
    assert!(lisp(&mut s, "(vla-regen (vla-get-ActiveDocument (vlax-get-acad-object)) 1)").is_ok());
    assert!(is_t(&mut s, "(vlax-method-applicable-p (vla-get-ActiveDocument (vlax-get-acad-object)) 'Regen)"));
}

#[test]
fn a_property_of_another_kind_is_not_available() {
    // A LINE's group 10 is its start point, not a centre: Center is not a property of a line.
    let mut s = session();
    lisp(&mut s, "(setq a (vlax-ename->vla-object (entlast)))").unwrap();
    let err = lisp(&mut s, "(vla-get-Center a)").unwrap_err();
    assert!(err.contains("not available"), "{err}");
    assert!(!is_t(&mut s, "(vlax-property-available-p a 'Center)"));
    assert!(is_t(&mut s, "(vlax-property-available-p a 'StartPoint)"));
    // A put of a property the line lacks is refused and the line keeps its start point.
    assert!(lisp(&mut s, "(vla-put-Center a (vlax-3d-point 5 5 0))").is_err());
    assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-variant-value (vla-get-StartPoint a))) '(0.0 10.0 0.0) 1e-9)"));
}

#[test]
fn a_colour_written_through_vla_is_read_back_by_vla_and_entget() {
    // The line is ByLayer at first: no (62 . n) group in its list.
    let mut s = session();
    lisp(&mut s, "(setq e (entlast))").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Color (vlax-ename->vla-object e)) 256)"));
    assert!(is_t(&mut s, "(null (assoc 62 (entget e)))"));
    lisp(&mut s, "(vla-put-Color (vlax-ename->vla-object e) 1)").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Color (vlax-ename->vla-object e)) 1)"));
    assert!(is_t(&mut s, "(equal (cdr (assoc 62 (entget e))) 1)"));
    // A second write replaces the group in place: exactly one (62 . n) remains.
    lisp(&mut s, "(vla-put-Color (vlax-ename->vla-object e) 3)").unwrap();
    assert!(is_t(&mut s, "(equal (cdr (assoc 62 (entget e))) 3)"));
    assert!(is_t(&mut s, "(= 1 (length (vl-remove-if-not (function (lambda (p) (= (car p) 62))) (entget e))))"));
}

#[test]
fn a_linetype_written_through_vla_is_read_back_by_vla_and_entget() {
    let mut s = session();
    s.doc_mut().unwrap().linetypes.push(Linetype::simple("DASHED", "", &[0.5, -0.25]));
    lisp(&mut s, "(setq e (entlast))").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Linetype (vlax-ename->vla-object e)) \"BYLAYER\")"));
    lisp(&mut s, "(vla-put-Linetype (vlax-ename->vla-object e) \"DASHED\")").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Linetype (vlax-ename->vla-object e)) \"DASHED\")"));
    assert!(is_t(&mut s, "(equal (cdr (assoc 6 (entget e))) \"DASHED\")"));
}

#[test]
fn paper_space_is_the_active_layouts_entities() {
    let mut s = session();
    s.execute("layout.new", &json!({ "name": "Sheet1", "viewport": false })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet1" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    s.execute("layout.new", &json!({ "name": "Sheet2", "viewport": false })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet2" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 5], [5, 5]] })).unwrap();
    lisp(&mut s, "(setq doc (vla-get-ActiveDocument (vlax-get-acad-object))) (setq e2 (entlast))").unwrap();
    // Sheet2 is active: its two lines are PaperSpace, and the model's two lines are not.
    assert!(is_t(&mut s, "(= (vla-get-Count (vla-get-PaperSpace doc)) 2)"));
    assert!(is_t(&mut s, "(= (vla-get-Count (vla-get-ModelSpace doc)) 2)"));
    assert!(is_t(&mut s, "(= (vla-get-OwnerID (vlax-ename->vla-object e2)) (vla-get-ObjectID (vla-get-PaperSpace doc)))"));
    // Model entities are owned by ModelSpace, not PaperSpace.
    assert!(is_t(&mut s, "(= (vla-get-OwnerID (vla-item (vla-get-ModelSpace doc) 0)) (vla-get-ObjectID (vla-get-ModelSpace doc)))"));
    // Switch to Sheet1: PaperSpace is now Sheet1's one line, and Sheet2's line has no owner here.
    s.execute("layout.set", &json!({ "name": "Sheet1" })).unwrap();
    assert!(is_t(&mut s, "(= (vla-get-Count (vla-get-PaperSpace doc)) 1)"));
    let err = lisp(&mut s, "(vla-get-OwnerID (vlax-ename->vla-object e2))").unwrap_err();
    assert!(err.contains("not the current one"), "{err}");
}

#[test]
fn a_safearray_cannot_hold_itself() {
    let mut s = session();
    lisp(&mut s, "(setq sa (vlax-make-safearray 5 '(0 . 2))) (setq sb (vlax-make-safearray 5 '(0 . 2)))").unwrap();
    // Directly, through a variant, through a fill, and through a second array: each would make a cycle.
    assert!(lisp(&mut s, "(vlax-safearray-put-element sa 0 sa)").unwrap_err().contains("cannot hold itself"));
    assert!(lisp(&mut s, "(vlax-safearray-put-element sa 0 (vlax-make-variant sa))").unwrap_err().contains("cannot hold itself"));
    assert!(lisp(&mut s, "(vlax-safearray-fill sa (list 1 sa 3))").unwrap_err().contains("cannot hold itself"));
    lisp(&mut s, "(vlax-safearray-put-element sa 0 sb)").unwrap();
    assert!(lisp(&mut s, "(vlax-safearray-put-element sb 0 sa)").unwrap_err().contains("cannot hold itself"));
    // The arrays are unchanged by the refused writes and still work.
    lisp(&mut s, "(vlax-safearray-put-element sa 1 7)").unwrap();
    assert!(is_t(&mut s, "(= (vlax-safearray-get-element sa 1) 7)"));
    assert!(is_t(&mut s, "(equal (vlax-safearray-get-element sb 0) 0.0)"));
}

#[test]
fn availability_follows_erased_and_released_objects() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast))) (setq p (vlax-ename->vla-object (entnext nil)))").unwrap();
    assert!(is_t(&mut s, "(vlax-property-available-p o 'Layer)"));
    lisp(&mut s, "(vlax-release-object p)").unwrap();
    assert!(!is_t(&mut s, "(vlax-property-available-p p 'Layer)"));
    lisp(&mut s, "(entdel (entlast))").unwrap();
    assert!(!is_t(&mut s, "(vlax-property-available-p o 'Layer)"));
}

#[test]
fn an_erased_entitys_object_id_no_longer_resolves() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq a (vlax-ename->vla-object e)) (setq id (vla-get-ObjectID a)) (entdel e)");
    lisp(&mut s, &code).unwrap();
    let err = lisp(&mut s, "(vla-ObjectIDToObject doc id)").unwrap_err();
    assert!(err.contains("no object has ObjectID"), "{err}");
}

#[test]
fn a_collection_lists_its_entities_in_drawing_order() {
    let mut s = session();
    let code = "(setq ms (vla-get-ModelSpace (vla-get-ActiveDocument (vlax-get-acad-object)))) (setq names nil) \
                (vlax-for x ms (setq names (cons (vlax-vla-object->ename x) names))) \
                (equal (reverse names) (list (entnext nil) (entlast)))";
    assert_eq!(lisp(&mut s, code).unwrap(), "T");
}

#[test]
fn type_information_and_applicable_methods_are_reported_by_kind() {
    let mut s = session();
    let code = format!("{PRELUDE} (setq ms (vla-get-ModelSpace doc)) (setq o (vlax-ename->vla-object e))");
    lisp(&mut s, &code).unwrap();
    assert!(is_t(&mut s, "(vlax-typeinfo-available-p o)"));
    assert!(!is_t(&mut s, "(vlax-typeinfo-available-p (vlax-make-variant 1))"));
    assert!(is_t(&mut s, "(vlax-method-applicable-p ms 'Item)"));
    assert!(!is_t(&mut s, "(vlax-method-applicable-p o 'Item)"));
}

#[test]
fn safearray_bounds_are_enforced() {
    let mut s = session();
    lisp(&mut s, "(setq sa (vlax-make-safearray vlax-vbdouble '(2 . 4)))").unwrap();
    assert!(lisp(&mut s, "(vlax-safearray-get-element sa 1)").unwrap_err().contains("index 1 is out of range"));
    assert!(lisp(&mut s, "(vlax-safearray-get-element sa 5)").unwrap_err().contains("out of range"));
    assert!(is_t(&mut s, "(= (vlax-safearray-get-element sa 2) 0.0)"));
    assert!(lisp(&mut s, "(vlax-make-safearray vlax-vbdouble '(5 . 2))").unwrap_err().contains("below its lower bound"));
    assert!(lisp(&mut s, "(vlax-safearray-fill sa '(1.0 2.0))").unwrap_err().contains("3 elements"));
}

#[test]
fn only_writable_properties_can_be_put() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast))) (setq ms (vla-get-ModelSpace (vla-get-ActiveDocument (vlax-get-acad-object))))")
        .unwrap();
    assert!(lisp(&mut s, "(vla-put-Handle o \"1\")").unwrap_err().contains("no function definition"));
    assert!(lisp(&mut s, "(vla-put-Count ms 3)").unwrap_err().contains("no function definition"));
    // A value of the wrong kind is refused with the kind's error, before the drawing is touched.
    assert!(lisp(&mut s, "(vla-put-Layer o 5)").unwrap_err().contains("stringp"));
    assert!(lisp(&mut s, "(vla-put-Color o \"red\")").unwrap_err().contains("fixp"));
}

#[test]
fn model_space_and_paper_space_are_different_objects() {
    let mut s = session();
    lisp(&mut s, "(setq doc (vla-get-ActiveDocument (vlax-get-acad-object)))").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-ModelSpace doc) (vla-get-ModelSpace doc))"));
    assert!(!is_t(&mut s, "(equal (vla-get-ModelSpace doc) (vla-get-PaperSpace doc))"));
}

#[test]
fn layer_and_linetype_names_ignore_case_and_a_new_colour_replaces_a_true_colour() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast)))").unwrap();
    lisp(&mut s, "(vla-put-Linetype o \"ByLayer\")").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Linetype o) \"BYLAYER\")"));
    lisp(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 5 0) (420 . 16711680))) (setq t1 (vlax-ename->vla-object (entlast)))").unwrap();
    lisp(&mut s, "(vla-put-Color t1 3)").unwrap();
    assert!(is_t(&mut s, "(= (vla-get-Color t1) 3)"));
    assert!(!is_t(&mut s, "(assoc 420 (entget (vlax-vla-object->ename t1)))"));
}

#[test]
fn availability_for_change_needs_a_writable_property() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast)))").unwrap();
    assert!(is_t(&mut s, "(vlax-property-available-p o 'Handle)"));
    assert!(!is_t(&mut s, "(vlax-property-available-p o 'Handle T)"));
    assert!(is_t(&mut s, "(vlax-property-available-p o 'Layer T)"));
}

#[test]
fn paper_space_stays_on_the_displayed_layout_inside_a_viewport() {
    let mut s = session();
    s.execute("layout.new", &json!({ "name": "Sheet1", "viewport": true })).unwrap();
    s.execute("layout.new", &json!({ "name": "Sheet2", "viewport": true })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet2" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 5], [5, 5]] })).unwrap();
    lisp(&mut s, "(setq doc (vla-get-ActiveDocument (vlax-get-acad-object)))").unwrap();
    let before = lisp(&mut s, "(vla-get-Count (vla-get-PaperSpace doc))").unwrap();
    // Working in a viewport edits model space, but the tab shown is still Sheet2.
    s.execute("mspace", &json!({})).unwrap();
    assert_eq!(lisp(&mut s, "(vla-get-Count (vla-get-PaperSpace doc))").unwrap(), before);
}

#[test]
fn a_value_the_drawing_would_change_is_refused_before_the_entity_is_touched() {
    let mut s = session();
    lisp(&mut s, "(entmake '((0 . \"CIRCLE\") (10 5 0 0) (40 . 2.0))) (setq c (vlax-ename->vla-object (entlast))) (setq o (vlax-ename->vla-object (entnext nil)))").unwrap();
    // A negative or zero radius, an out-of-range colour: refused, and the circle and line are as they were.
    assert!(lisp(&mut s, "(vla-put-Radius c -5)").unwrap_err().contains("above zero"));
    assert!(lisp(&mut s, "(vla-put-Radius c 0)").unwrap_err().contains("above zero"));
    assert!(is_t(&mut s, "(= (vla-get-Radius c) 2.0)"));
    assert!(lisp(&mut s, "(vla-put-Color o 65537)").unwrap_err().contains("0 to 256"));
    assert!(lisp(&mut s, "(vla-put-Color o -1)").unwrap_err().contains("0 to 256"));
    assert!(is_t(&mut s, "(= (vla-get-Color o) 256)"));
    assert!(lisp(&mut s, "(vla-put-Radius c (/ 1.0e200 1.0e-200))").is_err());
    assert!(is_t(&mut s, "(= (vla-get-Radius c) 2.0)"));
}

#[test]
fn a_point_that_is_not_finite_is_refused_before_the_entity_is_touched() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entnext nil)))").unwrap();
    let err = lisp(&mut s, "(vla-put-EndPoint o (list 1.0 (/ 1.0e200 1.0e-200) 0.0))").unwrap_err();
    assert!(err.contains("finite"), "{err}");
    assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-variant-value (vla-get-EndPoint o))) '(10.0 0.0 0.0))"));
}

#[test]
fn a_dropped_property_is_an_unknown_one() {
    let mut s = session();
    lisp(&mut s, "(entmake '((0 . \"TEXT\") (10 0 0 0) (40 . 2.5) (1 . \"hi\"))) (setq tx (vlax-ename->vla-object (entlast)))").unwrap();
    lisp(&mut s, "(entmake '((0 . \"CIRCLE\") (10 5 5 0) (40 . 2.0))) (setq c (vlax-ename->vla-object (entlast)))").unwrap();
    let before = lisp(&mut s, "(entget (vlax-vla-object->ename tx))").unwrap();
    for name in ["Rotation", "Thickness", "Normal"] {
        // As a function name, as a generic get, as a generic put and as an availability question: the
        // same answer as for a name that is no property, and the entity is untouched.
        let bogus = "Bogus";
        let get = lisp(&mut s, &format!("(vlax-get-property tx '{name})")).unwrap_err();
        let get_bogus = lisp(&mut s, &format!("(vlax-get-property tx '{bogus})")).unwrap_err();
        assert_eq!(get.to_uppercase().replace(&name.to_uppercase(), "X"), get_bogus.to_uppercase().replace(&bogus.to_uppercase(), "X"));
        let put = lisp(&mut s, &format!("(vlax-put-property tx '{name} 1.0)")).unwrap_err();
        let put_bogus = lisp(&mut s, &format!("(vlax-put-property tx '{bogus} 1.0)")).unwrap_err();
        assert_eq!(put.to_uppercase().replace(&name.to_uppercase(), "X"), put_bogus.to_uppercase().replace(&bogus.to_uppercase(), "X"));
        assert!(lisp(&mut s, &format!("(vla-get-{name} tx)")).unwrap_err().contains("no function definition"));
        assert!(lisp(&mut s, &format!("(vla-put-{name} tx 1.0)")).unwrap_err().contains("no function definition"));
        assert!(!is_t(&mut s, &format!("(vlax-property-available-p tx '{name})")));
        assert!(!is_t(&mut s, &format!("(vlax-property-available-p c '{name})")));
    }
    assert_eq!(lisp(&mut s, "(entget (vlax-vla-object->ename tx))").unwrap(), before);
}

#[test]
fn a_texts_string_is_a_property_and_an_mtexts_is_not() {
    let mut s = session();
    lisp(&mut s, "(entmake '((0 . \"TEXT\") (10 0 0 0) (40 . 2.5) (1 . \"hi\"))) (setq tx (vlax-ename->vla-object (entlast)))").unwrap();
    lisp(&mut s, "(entmake '((0 . \"MTEXT\") (10 0 0 0) (40 . 2.5) (1 . \"x\"))) (setq m (vlax-ename->vla-object (entlast)))").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-TextString tx) \"hi\")"));
    lisp(&mut s, "(vla-put-TextString tx \"a^b\")").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-TextString tx) \"a^b\")"));
    assert!(!is_t(&mut s, "(vlax-property-available-p m 'TextString)"));
    let before = lisp(&mut s, "(entget (vlax-vla-object->ename m))").unwrap();
    assert!(lisp(&mut s, "(vla-get-TextString m)").unwrap_err().contains("not available"));
    assert!(lisp(&mut s, "(vla-put-TextString m \"y\")").unwrap_err().contains("not available"));
    assert_eq!(lisp(&mut s, "(entget (vlax-vla-object->ename m))").unwrap(), before);
}

#[test]
fn a_height_the_reader_would_change_is_refused() {
    let mut s = session();
    lisp(&mut s, "(entmake '((0 . \"TEXT\") (10 0 0 0) (40 . 2.5) (1 . \"hi\"))) (setq tx (vlax-ename->vla-object (entlast)))").unwrap();
    let err = lisp(&mut s, "(vla-put-Height tx 1.0e-12)").unwrap_err();
    assert!(err.contains("at least"), "{err}");
    assert!(is_t(&mut s, "(= (vla-get-Height tx) 2.5)"));
    lisp(&mut s, "(vla-put-Height tx 1.0e-6)").unwrap();
    assert!(is_t(&mut s, "(= (vla-get-Height tx) 1.0e-6)"));
}

#[test]
fn an_entity_in_a_block_definition_is_in_the_drawing() {
    let mut s = session();
    lisp(
        &mut s,
        "(entmake '((0 . \"BLOCK\") (2 . \"B\") (70 . 0) (10 0.0 0.0 0.0))) (entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0))) (entmake '((0 . \"ENDBLK\"))) \
         (setq be (cdr (assoc -2 (tblsearch \"BLOCK\" \"B\"))))",
    )
    .unwrap();
    assert!(!is_t(&mut s, "(vlax-erased-p be)"));
    lisp(&mut s, "(setq bo (vlax-ename->vla-object be))").unwrap();
    assert!(is_t(&mut s, "(vlax-property-available-p bo 'Layer)"));
    assert!(is_t(&mut s, "(equal (vla-get-Layer bo) \"0\")"));
    // It is owned by a block definition, which this subset has no collection for.
    let err = lisp(&mut s, "(vla-get-OwnerID bo)").unwrap_err();
    assert!(err.contains("block definition"), "{err}");
    // A put cannot change it (entmod reaches model space and layouts only), and says why.
    let err = lisp(&mut s, "(vla-put-Layer bo \"X\")").unwrap_err();
    assert!(err.contains("block definition"), "{err}");
    assert!(is_t(&mut s, "(equal (vla-get-Layer bo) \"0\")"));
}

#[test]
fn a_linetype_the_drawing_lacks_and_an_empty_layer_name_are_refused() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast)))").unwrap();
    let err = lisp(&mut s, "(vla-put-Linetype o \"NOSUCH\")").unwrap_err();
    assert!(err.contains("not loaded"), "{err}");
    assert!(lisp(&mut s, "(vla-put-Layer o \"\")").unwrap_err().contains("needs a name"));
    // The built-in names still work, and the entity is as it was.
    lisp(&mut s, "(vla-put-Linetype o \"ByBlock\")").unwrap();
    lisp(&mut s, "(vla-put-Linetype o \"BYLAYER\")").unwrap();
    assert!(is_t(&mut s, "(equal (vla-get-Layer o) \"0\")"));
    assert!(is_t(&mut s, "(equal (vla-get-Linetype o) \"BYLAYER\")"));
}

/// An annotative text keeps its scales and the positions it has at them when a layer is put through
/// the object model (the entity list cannot express them), and when it goes through entmod.
#[test]
fn a_put_keeps_the_annotation_scales_and_positions() {
    let mut s = session();
    s.execute("style", &json!({ "name": "Notes", "annotative": true, "current": true })).unwrap();
    let r = s.execute("text", &json!({ "at": [0, 0], "text": "NOTE", "height": 0.25 })).unwrap();
    let h = cadcraft_engine::doc::Handle::parse_hex(r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap()).unwrap();
    s.execute("setvar", &json!({ "name": "CANNOSCALE", "value": "1:50" })).unwrap();
    s.execute("objectscale", &json!({ "handles": [h.hex()], "add": "1:50" })).unwrap();
    s.execute("grip.move", &json!({ "handle": h.hex(), "index": 0, "to": [5, 5] })).unwrap();
    let (scales, moves) = {
        let e = s.doc().unwrap().entity(h).unwrap().clone();
        (e.common.anno_scales.len(), e.common.anno_moves.len())
    };
    assert!(scales >= 2 && moves >= 1, "{scales} {moves}");
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast))) (vla-put-Layer o \"Notes\")").unwrap();
    let e = s.doc().unwrap().entity(h).unwrap().clone();
    assert_eq!(e.common.layer, "Notes");
    assert_eq!((e.common.anno_scales.len(), e.common.anno_moves.len()), (scales, moves), "the put dropped the scales");
    lisp(&mut s, "(entmod (subst (cons 8 \"Other\") (assoc 8 (entget (entlast))) (entget (entlast))))").unwrap();
    let e = s.doc().unwrap().entity(h).unwrap().clone();
    assert_eq!(e.common.layer, "Other");
    assert_eq!((e.common.anno_scales.len(), e.common.anno_moves.len()), (scales, moves), "entmod dropped the scales");
}

/// A paper space ObjectID saved for one layout is that layout's: after a switch it does not resolve
/// to the PaperSpace of another layout, and the other layout's OwnerID is a different number.
#[test]
fn a_saved_paper_space_id_belongs_to_its_layout() {
    let mut s = session();
    s.execute("layout.new", &json!({ "name": "Sheet1", "viewport": false })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet1" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    lisp(&mut s, "(setq doc (vla-get-ActiveDocument (vlax-get-acad-object))) (setq owner1 (vla-get-OwnerID (vlax-ename->vla-object (entlast))))")
        .unwrap();
    s.execute("layout.new", &json!({ "name": "Sheet2", "viewport": false })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet2" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 7], [5, 7]] })).unwrap();
    lisp(&mut s, "(setq owner2 (vla-get-OwnerID (vlax-ename->vla-object (entlast))))").unwrap();
    assert!(!is_t(&mut s, "(= owner1 owner2)"), "two layouts share one ObjectID");
    // Sheet2 is current: its ID is the PaperSpace, Sheet1's is not.
    assert!(is_t(&mut s, "(equal (vla-ObjectIDToObject doc owner2) (vla-get-PaperSpace doc))"));
    assert!(lisp(&mut s, "(vla-ObjectIDToObject doc owner1)").unwrap_err().contains("not the current one"));
    s.execute("layout.set", &json!({ "name": "Sheet1" })).unwrap();
    assert!(is_t(&mut s, "(equal (vla-ObjectIDToObject doc owner1) (vla-get-PaperSpace doc))"));
    assert!(lisp(&mut s, "(vla-ObjectIDToObject doc owner2)").unwrap_err().contains("not the current one"));
}

/// A property reported available can be read, and one reported changeable can be put.
#[test]
fn availability_matches_what_a_read_and_a_put_do() {
    let mut s = session();
    lisp(
        &mut s,
        "(entmake '((0 . \"BLOCK\") (2 . \"B\") (70 . 0) (10 0.0 0.0 0.0))) (entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 0.0 0.0))) (entmake '((0 . \"ENDBLK\"))) \
         (setq bo (vlax-ename->vla-object (cdr (assoc -2 (tblsearch \"BLOCK\" \"B\")))))",
    )
    .unwrap();
    // OwnerID of a block definition's entity cannot be read, so it is not available.
    assert!(lisp(&mut s, "(vla-get-OwnerID bo)").is_err());
    assert!(!is_t(&mut s, "(vlax-property-available-p bo 'OwnerID)"));
    // Nor can it be changed: Layer reads, but is not changeable.
    assert!(is_t(&mut s, "(vlax-property-available-p bo 'Layer)"));
    assert!(!is_t(&mut s, "(vlax-property-available-p bo 'Layer T)"));
    assert!(lisp(&mut s, "(vla-put-Layer bo \"X\")").is_err());
    // An entity of a layout that is not current has no readable OwnerID either.
    s.execute("layout.new", &json!({ "name": "Sheet1", "viewport": false })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet1" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap();
    lisp(&mut s, "(setq po (vlax-ename->vla-object (entlast)))").unwrap();
    assert!(is_t(&mut s, "(vlax-property-available-p po 'OwnerID)"));
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    assert!(lisp(&mut s, "(vla-get-OwnerID po)").is_err());
    assert!(!is_t(&mut s, "(vlax-property-available-p po 'OwnerID)"));
}

/// An improper list is not a point, however its last cell reads.
#[test]
fn a_dotted_list_is_not_a_point() {
    let mut s = session();
    lisp(&mut s, "(entmake '((0 . \"CIRCLE\") (10 0 0 0) (40 . 1.0))) (setq c (vlax-ename->vla-object (entlast)))").unwrap();
    assert!(lisp(&mut s, "(vla-put-Center c '(1.0 2.0 . 3.0))").is_err());
    assert!(is_t(&mut s, "(equal (cdr (assoc 10 (entget (entlast)))) '(0.0 0.0 0.0))"));
    lisp(&mut s, "(vla-put-Center c '(1.0 2.0 3.0))").unwrap();
}

/// A put never leaves an entity half changed: a dimension's overrides survive it (or the put is
/// refused), and a justified text's own insertion point is either moved or left where it was.
#[test]
fn a_put_loses_nothing_and_a_refused_one_changes_nothing() {
    let mut s = session();
    s.script("dimlinear 0,0 10,0 5,-3\n").unwrap();
    let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, cadcraft_engine::doc::EntityKind::Dimension(_))).unwrap().handle;
    s.execute("properties.set", &json!({ "handles": [h.hex()], "textHeight": 5.0 })).unwrap();
    let kept = |s: &Session| match &s.doc().unwrap().entity(h).unwrap().kind {
        cadcraft_engine::doc::EntityKind::Dimension(d) => d.overrides.contains_key("textHeight"),
        _ => false,
    };
    assert!(kept(&s));
    lisp(&mut s, &format!("(setq d (vlax-ename->vla-object (handent \"{}\")))", h.hex())).unwrap();
    let r = lisp(&mut s, "(vla-put-Layer d \"Dims\")");
    assert!(kept(&s), "a put on a dimension dropped its overrides: {r:?}");
    // A justified text: group 11 places it, and the writer derives group 10 from it.
    lisp(
        &mut s,
        "(entmake '((0 . \"TEXT\") (10 0.0 0.0 0.0) (11 5.0 5.0 0.0) (40 . 2.5) (1 . \"hi\") (72 . 1))) (setq tx (vlax-ename->vla-object (entlast)))",
    )
    .unwrap();
    let before = lisp(&mut s, "(entget (entlast))").unwrap();
    match lisp(&mut s, "(vla-put-InsertionPoint tx (vlax-3d-point 100.0 100.0 0.0))") {
        Err(_) => assert_eq!(lisp(&mut s, "(entget (entlast))").unwrap(), before, "a refused put changed the text"),
        Ok(_) => assert!(is_t(&mut s, "(equal (vlax-safearray->list (vlax-variant-value (vla-get-InsertionPoint tx))) '(100.0 100.0 0.0))")),
    }
}

/// A layer name the drawing would not accept is refused, as `layer.new` does, and nothing changes.
#[test]
fn a_layer_name_the_drawing_refuses_is_refused() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast)))").unwrap();
    for name in ["A*B", "a<b", "x?y"] {
        assert!(lisp(&mut s, &format!("(vla-put-Layer o \"{name}\")")).is_err(), "{name}");
    }
    assert!(is_t(&mut s, "(equal (vla-get-Layer o) \"0\")"));
    lisp(&mut s, "(vla-put-Layer o \"Walls_1\")").unwrap();
}

/// An associative hatch keeps its links to its boundary when a put is made on it (or the put is
/// refused): the list of a hatch does not carry them.
#[test]
fn a_put_on_an_associative_hatch_keeps_its_boundary_links() {
    let mut s = session();
    for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    let h = s.execute("hatch", &json!({ "points": [[25, 5]] })).unwrap()["handle"].as_str().unwrap().to_string();
    let links = |s: &Session| match &s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(&h).unwrap()).unwrap().kind {
        cadcraft_engine::doc::EntityKind::Hatch(x) => (x.associative, x.loops.iter().map(|l| l.sources.len()).sum::<usize>()),
        k => panic!("{k:?}"),
    };
    let before = links(&s);
    assert!(before.0 && before.1 >= 4, "{before:?}");
    lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
    // An everyday edit: accepted, and the hatch is still linked to its boundary.
    assert_eq!(lisp(&mut s, "(vla-put-Layer ho \"Fill\")"), Ok("nil".to_string()));
    assert_eq!(lisp(&mut s, "(vla-get-Layer ho)"), Ok("\"Fill\"".to_string()));
    assert_eq!(links(&s), before, "a put on a hatch dropped its boundary links");
    // The change flag agrees: a hatch can be changed.
    assert!(is_t(&mut s, "(vlax-property-available-p ho 'Layer T)"));
}

/// The availability of a change follows the put: nil where the put would be refused for the data
/// the entity's list cannot carry, t for an everyday entity.
#[test]
fn availability_of_a_change_follows_the_lossless_check() {
    let mut s = session();
    s.script("dimlinear 0,0 10,0 5,-3\n").unwrap();
    let d = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, cadcraft_engine::doc::EntityKind::Dimension(_))).unwrap().handle;
    s.execute("properties.set", &json!({ "handles": [d.hex()], "textHeight": 5.0 })).unwrap();
    lisp(&mut s, &format!("(setq d (vlax-ename->vla-object (handent \"{}\"))) (setq l (vlax-ename->vla-object (entnext nil)))", d.hex())).unwrap();
    assert!(lisp(&mut s, "(vla-put-Layer d \"X\")").is_err());
    assert!(is_t(&mut s, "(vlax-property-available-p d 'Layer)"));
    assert!(!is_t(&mut s, "(vlax-property-available-p d 'Layer T)"));
    assert!(is_t(&mut s, "(vlax-property-available-p l 'Layer T)"));
}

/// The kinds a user changes most are not refused: a put reaches every one. The exception is the
/// 3D polyline and the region, whose lists cannot make them again (`entmod` refuses both too): they are
/// refused, and left as they were.
#[test]
fn a_put_reaches_the_everyday_kinds() {
    let mut s = session();
    lisp(
        &mut s,
        "(entmake '((0 . \"CIRCLE\") (10 20.0 20.0 0.0) (40 . 3.0)))
         (entmake '((0 . \"ARC\") (10 1.0 2.0 0.0) (40 . 3.0) (50 . 0.3) (51 . 2.1)))
         (entmake '((0 . \"TEXT\") (10 0.0 0.0 0.0) (40 . 2.5) (1 . \"hi\") (50 . 0.7)))
         (entmake '((0 . \"MTEXT\") (10 0.0 30.0 0.0) (40 . 2.5) (41 . 20.0) (1 . \"hello world\") (71 . 1)))
         (entmake '((0 . \"LWPOLYLINE\") (100 . \"AcDbEntity\") (100 . \"AcDbPolyline\") (90 . 3) (70 . 0) (10 0.0 0.0) (10 5.0 0.0) (10 5.0 4.0)))
         (entmake '((0 . \"POINT\") (10 3.0 3.0 0.0)))
         (entmake '((0 . \"ELLIPSE\") (10 0.0 0.0 0.0) (11 4.0 0.0 0.0) (40 . 0.5) (41 . 0.0) (42 . 6.283185307179586)))
         (entmake '((0 . \"SPLINE\") (100 . \"AcDbEntity\") (100 . \"AcDbSpline\") (70 . 8) (71 . 3) (72 . 8) (73 . 4) (74 . 0) (40 . 0.0) (40 . 0.0) (40 . 0.0) (40 . 0.0) (40 . 1.0) (40 . 1.0) (40 . 1.0) (40 . 1.0) (10 0.0 40.0 0.0) (10 3.0 45.0 0.0) (10 6.0 35.0 0.0) (10 9.0 40.0 0.0)))
         (entmake '((0 . \"SOLID\") (10 0.0 50.0 0.0) (11 5.0 50.0 0.0) (12 0.0 55.0 0.0) (13 5.0 55.0 0.0)))
         (entmake '((0 . \"BLOCK\") (2 . \"AB\") (70 . 2) (10 0.0 0.0 0.0)))
         (entmake '((0 . \"ATTDEF\") (10 0.0 0.0 0.0) (40 . 1.0) (1 . \"def\") (3 . \"Tag\") (2 . \"TAG\") (70 . 0)))
         (entmake '((0 . \"ENDBLK\")))",
    )
    .unwrap();
    s.script("3DPOLY 0,60,0 5,60,2 5,65,4\n\n").unwrap();
    s.script("LINE 80,0 90,0\n\nBLOCK B 0,0 L\n\n").unwrap();
    s.script("-INSERT B 100,0 1 1 0\n").unwrap(); // a block reference without attributes
    s.script("-INSERT AB 120,0 1 1 0\nvalue\n").unwrap(); // and with one
    let with_attribs =
        s.doc().unwrap().model.iter().filter(|e| matches!(&e.kind, cadcraft_engine::doc::EntityKind::Insert(i) if !i.attribs.is_empty())).count();
    assert_eq!(with_attribs, 1, "one block reference carries an attribute");
    s.script("dimlinear 0,100 10,100 5,95\n").unwrap(); // a plain dimension
    s.execute("leader", &json!({ "points": [[0, 70], [5, 75], [9, 75]], "text": "note" })).unwrap();
    // A closed polyline made a region.
    s.script("RECTANG 60,0 70,10\n").unwrap();
    let pl = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    s.execute("region", &json!({ "handles": [pl] })).unwrap();
    // A hatch without links, and one with.
    s.execute("circle", &json!({ "center": [90, 30], "radius": 5 })).unwrap();
    s.execute("hatch", &json!({ "points": [[90, 30]], "associative": false })).unwrap();
    // A scaled and rotated patterned hatch (a dashed pattern) in a circle.
    s.execute("circle", &json!({ "center": [120, 30], "radius": 5 })).unwrap();
    s.execute("hatch", &json!({ "points": [[120, 30]], "pattern": "ANSI33", "scale": 2.0, "angle": 30.0 })).unwrap();
    for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    s.execute("hatch", &json!({ "points": [[25, 5]] })).unwrap();

    let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    // The kind as the drawing holds it (a region's list reads as its outline, a polyline).
    let name_of = |s: &mut Session, h: &str| {
        format!("\"{}\"", s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(h).unwrap()).unwrap().kind.dxf_name())
    };
    let (mut accepted, mut refused) = (std::collections::BTreeMap::<String, usize>::new(), Vec::new());
    for h in &handles {
        let kind = name_of(&mut s, h);
        let before = lisp(&mut s, &format!("(entget (handent \"{h}\"))")).unwrap();
        let r = lisp(&mut s, &format!("(vla-put-Layer (vlax-ename->vla-object (handent \"{h}\")) \"Z\")"));
        let layer = lisp(&mut s, &format!("(vla-get-Layer (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
        assert_eq!(kind, name_of(&mut s, h), "a put changed the kind");
        if r.is_ok() {
            assert_eq!(layer, "\"Z\"", "{kind}: the put reported success but the layer is {layer}");
            *accepted.entry(kind).or_default() += 1;
        } else {
            assert_eq!(lisp(&mut s, &format!("(entget (handent \"{h}\"))")).unwrap(), before, "{kind}: a refused put changed the entity");
            refused.push(kind);
        }
    }
    let kinds: Vec<&str> = accepted.keys().map(String::as_str).collect();
    assert_eq!(
        kinds,
        [
            "\"ARC\"",
            "\"CIRCLE\"",
            "\"DIMENSION\"",
            "\"ELLIPSE\"",
            "\"HATCH\"",
            "\"INSERT\"",
            "\"LEADER\"",
            "\"LINE\"",
            "\"LWPOLYLINE\"",
            "\"MTEXT\"",
            "\"POINT\"",
            "\"SOLID\"",
            "\"SPLINE\"",
            "\"TEXT\""
        ]
    );
    assert_eq!(accepted["\"HATCH\""], 3, "a hatch with links, one without, and a scaled and rotated one");
    assert_eq!(refused, ["\"POLYLINE\"", "\"REGION\""]);
    assert_eq!(accepted.values().sum::<usize>(), handles.len() - 2);
}

/// A closed associative hatch of four lines, and a function to read its first loop.
fn linked_hatch(s: &mut Session) -> (String, impl Fn(&Session) -> cadcraft_engine::doc::HatchLoop + use<>) {
    for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    let h = s.execute("hatch", &json!({ "points": [[25, 5]] })).unwrap()["handle"].as_str().unwrap().to_string();
    let hh = h.clone();
    let first_loop = move |s: &Session| match &s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(&hh).unwrap()).unwrap().kind {
        cadcraft_engine::doc::EntityKind::Hatch(x) => x.loops[0].clone(),
        k => panic!("{k:?}"),
    };
    (h, first_loop)
}

fn hatch_of(s: &Session, h: &str) -> cadcraft_engine::doc::Hatch {
    match &s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(h).unwrap()).unwrap().kind {
        cadcraft_engine::doc::EntityKind::Hatch(x) => x.clone(),
        k => panic!("{k:?}"),
    }
}

/// An explicit change of a loop's flags (group 92) through `entmod` is kept; so are the links, and
/// a put that leaves the flags alone leaves them as they were.
#[test]
fn an_entmod_of_the_boundary_flags_is_kept_and_a_put_leaves_them() {
    let mut s = session();
    let (h, first_loop) = linked_hatch(&mut s);
    let before = first_loop(&s);
    lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
    lisp(&mut s, "(vla-put-Layer ho \"Fill\")").unwrap();
    assert_eq!(first_loop(&s).boundary_flags, before.boundary_flags, "a put changed the loop flags");
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, "(entmod (subst '(92 . 19) (assoc 92 l) l))"));
    let after = first_loop(&s);
    assert_eq!(after.boundary_flags.map(|f| f & 16), Some(16), "the Outermost bit asked for was dropped: {:?}", after.boundary_flags);
    assert_eq!(after.sources, before.sources, "the links were lost");
}

/// A pattern the list spells out as the library's lines stays without lines of its own; a
/// definition `entmod` supplies is kept.
#[test]
fn an_entmod_of_the_pattern_lines_is_kept_and_a_put_leaves_them() {
    let mut s = session();
    let (h, _) = linked_hatch(&mut s);
    lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
    lisp(&mut s, "(vla-put-Layer ho \"Fill\")").unwrap();
    assert!(hatch_of(&s, &h).pattern_lines.is_empty(), "a put gave the hatch lines of its own");
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, "(entmod (subst '(46 . 7.0) (assoc 46 l) (subst '(45 . 0.0) (assoc 45 l) (subst '(53 . 0.0) (assoc 53 l) l))))"));
    let lines = hatch_of(&s, &h).pattern_lines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!((lines[0].delta.1.abs() - 7.0).abs() < 1e-6 || (lines[0].delta.0.abs() - 7.0).abs() < 1e-6, "{lines:?}");
}

/// An entmod that moves a loop's vertices does not carry the old links over to the new shape.
#[test]
fn an_entmod_that_moves_the_boundary_drops_the_links() {
    let mut s = session();
    let (h, first_loop) = linked_hatch(&mut s);
    assert!(!first_loop(&s).sources.is_empty());
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, "(entmod (subst '(10 31.0 0.0) '(10 30.0 0.0) l))"));
    let after = first_loop(&s);
    assert!(after.sources.is_empty(), "links copied to a changed boundary: {:?}", after.sources);
    assert!(after.vertices.iter().any(|v| (v.p.x - 31.0).abs() < 1e-9), "{:?}", after.vertices);
}

/// The change flag is nil on a locked layer, where every put fails; the flagless one stays t.
#[test]
fn availability_of_a_change_is_nil_on_a_locked_layer() {
    let mut s = session();
    lisp(&mut s, "(setq o (vlax-ename->vla-object (entlast)))").unwrap();
    assert!(is_t(&mut s, "(vlax-property-available-p o 'Layer T)"));
    s.execute("layer.set", &json!({ "name": "0", "locked": true })).unwrap();
    assert!(lisp(&mut s, "(vla-put-Layer o \"Z\")").is_err());
    assert!(!is_t(&mut s, "(vlax-property-available-p o 'Layer T)"));
    assert!(is_t(&mut s, "(vlax-property-available-p o 'Layer)"));
}

/// A library pattern at any scale and angle (dashed ones too) is rebuilt from its list as the
/// library's own lines, so a put or an entmod that leaves the pattern alone is accepted and gives
/// the hatch no lines of its own.
#[test]
fn a_scaled_or_rotated_library_hatch_keeps_no_lines_of_its_own() {
    for name in ["ANSI31", "ANSI33", "DASH", "AR-CONC", "ZIGZAG"] {
        for (scale, angle) in [(1.0, 0.0), (2.0, 30.0), (0.5, 90.0)] {
            let mut s = session();
            for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
                s.execute("line", &json!({ "points": pts })).unwrap();
            }
            let h = s.execute("hatch", &json!({ "points": [[25, 5]], "pattern": name, "scale": scale, "angle": angle })).unwrap()["handle"]
                .as_str()
                .unwrap()
                .to_string();
            assert!(hatch_of(&s, &h).pattern_lines.is_empty(), "{name}");
            lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
            assert!(is_t(&mut s, "(vlax-property-available-p ho 'Layer T)"), "{name} {scale} {angle}");
            lisp(&mut s, "(vla-put-Layer ho \"Fill\")").unwrap_or_else(|e| panic!("{name} {scale} {angle}: {e}"));
            assert!(hatch_of(&s, &h).pattern_lines.is_empty(), "{name} {scale} {angle}: a put gave the hatch lines of its own");
            lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
            assert!(is_t(&mut s, "(entmod (subst '(8 . \"Q\") (assoc 8 l) l))"));
            assert!(hatch_of(&s, &h).pattern_lines.is_empty(), "{name} {scale} {angle}: an entmod gave the hatch lines of its own");
        }
    }
}

/// A library hatch far from the drawing's origin (a survey coordinate) is the same hatch after an
/// entmod of its own list: the origin goes into the pattern lines and out again, and the rounding
/// that costs must not make the put refuse it.
#[test]
fn a_library_hatch_at_a_large_origin_is_accepted() {
    for origin in [1.0e4, 1.0e7, 1.0e8, 1.0e9] {
        for (name, scale) in [("ANSI33", 1.0), ("ANSI31", 0.1), ("DASH", 2.0)] {
            let mut s = session();
            for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
                s.execute("line", &json!({ "points": pts })).unwrap();
            }
            let h = s.execute("hatch", &json!({ "points": [[25, 5]], "pattern": name, "scale": scale, "origin": [origin, 0] })).unwrap()["handle"]
                .as_str()
                .unwrap()
                .to_string();
            lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
            let what = format!("{name} scale {scale} origin {origin}");
            assert!(is_t(&mut s, "(vlax-property-available-p ho 'Layer T)"), "{what}");
            lisp(&mut s, "(vla-put-Layer ho \"Fill\")").unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(hatch_of(&s, &h).pattern_lines.is_empty(), "{what}: a put gave the hatch lines of its own");
        }
    }
}

/// The allowance for a large origin must not hide a real change: a list that gives other lines
/// than the library's is kept as the hatch's own lines, at any origin.
#[test]
fn a_changed_pattern_at_a_large_origin_is_still_kept() {
    let mut s = session();
    for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    let h = s.execute("hatch", &json!({ "points": [[25, 5]], "pattern": "ANSI31", "origin": [1.0e8, 0] })).unwrap()["handle"]
        .as_str()
        .unwrap()
        .to_string();
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    // The first line's spacing (group 46 / 45 deltas) is changed by an amount far above rounding.
    assert_eq!(hatch_of(&s, &h).pattern_lines.len(), 0);
    assert!(is_t(
        &mut s,
        "(entmod (subst (quote (46 . 7.0)) (assoc 46 l) (subst (quote (45 . 0.0)) (assoc 45 l) (subst (quote (53 . 0.0)) (assoc 53 l) l))))"
    ));
    assert!(!hatch_of(&s, &h).pattern_lines.is_empty(), "a changed definition was taken for the library's");
}

/// A hatch at a large origin whose list was edited in one number the origin never touches: the
/// edit is the hatch's own, not rounding, and it must be kept as the hatch's lines.
fn edit_at_a_large_origin(name: &str, scale: f64, edit: &str) -> usize {
    let mut s = session();
    for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    let h = s.execute("hatch", &json!({ "points": [[25, 5]], "pattern": name, "scale": scale, "origin": [1.0e9, 0] })).unwrap()["handle"]
        .as_str()
        .unwrap()
        .to_string();
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, &format!("(entmod {edit})")), "{name}: the edit was refused");
    hatch_of(&s, &h).pattern_lines.len()
}

#[test]
fn an_angle_edit_at_a_large_origin_and_a_tiny_scale_is_kept() {
    // The list's angle is in radians: half a degree (pi/360) more than the library's 45.
    assert_eq!(
        edit_at_a_large_origin("ANSI31", 1.0e-6, "(subst (cons 53 (+ (cdr (assoc 53 l)) 0.008726646259971648)) (assoc 53 l) l)"),
        1,
        "the angle edit was lost"
    );
}

#[test]
fn a_dash_edit_at_a_large_origin_is_kept() {
    // The first dash length of the list (group 49), 1e-7 longer.
    let edit = "(subst (cons 49 (+ (cdr (assoc 49 l)) 1e-7)) (assoc 49 l) l)";
    assert!(edit_at_a_large_origin("ANSI33", 0.1, edit) > 0, "the dash edit was lost");
}

/// A reference saved to an entity an undo then took away is erased until a redo brings it back: the next entity made
/// gets another handle (`Drawing::handle_floor` keeps handles an undone step gave out from being
/// issued again), so the saved object and ObjectID can never name the new entity.
#[test]
fn a_reference_to_an_undone_entity_never_names_the_next_one() {
    let mut s = session();
    lisp(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0))) (setq e1 (entlast) h1 (cdr (assoc 5 (entget e1))))").unwrap();
    lisp(&mut s, "(setq doc (vla-get-ActiveDocument (vlax-get-acad-object))) (setq a (vlax-ename->vla-object e1)) (setq id (vla-get-ObjectID a))")
        .unwrap();
    s.execute("undo", &json!({})).unwrap();
    lisp(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 9 0 0))) (setq e2 (entlast) h2 (cdr (assoc 5 (entget e2))))").unwrap();
    assert!(!is_t(&mut s, "(equal h1 h2)"), "the undone entity's handle was issued again");
    assert!(is_t(&mut s, "(vlax-erased-p a)"));
    assert!(lisp(&mut s, "(vla-get-Layer a)").unwrap_err().contains("erased"));
    assert!(lisp(&mut s, "(vla-ObjectIDToObject doc id)").unwrap_err().contains("no object has ObjectID"));
    assert!(is_t(&mut s, "(not (vlax-erased-p (vlax-ename->vla-object e2)))"));
}

/// A redo brings the undone entity back with its handle, so the reference saved to it is live
/// again, and its ObjectID resolves again (no entity was drawn after the undo, so redo is there).
#[test]
fn a_redo_makes_the_saved_reference_live_again() {
    let mut s = session();
    lisp(&mut s, "(entmake '((0 . \"LINE\") (10 0 0 0) (11 5 0 0))) (setq e1 (entlast))").unwrap();
    lisp(&mut s, "(setq doc (vla-get-ActiveDocument (vlax-get-acad-object))) (setq a (vlax-ename->vla-object e1)) (setq id (vla-get-ObjectID a))")
        .unwrap();
    s.execute("undo", &json!({})).unwrap();
    assert!(is_t(&mut s, "(vlax-erased-p a)"));
    s.execute("redo", &json!({})).unwrap();
    assert!(!is_t(&mut s, "(vlax-erased-p a)"), "the saved object stayed erased after the redo");
    assert!(is_t(&mut s, "(equal (vla-get-Layer a) (cdr (assoc 8 (entget e1))))"));
    assert!(is_t(&mut s, "(equal (vla-ObjectIDToObject doc id) a)"), "the ObjectID did not resolve after the redo");
}

/// A hatch as a file gives it (a pixel size, group 47), with the first loop's flags as asked.
fn hatch_with_pixel_size(s: &mut Session, flags: Option<i64>) -> String {
    let (h, _) = linked_hatch(s);
    let handle = cadcraft_engine::doc::Handle::parse_hex(&h).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(handle, |e| {
            if let cadcraft_engine::doc::EntityKind::Hatch(x) = &mut e.kind {
                x.pixel_size = Some(0.5);
                x.loops[0].boundary_flags = flags;
            }
        })
        .unwrap();
    h
}

/// A pixel size a file gave to a hatch with no Derived loop is not in its list (no group 47), yet
/// a put on the hatch is accepted and leaves the size as it was.
#[test]
fn a_put_on_a_hatch_with_a_pixel_size_and_no_derived_loop_is_accepted() {
    let mut s = session();
    let h = hatch_with_pixel_size(&mut s, Some(3));
    lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, "(vlax-property-available-p ho 'Layer T)"), "a put on the hatch is refused");
    lisp(&mut s, "(vla-put-Layer ho \"Fill\")").unwrap();
    let after = hatch_of(&s, &h);
    assert_eq!(after.pixel_size, Some(0.5), "a put dropped the pixel size");
    assert_eq!(after.loops[0].boundary_flags, Some(3), "a put changed the loop flags");
    // An entmod of something else, with no group 47 in the list, leaves both as they were.
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(!is_t(&mut s, "(assoc 47 l)"), "the list carries a size for a hatch with no Derived loop");
    assert!(is_t(&mut s, "(entmod (subst '(8 . \"Fill2\") (assoc 8 l) l))"));
    let after = hatch_of(&s, &h);
    assert_eq!(after.pixel_size, Some(0.5), "an entmod dropped the pixel size");
    assert_eq!(after.loops[0].boundary_flags, Some(3), "an entmod changed the loop flags");
}

/// With a pixel size the list carries the Derived bit, so an `entmod` that clears it in group 92
/// is kept, and a put leaves it set.
#[test]
fn an_entmod_of_the_derived_bit_is_kept_and_a_put_leaves_it() {
    let mut s = session();
    let h = hatch_with_pixel_size(&mut s, Some(7));
    lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
    lisp(&mut s, "(vla-put-Layer ho \"Fill\")").unwrap();
    assert_eq!(hatch_of(&s, &h).loops[0].boundary_flags, Some(7), "a put changed the loop flags");
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, "(assoc 47 l)"), "the list does not carry the pixel size");
    assert!(is_t(&mut s, "(entmod (subst '(92 . 3) (assoc 92 l) l))"));
    let after = hatch_of(&s, &h);
    assert_eq!(after.loops[0].boundary_flags.map(|f| f & 4), Some(0), "the Derived bit asked to clear stayed: {:?}", after.loops[0].boundary_flags);
    assert_eq!(after.pixel_size, Some(0.5));
}

/// Where the list does carry group 47, the list wins: an edited size is kept.
#[test]
fn an_entmod_of_the_pixel_size_is_kept_where_the_list_shows_it() {
    let mut s = session();
    let h = hatch_with_pixel_size(&mut s, Some(7));
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, "(entmod (subst '(47 . 0.75) (assoc 47 l) l))"));
    let after = hatch_of(&s, &h);
    assert_eq!(after.pixel_size, Some(0.75), "the edited pixel size was not kept");
    assert_eq!(after.loops[0].boundary_flags, Some(7), "the loop flags changed");
}

/// A solid fill has no angle or scale in its list (the writer leaves them out and the reader gives
/// it 0 and 1), yet one made with a leftover HPSCALE or HPANG holds both: a put on it is accepted
/// and leaves them as they were.
#[test]
fn a_put_on_a_solid_hatch_with_a_scale_and_an_angle_is_accepted() {
    let mut s = session();
    for pts in [[[20, 0], [30, 0]], [[30, 0], [30, 10]], [[30, 10], [20, 10]], [[20, 10], [20, 0]]] {
        s.execute("line", &json!({ "points": pts })).unwrap();
    }
    let h = s.execute("hatch", &json!({ "points": [[25, 5]], "pattern": "SOLID" })).unwrap()["handle"].as_str().unwrap().to_string();
    let handle = cadcraft_engine::doc::Handle::parse_hex(&h).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(handle, |e| {
            if let cadcraft_engine::doc::EntityKind::Hatch(x) = &mut e.kind {
                x.scale = 2.0;
                x.angle = 0.5;
            }
        })
        .unwrap();
    assert!(hatch_of(&s, &h).solid, "the hatch is not solid");
    lisp(&mut s, &format!("(setq ho (vlax-ename->vla-object (handent \"{h}\")))")).unwrap();
    assert!(is_t(&mut s, "(vlax-property-available-p ho 'Layer T)"), "a put on the solid hatch is refused");
    lisp(&mut s, "(vla-put-Layer ho \"Fill\")").unwrap();
    let after = hatch_of(&s, &h);
    assert_eq!((after.scale, after.angle), (2.0, 0.5), "a put changed the scale or the angle of a solid hatch");
    lisp(&mut s, &format!("(setq l (entget (handent \"{h}\")))")).unwrap();
    assert!(!is_t(&mut s, "(assoc 41 l)") && !is_t(&mut s, "(assoc 52 l)"), "the list of a solid hatch carries a scale or an angle");
    assert!(is_t(&mut s, "(entmod (subst '(8 . \"Fill2\") (assoc 8 l) l))"));
    let after = hatch_of(&s, &h);
    assert_eq!((after.scale, after.angle), (2.0, 0.5), "an entmod changed the scale or the angle of a solid hatch");
}
