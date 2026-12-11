//! Reads tool library files into one catalogue and prints the counts, disagreements and named
//! tools, to check the readers against real files kept outside the repository.
//!
//! ```text
//! cargo run --release -p solidcraft-manufacture-catalog --example catalog_report -- \
//!     --maker "Harvey Tool" harvey/*.etl harvey/*.gdml harvey/*.json \
//!     --maker Helical helical/*.dat --show 953610-C3,24110 --disagreements
//! ```
//!
//! `--maker` names the maker for the `.etl` and `.gdml` files after it (those files don't name
//! one); `.json` and `.dat` files name their own. Each file's family is its name without the
//! extension.

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use solidcraft_manufacture_catalog::{Catalogue, Skipped, Source, read_etl, read_fusion, read_gdml, read_nx};

fn main() {
    let mut out = std::io::stdout().lock();
    let started = Instant::now();
    let mut maker = String::new();
    let mut show: Vec<String> = Vec::new();
    let mut list_disagreements = false;
    let mut catalogue = Catalogue::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--maker" => maker = args.next().unwrap_or_default(),
            "--show" => show = args.next().unwrap_or_default().split(',').map(str::to_string).collect(),
            "--disagreements" => list_disagreements = true,
            path => read_file(path, &maker, &mut catalogue, &mut out),
        }
    }
    let built = catalogue.build();
    let mut by_sources: std::collections::BTreeMap<String, usize> = Default::default();
    for e in &built.entries {
        let s: Vec<&str> = e.sources.iter().filter(|s| **s != Source::Gdml).map(|s| s.name()).collect();
        *by_sources.entry(format!("{} {}", e.maker.to_lowercase(), s.join("+"))).or_default() += 1;
    }
    let _ = writeln!(out, "\nmerged: {} entries", built.entries.len());
    for (k, n) in by_sources {
        let _ = writeln!(out, "  {k}: {n}");
    }
    let _ = writeln!(out, "outlines attached: {}, unmatched: {}", built.outlines_attached, built.outlines_unmatched);
    let _ = writeln!(out, "disagreements: {}", built.disagreements.len());
    if list_disagreements {
        for d in &built.disagreements {
            let _ = writeln!(
                out,
                "  {} {} {}: kept {} ({}), dropped {} ({})",
                d.maker,
                d.edp,
                d.field,
                d.kept,
                d.kept_source.name(),
                d.dropped,
                d.dropped_source.name()
            );
        }
    }
    for edp in &show {
        for e in built.entries.iter().filter(|e| &e.edp == edp) {
            let _ = writeln!(out, "\n{e:#?}");
        }
    }
    let _ = writeln!(out, "\ntook {:.2} s", started.elapsed().as_secs_f64());
}

fn read_file(path: &str, maker: &str, catalogue: &mut Catalogue, out: &mut impl Write) {
    let p = Path::new(path);
    let group = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    let text = match std::fs::read(p) {
        // Files are read as UTF-8, with anything else replaced, so a stray byte doesn't stop a file.
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            let _ = writeln!(out, "{path}: {e}");
            return;
        }
    };
    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or(path);
    let read = match ext.as_str() {
        "etl" => read_etl(&text, maker, &group),
        "json" => read_fusion(&text, &group),
        "dat" => read_nx(&text, name, &group),
        "gdml" => {
            match read_gdml(&text, maker) {
                Ok(r) => {
                    report(out, name, r.items.len(), &r.skipped, 0);
                    if let Err(e) = catalogue.add_outlines(r) {
                        let _ = writeln!(out, "{path}: {e}");
                    }
                }
                Err(e) => {
                    let _ = writeln!(out, "{name}: refused: {e}");
                }
            }
            return;
        }
        _ => {
            let _ = writeln!(out, "{path}: not a .etl, .gdml, .json or .dat file");
            return;
        }
    };
    match read {
        Ok(r) => {
            report(out, name, r.items.len(), &r.skipped, r.repeats.len());
            if let Err(e) = catalogue.add(r) {
                let _ = writeln!(out, "{path}: {e}");
            }
        }
        Err(e) => {
            let _ = writeln!(out, "{name}: refused: {e}");
        }
    }
}

fn report(out: &mut impl Write, name: &str, read: usize, skipped: &[Skipped], repeats: usize) {
    let _ = writeln!(out, "{name}: {read} read, {} skipped ({repeats} repeats)", skipped.len());
    for s in skipped.iter().take(20) {
        let _ = writeln!(out, "  at {}: {} {}", s.at, s.edp.as_deref().unwrap_or("-"), s.reason);
    }
}
