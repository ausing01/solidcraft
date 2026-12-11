//! Merging what the readers read into one catalogue: one entry per maker and EDP.
//!
//! ESPRIT outranks NX, which outranks Fusion. The highest-ranked value is kept and a lower one
//! only fills an empty field; where two sources both have a value and they differ (beyond 0.005 mm
//! or 0.01°), the catalogue records it. One exception: a tool listed both as a barrel and as a
//! plain ball is the barrel (the disagreement is still recorded). Reading order does not matter:
//! each key's tools are ranked before they are merged, and ties are broken by content, not by
//! arrival.

use std::collections::BTreeMap;

use crate::gdml::ToolOutline;
use crate::{CatalogError, CatalogTool, Kind, MAX_CATALOGUE, Read, Source};

/// Lengths closer than this (mm) agree.
pub const LENGTH_TOLERANCE: f64 = 0.005;
/// Angles closer than this (degrees) agree.
pub const ANGLE_TOLERANCE: f64 = 0.01;

type Key = (String, String);

/// A maker's name as the catalogue compares it: lowercase letters and digits, with a trailing
/// "solutions", "tools" or "tool" taken off, so "HARVEY TOOL" and "Harvey Tool" are one maker.
pub fn maker_key(maker: &str) -> String {
    let squashed: String = maker.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    for suffix in ["solutions", "tools", "tool"] {
        if let Some(stem) = squashed.strip_suffix(suffix)
            && !stem.is_empty()
        {
            return stem.to_string();
        }
    }
    squashed
}

fn key(maker: &str, edp: &str) -> Key {
    (maker_key(maker), edp.trim().to_string())
}

/// Two sources' values for one field of one tool that differ.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Disagreement {
    pub maker: String,
    pub edp: String,
    pub field: &'static str,
    pub kept: String,
    pub kept_source: Source,
    pub dropped: String,
    pub dropped_source: Source,
}

/// The merged catalogue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Built {
    /// Sorted by maker key and EDP.
    pub entries: Vec<CatalogTool>,
    /// Sorted by maker, EDP and field.
    pub disagreements: Vec<Disagreement>,
    /// Entries that took an outline.
    pub outlines_attached: usize,
    /// Outlines whose maker and EDP no entry has.
    pub outlines_unmatched: usize,
}

/// Tools and outlines gathered from any number of files, in any order.
#[derive(Debug, Clone, Default)]
pub struct Catalogue {
    tools: BTreeMap<Key, Vec<CatalogTool>>,
    repeats: Vec<CatalogTool>,
    outlines: BTreeMap<Key, ToolOutline>,
    count: usize,
}

impl Catalogue {
    pub fn new() -> Self {
        Self::default()
    }

    fn room(&mut self, n: usize) -> Result<(), CatalogError> {
        self.count = self.count.saturating_add(n);
        if self.count > MAX_CATALOGUE {
            return crate::refuse(format!("a catalogue takes at most {MAX_CATALOGUE} tools"));
        }
        Ok(())
    }

    /// Adds one file's tools (any reader's).
    pub fn add(&mut self, read: Read<CatalogTool>) -> Result<(), CatalogError> {
        self.room(read.items.len() + read.repeats.len())?;
        for t in read.items {
            self.tools.entry(key(&t.maker, &t.edp)).or_default().push(t);
        }
        self.repeats.extend(read.repeats);
        Ok(())
    }

    /// Adds one `.gdml` file's outlines. Two files may draw the same tool (one library is a copy of
    /// another); one copy is kept, chosen by content.
    pub fn add_outlines(&mut self, read: Read<ToolOutline>) -> Result<(), CatalogError> {
        self.room(read.items.len())?;
        for o in read.items {
            let k = key(&o.maker, &o.edp);
            match self.outlines.get(&k) {
                Some(have) if *have == o || tie(have) <= tie(&o) => {}
                _ => {
                    self.outlines.insert(k, o);
                }
            }
        }
        Ok(())
    }

    /// Merges everything added so far.
    pub fn build(&self) -> Built {
        let mut built = Built::default();
        let mut index: BTreeMap<&Key, usize> = BTreeMap::new();
        let mut repeats: BTreeMap<Key, Vec<&CatalogTool>> = BTreeMap::new();
        for r in &self.repeats {
            repeats.entry(key(&r.maker, &r.edp)).or_default().push(r);
        }
        for (k, group) in &self.tools {
            let mut ranked: Vec<&CatalogTool> = group.iter().collect();
            if ranked.len() > 1 {
                ranked.sort_by_cached_key(|t| (best_rank(t), tie(*t)));
            }
            let mut members: Vec<(&CatalogTool, bool)> = ranked.into_iter().map(|t| (t, true)).collect();
            if let Some(rs) = repeats.get_mut(k) {
                rs.sort_by_cached_key(|t| tie(*t));
                members.extend(rs.iter().map(|t| (*t, false)));
            }
            if let Some(entry) = merge(&members, &mut built.disagreements) {
                index.insert(k, built.entries.len());
                built.entries.push(entry);
            }
        }
        for (k, outline) in &self.outlines {
            match index.get(k).and_then(|i| built.entries.get_mut(*i)) {
                Some(entry) => {
                    if attach(entry, outline) {
                        built.outlines_attached += 1;
                    }
                }
                None => built.outlines_unmatched += 1,
            }
        }
        built.disagreements.sort();
        built
    }
}

fn best_rank(t: &CatalogTool) -> u8 {
    t.sources.iter().map(|s| s.rank()).min().unwrap_or(u8::MAX)
}

/// A tie-break that depends only on content.
fn tie<T: std::fmt::Debug>(t: &T) -> String {
    format!("{t:?}")
}

/// Puts an outline on its entry: every cutting solid, and the other solids no wider than the
/// tool's own shank (the files draw the shank at a holder-size placeholder). With no shank
/// diameter known, every solid is kept.
fn attach(entry: &mut CatalogTool, outline: &ToolOutline) -> bool {
    let limit = entry.shank_diameter.map(|d| d / 2.0 + LENGTH_TOLERANCE);
    let solids: Vec<_> = outline.solids.iter().filter(|s| s.cutting || limit.is_none_or(|l| s.widest() <= l)).cloned().collect();
    if solids.is_empty() {
        return false;
    }
    entry.outline = solids;
    if !entry.sources.contains(&Source::Gdml) {
        entry.sources.push(Source::Gdml);
    }
    true
}

fn source(t: &CatalogTool) -> Source {
    t.sources.first().copied().unwrap_or(Source::Fusion)
}

fn lengths_agree(a: &f64, b: &f64) -> bool {
    (a - b).abs() <= LENGTH_TOLERANCE
}

fn angles_agree(a: &f64, b: &f64) -> bool {
    (a - b).abs() <= ANGLE_TOLERANCE
}

fn show_number(v: &f64) -> String {
    format!("{v:.4}")
}

/// One field's merge: the first member with a value keeps it; members that may fill (`true`) set
/// it when nobody before them had one; every later value that differs is recorded.
fn field<T: Clone>(
    members: &[(&CatalogTool, bool)],
    merged: &mut CatalogTool,
    name: &'static str,
    get: fn(&CatalogTool) -> Option<T>,
    set: fn(&mut CatalogTool, T),
    same: fn(&T, &T) -> bool,
    show: fn(&T) -> String,
    out: &mut Vec<Disagreement>,
) {
    let mut kept: Option<(T, Source)> = None;
    for (t, fills) in members {
        let Some(v) = get(t) else { continue };
        match &kept {
            None if *fills => kept = Some((v, source(t))),
            None => {}
            Some((k, ks)) if !same(k, &v) => {
                out.push(Disagreement {
                    maker: merged.maker.clone(),
                    edp: merged.edp.clone(),
                    field: name,
                    kept: show(k),
                    kept_source: *ks,
                    dropped: show(&v),
                    dropped_source: source(t),
                });
            }
            Some(_) => {}
        }
    }
    if let Some((k, _)) = kept {
        set(merged, k);
    }
}

/// A tool listed both as a barrel and as a plain ball is the barrel (the more specific kind),
/// whichever ranks higher; the disagreement is still recorded, with the barrel kept. Its profile
/// comes from the barrel listing, even one skipped as a repeat.
fn barrel_over_ball(members: &[(&CatalogTool, bool)], m: &mut CatalogTool, out: &mut [Disagreement]) {
    if m.kind != Kind::Ball {
        return;
    }
    let Some((barrel, _)) = members.iter().find(|(t, _)| t.kind.is_barrel()) else { return };
    m.kind = barrel.kind;
    if m.barrel.is_empty() {
        m.barrel = barrel.barrel;
    }
    // `field` recorded ball as kept: turn the barrel's record round.
    let barrel_name = barrel.kind.name();
    if let Some(d) = out.iter_mut().rev().find(|d| d.field == "kind" && d.edp == m.edp && d.maker == m.maker && d.dropped == barrel_name) {
        std::mem::swap(&mut d.kept, &mut d.dropped);
        std::mem::swap(&mut d.kept_source, &mut d.dropped_source);
    }
}

fn merge(members: &[(&CatalogTool, bool)], out: &mut Vec<Disagreement>) -> Option<CatalogTool> {
    let (first, _) = members.first()?;
    let mut m = (*first).clone();
    m.sources.clear();
    for (t, fills) in members {
        if *fills {
            for s in &t.sources {
                if !m.sources.contains(s) {
                    m.sources.push(*s);
                }
            }
        }
    }
    m.sources.sort_by_key(|s| s.rank());

    let fill_text = |get: fn(&CatalogTool) -> &str| -> Option<String> {
        members.iter().filter(|(_, f)| *f).map(|(t, _)| get(t)).find(|s| !s.is_empty()).map(str::to_string)
    };
    if let Some(d) = fill_text(|t| &t.description) {
        m.description = d;
    }
    if let Some(g) = fill_text(|t| &t.group) {
        m.group = g;
    }
    m.coating = fill_text(|t| t.coating.as_deref().unwrap_or(""));
    m.product_link = fill_text(|t| t.product_link.as_deref().unwrap_or(""));

    field(members, &mut m, "kind", |t| Some(t.kind), |m, v| m.kind = v, |a, b| a == b, |k| k.name().to_string(), out);
    barrel_over_ball(members, &mut m, out);
    field(members, &mut m, "flutes", |t| t.flutes, |m, v| m.flutes = Some(v), |a, b| a == b, |n| n.to_string(), out);

    macro_rules! length {
        ($name:literal, $($f:ident).+, required) => {
            field(members, &mut m, $name, |t| Some(t.$($f).+), |m, v| m.$($f).+ = v, lengths_agree, show_number, out)
        };
        ($name:literal, $($f:ident).+) => {
            field(members, &mut m, $name, |t| t.$($f).+, |m, v| m.$($f).+ = Some(v), lengths_agree, show_number, out)
        };
    }
    macro_rules! angle {
        ($name:literal, $($f:ident).+) => {
            field(members, &mut m, $name, |t| t.$($f).+, |m, v| m.$($f).+ = Some(v), angles_agree, show_number, out)
        };
    }
    length!("diameter", diameter, required);
    length!("corner_radius", corner_radius);
    length!("chamfer_leg", chamfer_leg);
    length!("tip_diameter", tip_diameter);
    length!("length_of_cut", length_of_cut);
    length!("reach", reach);
    length!("neck_diameter", neck_diameter);
    length!("overall_length", overall_length);
    length!("shank_diameter", shank_diameter);
    angle!("taper_angle", taper_angle);
    angle!("included_angle", included_angle);
    angle!("helix_angle", helix_angle);
    length!("barrel.profile_radius", barrel.profile_radius);
    length!("barrel.tip_radius", barrel.tip_radius);
    length!("barrel.upper_radius", barrel.upper_radius);
    angle!("barrel.profile_angle", barrel.profile_angle);
    Some(m)
}
