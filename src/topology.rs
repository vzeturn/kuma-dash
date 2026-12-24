//! Uplink of each device: from TOPOLOGY_FILE where listed, otherwise inferred from type and location.
use crate::metrics::Monitor;
use std::collections::HashMap;

/// CSV `device_name,uplink_name`. An empty uplink marks the top of the tree.
pub fn parse_file(text: &str) -> HashMap<String, String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(','))
        .map(|(d, u)| (d.trim().to_string(), u.trim().to_string()))
        .filter(|(d, _)| !d.is_empty() && !d.starts_with('#'))
        .collect()
}

/// Returns, per monitor id, (uplink id, true if inferred).
pub fn uplinks(monitors: &[Monitor], file: &HashMap<String, String>) -> HashMap<String, (Option<String>, bool)> {
    let mut sorted: Vec<&Monitor> = monitors.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let find = |f: &dyn Fn(&Monitor) -> bool| sorted.iter().copied().find(|m| f(m));
    let is = |m: &Monitor, t: &str| m.device_type == t;
    let edge = || find(&|x| is(x, "FW")).or_else(|| find(&|x| is(x, "RTR")));
    let core = |b: &str| find(&|x| is(x, "CORE") && x.building == b).or_else(|| find(&|x| is(x, "CORE"))).or_else(edge);
    // Building distribution switch: first switch in that building's server room.
    let dist = |b: &str| find(&|x| is(x, "SW") && x.building == b && x.zone == "Server room");
    // First switch at a location.
    let head = |m: &Monitor| find(&|x| is(x, "SW") && x.area == m.area);

    let mut out: HashMap<String, (Option<String>, bool)> = HashMap::new();
    for m in monitors {
        if let Some(up) = file.get(&m.name) {
            let id = find(&|x| &x.name == up && x.id != m.id).map(|x| x.id.clone());
            // An unknown name falls through to inference.
            if up.is_empty() || id.is_some() {
                out.insert(m.id.clone(), (id, false));
                continue;
            }
        }
        // Every inferred link goes to a strictly higher level, so no loops.
        let up = match m.device_type.as_str() {
            "RTR" => None,
            "FW" => find(&|x| is(x, "RTR")),
            "CORE" => edge(),
            _ if !m.conforming && m.building == "Unclassified" => None,
            "SW" if dist(&m.building).is_some_and(|d| d.id == m.id) => core(&m.building),
            "SW" => match head(m) {
                Some(h) if h.id != m.id => Some(h),
                _ => dist(&m.building).or_else(|| core(&m.building)),
            },
            _ => head(m).or_else(|| dist(&m.building)).or_else(|| core(&m.building)),
        };
        out.insert(m.id.clone(), (up.map(|x| x.id.clone()), true));
    }
    // A hand-written file may contain loops; cut them.
    for m in monitors {
        let mut seen = vec![m.id.clone()];
        let mut cur = m.id.clone();
        while let Some(next) = out.get(&cur).and_then(|e| e.0.clone()) {
            if seen.contains(&next) {
                out.insert(cur.clone(), (None, false));
                break;
            }
            seen.push(next.clone());
            cur = next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str) -> Monitor {
        let text = format!("monitor_status{{monitor_id=\"{name}\",monitor_name=\"{name}\",monitor_type=\"ping\"}} 1");
        crate::metrics::parse(&text).remove(0)
    }

    #[test]
    fn infers_and_overrides() {
        let list: Vec<Monitor> = ["B1-SR-IDF1-FW-01", "B1-SR-IDF1-CORE-01", "B2-SF-LINE03-SW-01", "B2-SF-LINE03-AP-01"]
            .map(m)
            .into();
        let up = uplinks(&list, &HashMap::new());
        let of = |n: &str| up[n].0.as_deref();
        assert_eq!(of("B2-SF-LINE03-AP-01"), Some("B2-SF-LINE03-SW-01"));
        assert_eq!(of("B2-SF-LINE03-SW-01"), Some("B1-SR-IDF1-CORE-01"));
        assert_eq!(of("B1-SR-IDF1-CORE-01"), Some("B1-SR-IDF1-FW-01"));
        assert_eq!(of("B1-SR-IDF1-FW-01"), None);

        let file = parse_file("device,uplink\nB1-SR-IDF1-FW-01,B2-SF-LINE03-AP-01\n");
        let up = uplinks(&list, &file);
        // The loop FW -> AP -> SW -> CORE -> FW is cut.
        assert!(up.values().any(|e| e == &(None, false)));
    }
}
