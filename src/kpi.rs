//! Reliability KPIs derived from up/down events and ping latency only.
use std::collections::BTreeMap;

use rusqlite::{Connection, Result as Res};
use serde_json::{json, Value};

use crate::{db, metrics::Monitor};

/// A device with this many separate outages in the period counts as unstable.
pub const FLAPPING: usize = 3;
const BUCKETS: i64 = 24;

#[derive(Default)]
struct Totals {
    up: i64,
    down: i64,
    outages: usize,
}

impl Totals {
    fn availability(&self) -> Option<f64> {
        (self.up + self.down > 0).then(|| self.up as f64 / (self.up + self.down) as f64)
    }
    fn mtbf(&self) -> Option<i64> {
        (self.outages > 0).then(|| self.up / self.outages as i64)
    }
    fn mttr(&self) -> Option<i64> {
        (self.outages > 0).then(|| self.down / self.outages as i64)
    }
}

/// `target` is the availability objective as a fraction, e.g. 0.995.
pub fn build(c: &Connection, monitors: &[Monitor], from: i64, to: i64, target: f64) -> Res<Value> {
    let width = ((to - from) / BUCKETS).max(1);
    let mut site = Totals::default();
    let mut heat: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut devices = Vec::new();
    let (mut measured, mut meeting, mut flapping) = (0, 0, 0);
    let mut latency = c.prepare("SELECT SUM(total)/SUM(n), MAX(peak) FROM latency WHERE id=?1 AND b>=?2")?;

    for m in monitors {
        let mut t = Totals::default();
        let row = heat.entry(format!("{} {}", m.building, m.zone)).or_insert_with(|| vec![0; BUCKETS as usize]);
        for (status, a, b) in db::segments(c, &m.id, from, to)? {
            match status {
                1 => t.up += b - a,
                0 => {
                    t.down += b - a;
                    t.outages += 1;
                    for (i, cell) in row.iter_mut().enumerate() {
                        let start = from + i as i64 * width;
                        *cell += (b.min(start + width) - a.max(start)).max(0);
                    }
                }
                _ => {}
            }
        }
        let availability = t.availability();
        if let Some(v) = availability {
            measured += 1;
            meeting += i64::from(v >= target);
        }
        flapping += i64::from(t.outages >= FLAPPING);
        let (avg, peak): (Option<f64>, Option<f64>) = latency.query_row((&m.id, from), |r| Ok((r.get(0)?, r.get(1)?)))?;
        devices.push(json!({ "id": m.id, "name": m.name, "area": m.area, "availability": availability,
            "outages": t.outages, "downtime": t.down, "mtbf": t.mtbf(), "mttr": t.mttr(),
            "latency": avg, "peak": peak }));
        site.up += t.up;
        site.down += t.down;
        site.outages += t.outages;
    }

    // The same figures for the period before, to show the direction of travel.
    let mut before = Totals::default();
    for m in monitors {
        for (status, a, b) in db::segments(c, &m.id, from - (to - from), from)? {
            match status {
                1 => before.up += b - a,
                0 => {
                    before.down += b - a;
                    before.outages += 1;
                }
                _ => {}
            }
        }
    }

    // Error budget: the downtime the objective allows, and how much of it is used.
    let allowed = (1.0 - target) * (site.up + site.down) as f64;
    Ok(json!({
        "devices": devices,
        "heat": heat.into_iter().map(|(name, cells)| json!({ "name": name, "cells": cells })).collect::<Vec<_>>(),
        "summary": {
            "target": target, "measured": measured, "meeting": meeting, "flapping": flapping,
            "budget_used": (allowed > 0.0).then(|| site.down as f64 / allowed),
            "availability": site.availability(), "previous_availability": before.availability(),
            "outages": site.outages, "previous_outages": (before.up + before.down > 0).then_some(before.outages),
            "mtbf": site.mtbf(), "mttr": site.mttr(),
        },
    }))
}
