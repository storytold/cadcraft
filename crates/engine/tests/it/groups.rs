//! Groups (#417): GROUP, UNGROUP and GROUPEDIT, typed and as JSON; erased members leave their
//! groups and empty groups go away. (The DXF round trip of groups is tested in
//! `cadcraft-io`'s `tables_objects_roundtrip`.)

use cadcraft_engine::doc::{Group, Handle};
use cadcraft_engine::{Input, Session};
use serde_json::json;

/// A session with three lines; their handles.
fn three_lines() -> (Session, Vec<Handle>) {
    let mut s = Session::new();
    for y in [0, 5, 10] {
        s.execute("line", &json!({ "points": [[0, y], [10, y]] })).unwrap();
    }
    let hs = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    (s, hs)
}

fn hex(hs: &[Handle]) -> Vec<String> {
    hs.iter().map(|h| h.hex()).collect()
}

fn groups(s: &Session) -> Vec<(String, String, Vec<Handle>)> {
    s.doc().unwrap().groups.iter().map(|g| (g.name.clone(), g.description.clone(), g.members.clone())).collect()
}

#[test]
fn group_json_named_and_unnamed() {
    let (mut s, hs) = three_lines();
    let r = s.execute("group", &json!({ "name": "Doors", "description": "front", "handles": hex(&hs[..2]) })).unwrap();
    assert_eq!(r, json!({ "name": "Doors", "members": 2 }));
    // Unnamed groups are *A1, *A2…; the current selection is the default.
    s.set_selection(vec![hs[2]]);
    let r = s.execute("group", &json!({})).unwrap();
    assert_eq!(r["name"], "*A1");
    assert_eq!(groups(&s), vec![("Doors".into(), "front".into(), hs[..2].to_vec()), ("*A1".into(), String::new(), vec![hs[2]])]);
    // A taken name (any case), an invalid name or nothing to group is refused.
    assert!(s.execute("group", &json!({ "name": "DOORS", "handles": hex(&hs) })).is_err());
    assert!(s.execute("group", &json!({ "name": "a*b", "handles": hex(&hs) })).is_err());
    s.set_selection(Vec::new());
    assert!(s.execute("group", &json!({ "name": "Empty" })).is_err());
    assert!(s.execute("group", &json!({ "name": "Gone", "handles": ["FFFFF"] })).is_err());
    assert!(s.execute("group", &json!({ "handles": "1A" })).is_err());
    assert_eq!(s.doc().unwrap().groups.len(), 2);
    let list = s.execute("groups.list", &json!({})).unwrap();
    assert_eq!(list["groups"][1]["unnamed"], true);
    assert_eq!(list["groups"][0]["members"], json!(hex(&hs[..2])));
    assert!(s.running.is_none(), "JSON calls never prompt");
}

#[test]
fn group_typed_name_description_and_undo() {
    let (mut s, hs) = three_lines();
    let undo = s.state().unwrap().undo.len();
    s.cmdline("group").unwrap();
    assert!(s.prompt_text().contains("Select objects or [Name/Description]"), "{}", s.prompt_text());
    s.cmdline("n").unwrap();
    assert!(s.prompt_text().contains("Enter a group name"), "{}", s.prompt_text());
    s.cmdline("Chairs").unwrap();
    s.cmdline("d").unwrap();
    s.cmdline("four legs each").unwrap();
    s.input(Input::Pick(vec![hs[0], hs[1]])).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(groups(&s), vec![("Chairs".into(), "four legs each".into(), hs[..2].to_vec())]);
    assert!(s.selection().is_empty(), "picked objects don't stay selected");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "one undo step");
    // A name in use is refused and asked again.
    s.cmdline("group n chairs").unwrap();
    assert!(s.log.iter().any(|l| l.contains("already exists")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Enter a group name"), "{}", s.prompt_text());
    s.cancel();
    s.execute("u", &json!({})).unwrap();
    assert!(s.doc().unwrap().groups.is_empty(), "undo removes the group");
    // With a pickfirst selection GROUP makes an unnamed group at once.
    s.set_selection(vec![hs[2]]);
    s.cmdline("g").unwrap();
    assert!(s.running.is_none());
    assert_eq!(groups(&s), vec![("*A1".into(), String::new(), vec![hs[2]])]);
}

#[test]
fn ungroup_by_pick_name_and_json() {
    let (mut s, hs) = three_lines();
    s.execute("group", &json!({ "name": "A", "handles": hex(&hs[..2]) })).unwrap();
    s.execute("group", &json!({ "name": "B", "handles": hex(&hs[2..]) })).unwrap();
    s.execute("group", &json!({ "name": "C", "handles": hex(&hs[2..]) })).unwrap();
    // Typed: pick a member; a non-member is reported and asked again.
    s.execute("line", &json!({ "points": [[0, 20], [10, 20]] })).unwrap();
    let loose = s.doc().unwrap().model.last().unwrap().handle;
    s.cmdline("ungroup").unwrap();
    assert!(s.prompt_text().contains("Select group or [Name]"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![loose])).unwrap();
    assert!(s.running.is_some());
    s.input(Input::Pick(vec![hs[1]])).unwrap();
    assert!(s.running.is_none());
    assert_eq!(groups(&s).iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["B", "C"]);
    assert_eq!(s.doc().unwrap().model.len(), 4, "the objects stay");
    // By name.
    s.cmdline("ungroup n c").unwrap();
    assert!(s.running.is_none());
    assert_eq!(groups(&s).iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["B"]);
    // JSON: unknown names and objects in no group are errors.
    assert!(s.execute("ungroup", &json!({ "name": "nope" })).is_err());
    assert!(s.execute("ungroup", &json!({ "handles": [loose.hex()] })).is_err());
    let r = s.execute("ungroup", &json!({ "handles": [hs[2].hex()] })).unwrap();
    assert_eq!(r, json!({ "ungrouped": ["B"] }));
    assert!(s.doc().unwrap().groups.is_empty());
}

#[test]
fn groupedit_add_remove_rename() {
    let (mut s, hs) = three_lines();
    s.execute("group", &json!({ "handles": hex(&hs[..1]) })).unwrap();
    // Typed: pick the group, add an object, then rename the unnamed group.
    s.cmdline("groupedit").unwrap();
    s.input(Input::Pick(vec![hs[0]])).unwrap();
    assert!(s.prompt_text().contains("[Add objects/Remove objects/REName]"), "{}", s.prompt_text());
    s.cmdline("a").unwrap();
    s.input(Input::Pick(vec![hs[1]])).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(groups(&s), vec![("*A1".into(), String::new(), hs[..2].to_vec())]);
    s.cmdline("groupedit n *a1 ren Pair").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(groups(&s)[0].0, "Pair");
    // Remove one; removing the last deletes the group.
    s.cmdline("groupedit n pair r").unwrap();
    s.input(Input::Pick(vec![hs[0]])).unwrap();
    s.cmdline("").unwrap();
    assert_eq!(groups(&s), vec![("Pair".into(), String::new(), vec![hs[1]])]);
    // JSON.
    let r = s.execute("groupedit", &json!({ "name": "pair", "add": hex(&hs), "rename": "Trio" })).unwrap();
    assert_eq!(r, json!({ "name": "Trio", "members": 3 }));
    assert!(s.execute("groupedit", &json!({ "name": "Trio", "add": ["FFFFF"] })).is_err());
    assert!(s.execute("groupedit", &json!({ "name": "Trio", "rename": "bad?" })).is_err());
    assert!(s.execute("groupedit", &json!({ "name": "nope" })).is_err());
    let r = s.execute("groupedit", &json!({ "name": "Trio", "remove": hex(&hs) })).unwrap();
    assert_eq!(r["deleted"], true);
    assert!(s.doc().unwrap().groups.is_empty());
}

#[test]
fn erased_members_leave_groups() {
    let (mut s, hs) = three_lines();
    s.execute("group", &json!({ "name": "A", "handles": hex(&hs[..2]) })).unwrap();
    s.execute("group", &json!({ "name": "B", "handles": hex(&hs[2..]) })).unwrap();
    s.execute("erase", &json!({ "handles": [hs[0].hex(), hs[2].hex()] })).unwrap();
    assert_eq!(groups(&s), vec![("A".into(), String::new(), vec![hs[1]])], "B lost its only member");
    s.execute("u", &json!({})).unwrap();
    assert_eq!(groups(&s).len(), 2, "undo restores both groups");
    // Typed ERASE too.
    s.cmdline("erase").unwrap();
    s.input(Input::Pick(vec![hs[0], hs[1]])).unwrap();
    s.cmdline("").unwrap();
    assert_eq!(groups(&s).iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["B"]);
}

#[test]
fn copy_whole_group_replicates_group() {
    let (mut s, hs) = three_lines();
    s.execute("group", &json!({ "name": "Pair", "description": "two lines", "handles": hex(&hs[..2]) })).unwrap();
    assert_eq!(s.doc().unwrap().groups.len(), 1);

    // Copying both members with COPY creates a new unnamed group *A1.
    let r = s.execute("copy", &json!({ "handles": hex(&hs[..2]), "delta": [0, 20] })).unwrap();
    let copied: Vec<String> = r["handles"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(copied.len(), 2);
    let gs = groups(&s);
    assert_eq!(gs.len(), 2, "a new group was created for the copied pair");
    assert_eq!(gs[1].0, "*A1");
    assert_eq!(gs[1].1, "two lines");
    assert_eq!(hex(&gs[1].2), copied);

    // Copying only ONE member of the group does not create another group.
    s.execute("copy", &json!({ "handles": [hs[0].hex()], "delta": [0, 40] })).unwrap();
    assert_eq!(s.doc().unwrap().groups.len(), 2, "partial copy does not replicate group");

    // Copying to clipboard and pasting also replicates the whole group.
    s.set_selection(vec![hs[0], hs[1]]);
    s.execute("copyclip", &json!({})).unwrap();
    let r = s.execute("pasteclip", &json!({ "at": [50, 50] })).unwrap();
    let pasted: Vec<String> = r["handles"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let gs = groups(&s);
    assert_eq!(gs.len(), 3, "pasting whole group replicates it");
    assert_eq!(gs[2].0, "*A2");
    assert_eq!(hex(&gs[2].2), pasted);
}

/// Stretching every object of a group with the Copy option copies the whole group.
#[test]
fn a_grip_stretch_with_copy_keeps_a_whole_group() {
    let (mut s, hs) = three_lines();
    s.execute("group", &json!({ "name": "Pair", "description": "two lines", "handles": hex(&hs[..2]) })).unwrap();
    let ends = |hs: &[Handle]| hs.iter().map(|h| json!([h.hex(), 1])).collect::<Vec<_>>();
    let r = s.execute("grip.stretch", &json!({ "grips": ends(&hs[..2]), "delta": [5, 0], "copy": true })).unwrap();
    let gs = groups(&s);
    assert_eq!(gs.len(), 2);
    assert_eq!((gs[1].0.as_str(), gs[1].1.as_str()), ("*A1", "two lines"));
    assert_eq!(json!(hex(&gs[1].2)), r["handles"]);
    // One object of the group makes no group, nor does a stretch without Copy.
    s.execute("grip.stretch", &json!({ "grips": ends(&hs[..1]), "delta": [5, 0], "copy": true })).unwrap();
    s.execute("grip.stretch", &json!({ "grips": ends(&hs[..2]), "delta": [5, 0] })).unwrap();
    assert_eq!(groups(&s), gs);
}

/// A copied layout has groups of its own objects; the groups of the source and of model space stay
/// as they are.
#[test]
fn a_copied_layout_keeps_its_groups() {
    let (mut s, hs) = three_lines();
    s.doc_mut().unwrap().groups.push(Group { name: "*a2".into(), description: String::new(), selectable: true, members: hs[..2].to_vec() });
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let on_sheet: Vec<String> = [20, 25]
        .iter()
        .map(|y| s.execute("line", &json!({ "points": [[0, y], [10, y]] })).unwrap()["handles"][0].as_str().unwrap().to_string())
        .collect();
    s.execute("group", &json!({ "name": "Stamp", "description": "title", "selectable": false, "handles": on_sheet })).unwrap();
    s.execute("group", &json!({ "name": "Border", "handles": on_sheet[..1] })).unwrap();
    let before = groups(&s);

    s.execute("layout.copy", &json!({ "from": "Layout1", "to": "Copy" })).unwrap();
    let gs = groups(&s);
    assert_eq!(gs[..3], before[..]);
    assert_eq!(gs.len(), 5);
    assert_eq!((gs[3].0.as_str(), gs[3].1.as_str()), ("*A1", "title"));
    assert_eq!(gs[4].0, "*A3", "the batch skips the existing *a2");
    assert_eq!(gs[4].2, gs[3].2[..1]);
    let d = s.doc().unwrap();
    assert!(!d.groups[3].selectable);
    let copy = d.layout("Copy").unwrap();
    assert_eq!(gs[3].2.len(), 2);
    assert!(gs[3].2.iter().all(|h| copy.entities.get(*h).is_some()), "the copies on the new sheet");

    s.execute("u", &json!({})).unwrap();
    assert!(s.doc().unwrap().layout("Copy").is_none());
    assert_eq!(groups(&s), before, "undo takes the layout and its groups back together");
}

#[test]
fn layout_and_grip_copies_require_room_for_all_their_groups() {
    let (mut s, hs) = three_lines();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let line = s.execute("line", &json!({ "points": [[0, 20], [10, 20]] })).unwrap();
    let sheet = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    let d = s.doc_mut().unwrap();
    // Fill the drawing in one step, with two groups on the sheet and one free slot.
    d.groups.extend((0..99_997).map(|i| Group { name: format!("Model{i}"), description: String::new(), selectable: true, members: vec![hs[0]] }));
    d.groups.extend(["Border", "Stamp"].map(|name| Group { name: name.into(), description: String::new(), selectable: true, members: vec![sheet] }));

    let layout = json!({ "from": "Layout1", "to": "Copy" });
    let stretch = json!({ "grips": [[sheet.hex(), 1]], "delta": [5, 0], "copy": true });
    let before = s.state().unwrap().doc.clone();
    let next_handle = before.next_handle();
    for (cmd, params) in [("layout.copy", &layout), ("grip.stretch", &stretch)] {
        let err = s.execute(cmd, params).unwrap_err();
        assert!(err.to_string().contains("the drawing has too many groups"));
        let d = s.doc().unwrap();
        assert!(d.layout("Copy").is_none());
        assert_eq!(d.layout("Layout1").unwrap().entities.len(), before.layout("Layout1").unwrap().entities.len());
        assert_eq!(d.next_handle(), next_handle);
        assert!(d.groups == before.groups, "the refused copy leaves every group intact");
    }

    // Stamp is only partly copied now, so the one free slot is enough.
    s.execute("groupedit", &json!({ "name": "Stamp", "add": hex(&hs[..1]) })).unwrap();
    for (cmd, params) in [("layout.copy", &layout), ("grip.stretch", &stretch)] {
        s.execute(cmd, params).unwrap();
        assert_eq!(s.doc().unwrap().groups.len(), 100_000, "the group fits in the last slot");
        s.execute("u", &json!({})).unwrap();
    }

    s.execute("grip.stretch", &stretch).unwrap();
    assert!(s.execute("layout.copy", &layout).is_err(), "a full drawing has no room for even one more group");
    s.execute("grip.stretch", &json!({ "grips": [[hs[1].hex(), 1]], "delta": [5, 0], "copy": true })).unwrap();
    assert_eq!(s.doc().unwrap().groups.len(), 100_000, "a copy that adds no group still works");
}

/// Fill the drawing with groups of `h` until it takes only `room` more.
fn leave_room(s: &mut Session, h: Handle, room: usize) {
    let d = s.doc_mut().unwrap();
    let last = 100_000 - room;
    d.groups.extend((d.groups.len()..last).map(|i| Group {
        name: format!("Full{i}"),
        description: String::new(),
        selectable: true,
        members: vec![h],
    }));
}

/// The command line messages since `mark` about groups.
fn said_of_groups(s: &Session, mark: u64) -> Vec<String> {
    s.log_since(mark).iter().filter(|l| l.contains("group")).cloned().collect()
}

/// Three lines, the first two each in a group of its own, in a drawing with room for `room` more
/// groups, and the handles of those two lines. They are on the clipboard too.
fn two_groups_and_room_for(room: usize) -> (Session, Vec<String>) {
    let (mut s, hs) = three_lines();
    for h in &hs[..2] {
        s.execute("group", &json!({ "handles": [h.hex()] })).unwrap();
    }
    s.execute("copyclip", &json!({ "handles": hex(&hs[..2]) })).unwrap();
    leave_room(&mut s, hs[2], room);
    (s, hex(&hs[..2]))
}

/// COPY still makes every object when the drawing has no room for all their groups, and says once,
/// in the answer and on the command line, how many groups were left out.
#[test]
fn copy_reports_the_groups_there_was_no_room_for() {
    // Each copy of the two objects takes two groups.
    for (count, left_out) in [(1, 0), (2, 1), (4, 5)] {
        let (mut s, picked) = two_groups_and_room_for(3);
        let (objects, had, mark) = (s.doc().unwrap().model.len(), s.doc().unwrap().groups.len(), s.log_mark());
        let r = s.execute("copy", &json!({ "handles": picked, "delta": [0, 20], "count": count })).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.model.len(), objects + 2 * count, "{count}: every object is there");
        assert_eq!(d.groups.len(), had + 2 * count - left_out, "{count}: with the groups that fit");
        let said = said_of_groups(&s, mark);
        if left_out == 0 {
            assert!(r.get("warnings").is_none() && said.is_empty(), "{count}: {r}, {said:?}");
        } else {
            assert_eq!(r["warnings"], json!(said), "{count}");
            assert!(said.len() == 1 && said[0].starts_with(&format!("{left_out} group")), "{count}: {said:?}");
        }
    }
}

/// COPY that stops at a placement it can't make keeps the copies it made before, and says how many groups they
/// went without.
#[test]
fn copy_that_stops_early_reports_the_groups_its_copies_went_without() {
    let (mut s, picked) = two_groups_and_room_for(0);
    let (objects, mark) = (s.doc().unwrap().model.len(), s.log_mark());
    // The second placement is past the largest number.
    let r = s.execute("copy", &json!({ "handles": picked, "delta": [1e308, 0], "count": 2 }));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(s.doc().unwrap().model.len(), objects + 2, "the first placement's copies stay");
    let said = said_of_groups(&s, mark);
    assert!(said.len() == 1 && said[0].starts_with("2 groups"), "{said:?}");
}

#[test]
fn paste_reports_the_groups_there_was_no_room_for() {
    for (room, left_out) in [(2, 0), (1, 1), (0, 2)] {
        let (mut s, _) = two_groups_and_room_for(room);
        let mark = s.log_mark();
        let r = s.execute("pasteclip", &json!({ "at": [50, 50] })).unwrap();
        assert_eq!(r["handles"].as_array().unwrap().len(), 2, "every object is there");
        let said = said_of_groups(&s, mark);
        if left_out == 0 {
            assert!(r.get("warnings").is_none() && said.is_empty(), "{r}, {said:?}");
        } else {
            assert_eq!(r["warnings"], json!(said));
            assert!(said.len() == 1 && said[0].starts_with(&format!("{left_out} group")), "{said:?}");
        }
    }
}

/// Typed COPY says it at each placement that leaves groups out, with the number that placement left out, and typed
/// PASTECLIP when it pastes.
#[test]
fn typed_copy_and_paste_report_the_groups_there_was_no_room_for() {
    let (mut s, picked) = two_groups_and_room_for(2);
    s.set_selection(picked.iter().map(|h| Handle::parse_hex(h).unwrap()).collect());
    s.cmdline("copy").unwrap();
    s.cmdline("0,0").unwrap();
    // The first placement takes the room for two groups; each after it leaves both of its groups out.
    for (to, left_out) in [("0,30", 0), ("0,60", 2), ("0,90", 2)] {
        let mark = s.log_mark();
        s.cmdline(to).unwrap();
        let said = said_of_groups(&s, mark);
        let want: Vec<String> = (left_out > 0).then(|| format!("{left_out} groups")).into_iter().collect();
        assert_eq!(said.len(), want.len(), "COPY to {to}: {said:?}");
        assert!(said.iter().zip(&want).all(|(l, w)| l.starts_with(w.as_str())), "COPY to {to}: {said:?}");
    }
    let mark = s.log_mark();
    s.cmdline("").unwrap();
    assert!(said_of_groups(&s, mark).is_empty(), "not again when the command ends");
    s.cmdline("pasteclip").unwrap();
    s.cmdline("80,80").unwrap();
    assert_eq!(said_of_groups(&s, mark).len(), 1, "PASTECLIP");
}

#[test]
fn a_group_cut_and_pasted_is_still_a_group() {
    let (mut s, hs) = three_lines();
    s.execute("group", &json!({ "name": "Pair", "description": "two lines", "handles": hex(&hs[..2]) })).unwrap();
    s.execute("cutclip", &json!({ "handles": hex(&hs[..2]) })).unwrap();
    assert!(groups(&s).is_empty(), "the cut objects took their group along");
    let r = s.execute("pasteclip", &json!({ "at": [50, 50] })).unwrap();
    let gs = groups(&s);
    assert_eq!(gs.len(), 1);
    assert_eq!(gs[0].1, "two lines");
    assert_eq!(json!(hex(&gs[0].2)), r["handles"]);
}

/// The handles of the copied objects name other objects, or none, in the drawing they are pasted into.
#[test]
fn pasting_into_another_drawing_takes_the_groups_of_the_copied_objects_only() {
    for others in [0, 1, 40] {
        let (mut s, hs) = three_lines();
        s.execute("group", &json!({ "name": "Pair", "handles": hex(&hs[1..]) })).unwrap();
        let from = s.active;
        s.new_drawing(true);
        for x in 0..others {
            s.execute("line", &json!({ "points": [[x, 0], [x, 10]] })).unwrap();
        }
        let own: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
        own.iter().for_each(|h| {
            s.execute("group", &json!({ "handles": [h.hex()] })).unwrap();
        });
        let to = s.active;

        // The grouped pair brings its group.
        s.active = from;
        s.execute("copyclip", &json!({ "handles": hex(&hs[1..]) })).unwrap();
        s.active = to;
        let r = s.execute("pasteorig", &json!({})).unwrap();
        let gs = groups(&s);
        assert_eq!(gs.len(), own.len() + 1, "{others} objects there before");
        assert_eq!(json!(hex(&gs.last().unwrap().2)), r["handles"], "{others} objects there before");

        // An object in no group stays in none, whatever has its old handle here.
        s.active = from;
        s.execute("copyclip", &json!({ "handles": [hs[0].hex()] })).unwrap();
        s.active = to;
        s.execute("pasteorig", &json!({})).unwrap();
        assert_eq!(groups(&s), gs, "{others} objects there before");
    }
}

/// Another window gets the objects as DXF text on the system clipboard, their groups included.
#[test]
fn the_clipboard_text_for_another_window_keeps_groups() {
    use cadcraft_engine::cmd::clipboard::{load_system_text, system_text};
    crate::refedit_xref::hooks();
    let (mut s, hs) = three_lines();
    s.execute("group", &json!({ "name": "Pair", "description": "two lines", "handles": hex(&hs[1..]) })).unwrap();
    s.execute("copyclip", &json!({ "handles": hex(&hs) })).unwrap();
    let text = system_text(&s).unwrap();

    let mut other = Session::new();
    other.execute("line", &json!({ "points": [[0, 0], [0, 10]] })).unwrap();
    assert!(load_system_text(&mut other, &text));
    let r = other.execute("pasteclip", &json!({})).unwrap();
    let gs = groups(&other);
    assert_eq!(gs.len(), 1);
    assert_eq!(gs[0].1, "two lines");
    assert_eq!(json!(hex(&gs[0].2)), json!(r["handles"].as_array().unwrap()[1..]));
}

#[test]
fn groupdisplaymode_sysvar() {
    let mut s = Session::new();
    let v = s.execute("getvar", &json!({ "name": "GROUPDISPLAYMODE" })).unwrap();
    assert_eq!(v["value"], 2, "GROUPDISPLAYMODE defaults to 2");

    s.execute("setvar", &json!({ "name": "GROUPDISPLAYMODE", "value": 0 })).unwrap();
    assert_eq!(s.settings.groupdisplaymode, 0);

    s.execute("setvar", &json!({ "name": "GROUPDISPLAYMODE", "value": 1 })).unwrap();
    assert_eq!(s.settings.groupdisplaymode, 1);

    assert!(s.execute("setvar", &json!({ "name": "GROUPDISPLAYMODE", "value": 3 })).is_err());
    assert!(s.execute("setvar", &json!({ "name": "GROUPDISPLAYMODE", "value": -1 })).is_err());
}
