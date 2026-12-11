//! The stock model outside the simulation, and the simulation's player, as data.
//!
//! Each setup has a stock marker in the job tree, a row among its operations like a rollback
//! bar. The stock drawn in the programming view is the setup's stock as the operations above the
//! marker leave it: drag the marker up to an earlier operation to see the stock that operation
//! starts from. A new setup's marker sits at the end, after every operation, and stays there as
//! operations are added. The stock is drawn hidden, opaque or see-through ([`StockLook`]).
//!
//! The simulation plays one setup's operations in the viewport; [`Player`] keeps its clock.
//!
//! Nothing here draws or computes geometry: the stock itself comes from solidcore's
//! `manufacture-geom` (`stock_after_operations`, `height_mesh`).

use solidcraft_manufacture_model::{Job, Operation};

/// How the stock model outside the simulation is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StockLook {
    /// Not drawn.
    Hidden,
    /// Drawn solid: it hides the part where material is left.
    Opaque,
    /// Drawn see-through over the part.
    #[default]
    Transparent,
}

impl StockLook {
    pub const ALL: [StockLook; 3] = [StockLook::Hidden, StockLook::Opaque, StockLook::Transparent];

    /// The next look, as the ribbon's Stock button steps through them: hidden, opaque,
    /// see-through, hidden again.
    pub fn next(self) -> StockLook {
        match self {
            StockLook::Hidden => StockLook::Opaque,
            StockLook::Opaque => StockLook::Transparent,
            StockLook::Transparent => StockLook::Hidden,
        }
    }

    /// The message id of the look's name.
    pub fn label_key(self) -> &'static str {
        match self {
            StockLook::Hidden => "manufacture.stock.hidden",
            StockLook::Opaque => "manufacture.stock.opaque",
            StockLook::Transparent => "manufacture.stock.transparent",
        }
    }
}

/// Where a setup's stock marker stands among its operations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StockAt {
    /// Before every operation: the raw stock.
    Start,
    /// After operation `id`.
    After(u32),
    /// After every operation, including ones added later.
    #[default]
    End,
}

/// The operations of `setup`, in the order they run.
pub fn setup_operations(job: &Job, setup: u32) -> Vec<&Operation> {
    job.operations.iter().filter(|o| o.setup == setup).collect()
}

/// How many of `setup`'s operations (suppressed ones too) stand above the marker. A marker after
/// an operation that is gone, or is in another setup now, falls back to the end.
pub fn marker_index(job: &Job, setup: u32, at: StockAt) -> usize {
    let ops = setup_operations(job, setup);
    match at {
        StockAt::Start => 0,
        StockAt::End => ops.len(),
        StockAt::After(id) => ops.iter().position(|o| o.id == id).map_or(ops.len(), |i| i + 1),
    }
}

/// The marker standing below the first `index` operations of `setup`, kept at the end when it is
/// below the last one so it follows new operations.
pub fn marker_at_index(job: &Job, setup: u32, index: usize) -> StockAt {
    let ops = setup_operations(job, setup);
    if index == 0 {
        StockAt::Start
    } else if index >= ops.len() {
        StockAt::End
    } else {
        ops.get(index - 1).map_or(StockAt::End, |o| StockAt::After(o.id))
    }
}

/// The marker dropped on operation `target`'s row: before it, or (`after`) below it. `None` when
/// the operation is not in `setup`: a marker only moves among its own setup's operations.
pub fn drop_marker(job: &Job, setup: u32, target: u32, after: bool) -> Option<StockAt> {
    let ops = setup_operations(job, setup);
    let i = ops.iter().position(|o| o.id == target)?;
    Some(marker_at_index(job, setup, if after { i + 1 } else { i }))
}

/// The operations whose cuts the stock above the marker shows: those above it, not suppressed.
pub fn cut_by(job: &Job, setup: u32, at: StockAt) -> Vec<u32> {
    let n = marker_index(job, setup, at);
    setup_operations(job, setup).into_iter().take(n).filter(|o| !o.suppressed).map(|o| o.id).collect()
}

/// The setup whose stock is drawn: the one of the selected setup or operation, or else the first.
pub fn shown_setup(job: &Job, selected_setup: Option<u32>, selected_operation: Option<u32>) -> Option<u32> {
    let of_op = selected_operation.and_then(|id| job.operation(id)).map(|o| o.setup);
    of_op.or(selected_setup).filter(|id| job.setup(*id).is_some()).or_else(|| job.setups.first().map(|s| s.id))
}

/// Playback speeds the player offers (times real machine time).
pub const SPEEDS: [f64; 7] = [1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0];

/// The simulation player's clock: where it is in machine time and how fast it runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Player {
    /// Machine time shown (seconds from the start of the setup's run).
    pub seconds: f64,
    /// Seconds of the whole run.
    pub duration: f64,
    pub playing: bool,
    /// Index into [`SPEEDS`].
    pub speed: usize,
}

impl Player {
    /// A player at the start of a run `duration` seconds long, paused, at 10×.
    pub fn new(duration: f64) -> Player {
        let duration = if duration.is_finite() { duration.max(0.0) } else { 0.0 };
        Player { seconds: 0.0, duration, playing: false, speed: 3 }
    }

    /// Times faster than the machine.
    pub fn rate(&self) -> f64 {
        SPEEDS.get(self.speed).copied().unwrap_or(10.0)
    }

    /// Moves the clock on by `wall` seconds of real time while playing; stops at the end.
    pub fn tick(&mut self, wall: f64) {
        if !self.playing || !(wall.is_finite() && wall > 0.0) {
            return;
        }
        self.seconds = (self.seconds + wall.min(0.25) * self.rate()).min(self.duration);
        if self.seconds >= self.duration {
            self.playing = false;
        }
    }

    /// Puts the clock at `seconds`, kept within the run.
    pub fn seek(&mut self, seconds: f64) {
        if seconds.is_finite() {
            self.seconds = seconds.clamp(0.0, self.duration);
        }
    }

    /// Play, or pause; playing at the end starts again from the beginning.
    pub fn toggle(&mut self) {
        if !self.playing && self.seconds >= self.duration {
            self.seconds = 0.0;
        }
        self.playing = !self.playing;
    }

    /// Faster (`up`) or slower, within [`SPEEDS`].
    pub fn change_speed(&mut self, up: bool) {
        self.speed = if up { (self.speed + 1).min(SPEEDS.len() - 1) } else { self.speed.saturating_sub(1) };
    }
}

/// The time each operation starts and ends in a run, from the end time of each move and the
/// first move and move count of each operation.
pub fn operation_spans(times: &[f64], ops: &[(usize, usize)]) -> Vec<(f64, f64)> {
    let at = |moves: usize| if moves == 0 { 0.0 } else { times.get(moves - 1).copied().unwrap_or_else(|| times.last().copied().unwrap_or(0.0)) };
    ops.iter().map(|(first, count)| (at(*first), at(first + count))).collect()
}

/// The operation running at `seconds`: the last whose span starts at or before it.
pub fn operation_at(spans: &[(f64, f64)], seconds: f64) -> Option<usize> {
    if spans.is_empty() {
        return None;
    }
    let i = spans.iter().rposition(|(start, _)| *start <= seconds).unwrap_or(0);
    // A run that has finished an operation shows it until the next one starts moving.
    Some(i)
}

/// The start of the operation after the one at `seconds` (`forward`), or of the one at
/// `seconds` (or the one before when already at its start): the player's step buttons.
pub fn step_operation(spans: &[(f64, f64)], seconds: f64, forward: bool) -> Option<f64> {
    let i = operation_at(spans, seconds)?;
    if forward {
        return Some(spans.get(i + 1).map_or_else(|| spans.last().map_or(0.0, |s| s.1), |s| s.0));
    }
    let start = spans.get(i).map_or(0.0, |s| s.0);
    if seconds - start > 1e-6 || i == 0 { Some(start) } else { spans.get(i - 1).map(|s| s.0) }
}

#[cfg(test)]
#[path = "stock_tests.rs"]
mod tests;
