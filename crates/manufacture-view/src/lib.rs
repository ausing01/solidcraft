//! SolidCraft Manufacture's interface as data, without a window: the job tree's rows and the
//! state of each toolpath ([`tree`]), and the forms of the tool library, the setup dialog and the
//! operation panel ([`forms`]), and the stock model's marker, look and the simulation
//! player ([`stock`]). The egui crate draws these; keeping them here lets them be tested
//! on their own.
//!
//! Nothing here panics on hostile input: a job or a reply that does not read gives defaults.

pub mod forms;
pub mod stock;
pub mod tree;
