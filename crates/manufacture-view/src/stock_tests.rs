//! The stock marker, the stock look and the simulation player, without a window.

use serde_json::json;

use super::*;

/// One setup with three operations (the second suppressed), and a second setup with one.
fn job() -> Job {
    let op = |id: u32, setup: u32, suppressed: bool| {
        json!({
            "id": id, "name": format!("Op {id}"), "setup": setup, "tool": 1,
            "kind": {"type": "face", "margin": 2.0, "stepover": 0.6},
            "top": 0.0, "bottom": -1.0, "retract": 2.0, "stepdown": 1.0,
            "spindle_rpm": 8000.0, "feed": 600.0, "plunge_feed": 200.0, "coolant": false,
            "suppressed": suppressed
        })
    };
    let value = json!({
        "tools": [{"id": 1, "name": "6 mm end mill", "kind": "flat_end_mill", "diameter": 6.0}],
        "setups": [
            {"id": 1, "name": "Top", "work_offset": "G54", "stock": {"min": [0.0, 0.0, -10.0], "max": [60.0, 40.0, 0.0]}},
            {"id": 2, "name": "Bottom", "work_offset": "G55"}
        ],
        "operations": [op(1, 1, false), op(2, 1, true), op(4, 2, false), op(3, 1, false)]
    });
    match serde_json::from_value(value) {
        Ok(job) => job,
        Err(e) => panic!("test job does not read: {e}"),
    }
}

#[test]
fn the_marker_shows_the_stock_left_by_the_operations_above_it() {
    let job = job();
    assert_eq!(cut_by(&job, 1, StockAt::End), vec![1, 3], "the suppressed operation cuts nothing");
    assert_eq!(cut_by(&job, 1, StockAt::Start), Vec::<u32>::new());
    assert_eq!(cut_by(&job, 1, StockAt::After(1)), vec![1]);
    assert_eq!(cut_by(&job, 1, StockAt::After(2)), vec![1]);
    assert_eq!(cut_by(&job, 2, StockAt::End), vec![4]);
    // A marker after an operation that is gone falls back to the end.
    assert_eq!(cut_by(&job, 1, StockAt::After(99)), vec![1, 3]);
}

#[test]
fn dropping_the_marker_on_an_operation_puts_it_before_or_after_it() {
    let job = job();
    assert_eq!(drop_marker(&job, 1, 1, false), Some(StockAt::Start));
    assert_eq!(drop_marker(&job, 1, 1, true), Some(StockAt::After(1)));
    assert_eq!(drop_marker(&job, 1, 3, false), Some(StockAt::After(2)));
    assert_eq!(drop_marker(&job, 1, 3, true), Some(StockAt::End), "below the last operation it follows new ones");
    assert_eq!(drop_marker(&job, 1, 4, false), None, "operation 4 is in the other setup");
    assert_eq!(marker_index(&job, 1, StockAt::After(2)), 2);
    assert_eq!(marker_at_index(&job, 1, 2), StockAt::After(2));
}

#[test]
fn the_stock_shown_follows_the_selection() {
    let job = job();
    assert_eq!(shown_setup(&job, None, Some(4)), Some(2));
    assert_eq!(shown_setup(&job, Some(2), None), Some(2));
    assert_eq!(shown_setup(&job, None, None), Some(1));
    assert_eq!(shown_setup(&job, Some(9), Some(99)), Some(1), "rows that are gone fall back to the first setup");
}

#[test]
fn the_stock_button_steps_through_the_looks() {
    let mut look = StockLook::Hidden;
    let mut seen = Vec::new();
    for _ in 0..3 {
        look = look.next();
        seen.push(look);
    }
    assert_eq!(seen, vec![StockLook::Opaque, StockLook::Transparent, StockLook::Hidden]);
}

#[test]
fn the_player_plays_steps_and_stops_at_the_end() {
    let mut p = Player::new(100.0);
    p.tick(1.0);
    assert_eq!(p.seconds, 0.0, "paused");
    p.toggle();
    p.tick(0.1);
    assert!((p.seconds - 0.1 * p.rate()).abs() < 1e-12);
    p.tick(1e9);
    assert!(p.seconds <= 100.0 && p.seconds > 1.0, "a long frame is capped");
    p.seek(1e9);
    assert_eq!(p.seconds, 100.0);
    p.tick(1.0);
    assert!(!p.playing, "stops at the end");
    p.toggle();
    assert_eq!(p.seconds, 0.0, "playing at the end starts over");
    p.seek(f64::NAN);
    assert_eq!(p.seconds, 0.0);
    for _ in 0..20 {
        p.change_speed(true);
    }
    assert_eq!(p.rate(), 100.0);
    assert_eq!(Player::new(f64::NAN).duration, 0.0);
}

#[test]
fn the_step_buttons_go_to_operation_starts() {
    // Three operations of 3, 2 and 4 moves, each move a second long.
    let times: Vec<f64> = (1..=9).map(f64::from).collect();
    let spans = operation_spans(&times, &[(0, 3), (3, 2), (5, 4)]);
    assert_eq!(spans, vec![(0.0, 3.0), (3.0, 5.0), (5.0, 9.0)]);
    assert_eq!(operation_at(&spans, 4.0), Some(1));
    assert_eq!(step_operation(&spans, 4.0, true), Some(5.0));
    assert_eq!(step_operation(&spans, 4.0, false), Some(3.0));
    assert_eq!(step_operation(&spans, 3.0, false), Some(0.0));
    assert_eq!(step_operation(&spans, 0.0, false), Some(0.0));
    assert_eq!(step_operation(&spans, 6.0, true), Some(9.0), "past the last start: its end");
    assert_eq!(step_operation(&[], 1.0, true), None);
}
