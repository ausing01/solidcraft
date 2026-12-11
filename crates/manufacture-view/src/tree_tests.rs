//! The job tree's rows, status roll-up and out-of-date tracking, without a window.

use std::collections::BTreeSet;

use serde_json::json;

use super::*;

/// Two setups; the first has a face and a contour with tool 1, the second a drill with tool 2.
fn job() -> Job {
    let op = |id: u32, name: &str, setup: u32, tool: u32, kind: serde_json::Value| {
        json!({
            "id": id, "name": name, "setup": setup, "tool": tool, "kind": kind,
            "top": 0.0, "bottom": -4.0, "retract": 2.0, "stepdown": 2.0,
            "spindle_rpm": 8000.0, "feed": 600.0, "plunge_feed": 200.0, "coolant": false
        })
    };
    let value = json!({
        "tools": [
            {"id": 1, "name": "6 mm end mill", "kind": "flat_end_mill", "diameter": 6.0},
            {"id": 2, "name": "5 mm drill", "kind": "drill", "diameter": 5.0}
        ],
        "setups": [
            {"id": 1, "name": "Top", "work_offset": "G54", "stock": {"min": [0.0, 0.0, -10.0], "max": [60.0, 40.0, 0.0]}},
            {"id": 2, "name": "Bottom", "work_offset": "G55"}
        ],
        "operations": [
            op(1, "Face top", 1, 1, json!({"type": "face", "margin": 2.0, "stepover": 0.6})),
            op(2, "Drill holes", 2, 2, json!({"type": "drill", "points": {"from": "points", "points": [[10.0, 10.0]]}})),
            op(3, "Contour", 1, 1, json!({"type": "contour", "source": {"sketch": 1}, "side": "outside", "direction": "climb"}))
        ]
    });
    match serde_json::from_value(value) {
        Ok(job) => job,
        Err(e) => panic!("test job does not read: {e}"),
    }
}

fn kinds(rows: &[Row]) -> Vec<NodeKind> {
    rows.iter().map(|r| r.kind).collect()
}

#[test]
fn rows_follow_program_order_with_operations_under_their_setup() {
    let job = job();
    let rows = rows(&job, &|_| Status::UpToDate, &BTreeSet::new());
    assert_eq!(
        kinds(&rows),
        vec![
            NodeKind::Job,
            NodeKind::Tools,
            NodeKind::Setups,
            NodeKind::Setup(1),
            NodeKind::Operation(1),
            NodeKind::Operation(3),
            NodeKind::Setup(2),
            NodeKind::Operation(2),
            NodeKind::Programs,
        ]
    );
    let depths: Vec<usize> = rows.iter().map(|r| r.depth).collect();
    assert_eq!(depths, vec![0, 1, 1, 2, 3, 3, 2, 3, 1]);
    assert_eq!(rows[1].detail.as_deref(), Some("2"), "the Tools row counts the job's tools");
    assert_eq!(rows[3].detail.as_deref(), Some("G54"));
    assert_eq!(rows[6].detail.as_deref(), Some("G55"));
    assert_eq!(rows[4].detail.as_deref(), Some("T1 \u{2300}6"));
    assert_eq!(rows[7].detail.as_deref(), Some("T2 \u{2300}5"));
}

#[test]
fn a_folded_setup_hides_its_operations_but_keeps_its_status() {
    let job = job();
    let folded: BTreeSet<u32> = [1].into_iter().collect();
    let status = |op: &Operation| if op.id == 3 { Status::OutOfDate } else { Status::UpToDate };
    let rows = rows(&job, &status, &folded);
    assert_eq!(
        kinds(&rows),
        vec![NodeKind::Job, NodeKind::Tools, NodeKind::Setups, NodeKind::Setup(1), NodeKind::Setup(2), NodeKind::Operation(2), NodeKind::Programs]
    );
    assert_eq!(rows[3].status, Some(Status::OutOfDate), "a folded setup still shows its worst child");
}

#[test]
fn a_setup_shows_the_worst_status_of_its_operations() {
    assert_eq!(roll_up(&[Status::UpToDate, Status::OutOfDate, Status::Generating]), Some(Status::OutOfDate));
    assert_eq!(roll_up(&[Status::UpToDate, Status::Failed("no room".into()), Status::OutOfDate]), Some(Status::Failed("no room".into())));
    assert_eq!(roll_up(&[Status::UpToDate, Status::Locked]), Some(Status::UpToDate), "a lock stays on its operation");
    assert_eq!(roll_up(&[Status::Locked, Status::OutOfDate]), Some(Status::OutOfDate));
    assert_eq!(roll_up(&[Status::Suppressed, Status::UpToDate]), Some(Status::UpToDate), "suppressed operations do not count");
    assert_eq!(roll_up(&[Status::Suppressed]), None);
    assert_eq!(roll_up(&[]), None);
}

#[test]
fn a_toolpath_goes_out_of_date_when_an_input_changes_and_stays_until_regenerated() {
    let mut job = job();
    let flags = Flags::default();
    let mut paths = Toolpaths::default();
    let fp = |job: &Job| fingerprint(job, &job.operations[2], 7);

    assert_eq!(paths.status(3, fp(&job), &flags), Status::NotGenerated);
    paths.start(3);
    assert_eq!(paths.status(3, fp(&job), &flags), Status::Generating);
    paths.finish(3, fp(&job), Ok(Summary { moves: 40, length: 210.0, minutes: 1.5, warnings: vec![] }));
    assert_eq!(paths.status(3, fp(&job), &flags), Status::UpToDate);

    // Renaming changes nothing the path is planned from.
    job.operations[2].name = "Outside profile".into();
    assert_eq!(paths.status(3, fp(&job), &flags), Status::UpToDate);

    // A new feed, a new tool diameter, a new setup clearance, or new geometry each make it stale.
    let before = job.clone();
    job.operations[2].feed = 800.0;
    assert_eq!(paths.status(3, fp(&job), &flags), Status::OutOfDate);
    assert!(Status::OutOfDate.dashed(), "a stale path is drawn dashed");
    job = before.clone();
    job.tools[0].diameter = 8.0;
    assert_eq!(paths.status(3, fp(&job), &flags), Status::OutOfDate);
    job = before.clone();
    job.setups[0].clearance = 25.0;
    assert_eq!(paths.status(3, fp(&job), &flags), Status::OutOfDate);
    job = before.clone();
    assert_ne!(fingerprint(&job, &job.operations[2], 8), fp(&job), "a model edit makes it stale");

    // Changing the other setup's values leaves it alone.
    job.setups[1].clearance = 30.0;
    assert_eq!(paths.status(3, fp(&job), &flags), Status::UpToDate);

    // Nothing regenerates on its own: the stale entry keeps its old summary until generated.
    job.operations[2].feed = 900.0;
    assert_eq!(paths.status(3, fp(&job), &flags), Status::OutOfDate);
    assert_eq!(paths.summary(3).map(|s| s.moves), Some(40));
    paths.finish(3, fp(&job), Ok(Summary { moves: 41, length: 211.0, minutes: 1.2, warnings: vec![] }));
    assert_eq!(paths.status(3, fp(&job), &flags), Status::UpToDate);
}

#[test]
fn failed_suppressed_locked_and_cancelled_runs() {
    let job = job();
    let fp = fingerprint(&job, &job.operations[0], 1);
    let mut paths = Toolpaths::default();
    let mut flags = Flags::default();

    paths.finish(1, fp, Err("facing needs the setup's stock".into()));
    assert_eq!(paths.status(1, fp, &flags), Status::Failed("facing needs the setup's stock".into()));
    assert_eq!(paths.status(1, fp ^ 1, &flags), Status::OutOfDate, "a failure with changed inputs is worth retrying");

    paths.finish(1, fp, Ok(Summary { moves: 3, length: 1.0, minutes: 0.1, warnings: vec![] }));
    flags.locked.insert(1);
    assert_eq!(paths.status(1, fp ^ 1, &flags), Status::Locked, "a locked path never goes stale");
    flags.suppressed.insert(1);
    assert_eq!(paths.status(1, fp, &flags), Status::Suppressed, "suppressed wins over every other state");

    let flags = Flags::default();
    paths.start(1);
    paths.cancel(1);
    assert_eq!(paths.status(1, fp, &flags), Status::UpToDate, "a cancelled run keeps the last result");
}

#[test]
fn generate_out_of_date_skips_current_suppressed_and_locked_operations() {
    let job = job();
    let geometry = 3;
    let mut paths = Toolpaths::default();
    for op in &job.operations {
        paths.finish(op.id, fingerprint(&job, op, geometry), Ok(Summary { moves: 1, length: 1.0, minutes: 0.1, warnings: vec![] }));
    }
    let mut flags = Flags::default();
    assert!(paths.out_of_date(&job, geometry, &flags).is_empty());
    assert_eq!(paths.out_of_date(&job, geometry + 1, &flags), vec![1, 2, 3], "a model edit makes every path stale, in job order");
    flags.suppressed.insert(2);
    flags.locked.insert(3);
    assert_eq!(paths.out_of_date(&job, geometry + 1, &flags), vec![1]);
}

#[test]
fn deleted_operations_are_forgotten() {
    let mut job = job();
    let mut paths = Toolpaths::default();
    paths.finish(2, 0, Ok(Summary { moves: 1, length: 1.0, minutes: 0.1, warnings: vec![] }));
    paths.start(3);
    job.operations.retain(|op| op.id == 1);
    paths.retain(&job);
    assert!(paths.summary(2).is_none());
    assert_eq!(paths.status(3, 0, &Flags::default()), Status::NotGenerated);
}

#[test]
fn toolpath_replies_read_without_trusting_them() {
    let s = Summary::from_reply(
        &json!({"moves": 12, "stats": {"feed_length": 340.5, "rapid_length": 80.0, "minutes": 2.25}, "warnings": ["helix did not fit, ramped instead", 4]}),
    );
    assert_eq!(s, Summary { moves: 12, length: 340.5, minutes: 2.25, warnings: vec!["helix did not fit, ramped instead".into()] });
    let s = Summary::from_reply(&json!({"moves": -3, "stats": {"feed_length": "far", "minutes": -1.0}, "warnings": {}}));
    assert_eq!(s, Summary { moves: 0, length: 0.0, minutes: 0.0, warnings: vec![] });
}

#[test]
fn every_row_has_a_menu_and_the_right_rows_open_on_double_click() {
    for kind in [NodeKind::Job, NodeKind::Tools, NodeKind::Setups, NodeKind::Setup(1), NodeKind::Operation(1), NodeKind::Programs] {
        assert!(!menu(kind).is_empty(), "{kind:?} has a right-click menu");
    }
    assert_eq!(default_action(NodeKind::Tools), Some(Action::OpenLibrary), "Tools opens the library dialog");
    assert_eq!(default_action(NodeKind::Setup(1)), Some(Action::Edit), "a setup opens the setup dialog");
    assert_eq!(default_action(NodeKind::Operation(1)), Some(Action::Edit), "an operation opens the operation panel");
    assert!(menu(NodeKind::Operation(1)).iter().any(|e| e.action == Action::Suppress));
    assert!(menu(NodeKind::Operation(1)).iter().any(|e| e.action == Action::Lock));
}

#[test]
fn numbers_print_without_trailing_zeros() {
    assert_eq!(trim_number(6.0), "6");
    assert_eq!(trim_number(6.35), "6.35");
    assert_eq!(trim_number(0.1234), "0.123");
    assert_eq!(trim_number(-0.0001), "0");
    assert_eq!(trim_number(f64::NAN), "?");
}

#[test]
fn action_ids_round_trip() {
    for &action in Action::ALL {
        assert_eq!(Action::from_id(action.id()), Some(action));
    }
    assert_eq!(Action::from_id("format_disk"), None);
}

#[test]
fn node_ids_round_trip_and_never_collide() {
    let kinds = [
        NodeKind::Job,
        NodeKind::Tools,
        NodeKind::Setups,
        NodeKind::Programs,
        NodeKind::Setup(1),
        NodeKind::Setup(u32::MAX),
        NodeKind::Operation(1),
        NodeKind::Operation(u32::MAX),
    ];
    let ids: BTreeSet<u64> = kinds.iter().map(|k| k.node_id()).collect();
    assert_eq!(ids.len(), kinds.len());
    for kind in kinds {
        assert_eq!(NodeKind::from_node_id(kind.node_id()), Some(kind));
    }
    assert_eq!(NodeKind::from_node_id(0), None);
    assert_eq!(NodeKind::from_node_id(9 << 32), None);
}

#[test]
fn the_stock_marker_stands_among_its_setups_operations() {
    use crate::stock::StockAt;
    let job = job();
    let none = BTreeSet::new();
    let at_end = rows_with_stock(&job, &|_| Status::UpToDate, &none, &|s| (s == 1).then_some(StockAt::End));
    assert_eq!(
        kinds(&at_end)[3..7],
        [NodeKind::Setup(1), NodeKind::Operation(1), NodeKind::Operation(3), NodeKind::Stock(1)],
        "at the end, after the setup's last operation"
    );
    let after_first = rows_with_stock(&job, &|_| Status::UpToDate, &none, &|_| Some(StockAt::After(1)));
    assert_eq!(kinds(&after_first)[3..7], [NodeKind::Setup(1), NodeKind::Operation(1), NodeKind::Stock(1), NodeKind::Operation(3)]);
    let start = rows_with_stock(&job, &|_| Status::UpToDate, &none, &|_| Some(StockAt::Start));
    assert_eq!(kinds(&start)[3..5], [NodeKind::Setup(1), NodeKind::Stock(1)]);
    assert!(kinds(&start).contains(&NodeKind::Stock(2)), "every setup has its own marker");
    for kind in [NodeKind::Stock(1), NodeKind::Stock(u32::MAX)] {
        assert_eq!(NodeKind::from_node_id(kind.node_id()), Some(kind));
    }
    assert_eq!(NodeKind::Stock(2).key(), "stock:2");
    assert!(menu(NodeKind::Stock(1)).iter().any(|e| e.action == Action::StockTransparent));
    assert!(menu(NodeKind::Operation(1)).iter().any(|e| e.action == Action::StockHere));
}
