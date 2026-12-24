//! Parser for Uptime Kuma's Prometheus output (/metrics).
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Monitor {
    pub id: String,
    pub name: String,
    /// "Building / Zone / Location", used by incidents and reports
    pub area: String,
    pub building: String,
    pub zone: String,
    pub location: String,
    pub device_type: String,
    /// Name follows BUILDING-ZONE-LOCATION-TYPE-NN
    pub conforming: bool,
    pub kind: String,
    /// P1..P4: `severity` tag, otherwise derived from type and zone
    pub severity: String,
    /// 0 = down, 1 = up, 2 = pending, 3 = maintenance
    pub status: u8,
    pub ping_ms: Option<f64>,
    pub uptime_30d: Option<f64>,
}

/// Split `name{k="v",...} 1` into (name, labels, value).
fn parse_line(line: &str) -> Option<(&str, HashMap<String, String>, f64)> {
    let (name, rest) = line.split_once('{')?;
    let mut labels = HashMap::new();
    let mut chars = rest.char_indices();
    let mut key = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '}' => {
                let value = rest[i + 1..].split_whitespace().next()?.parse().ok()?;
                return Some((name, labels, value));
            }
            ',' => {}
            '=' => {
                if chars.next()?.1 != '"' {
                    return None;
                }
                let mut val = String::new();
                loop {
                    match chars.next()?.1 {
                        '"' => break,
                        '\\' => match chars.next()?.1 {
                            'n' => val.push('\n'),
                            other => val.push(other),
                        },
                        other => val.push(other),
                    }
                }
                labels.insert(std::mem::take(&mut key), val);
            }
            other => key.push(other),
        }
    }
    None
}

const ZONES: [(&str, &str); 3] = [("OF", "Office"), ("SF", "Shopfloor"), ("SR", "Server room")];
const TYPES: [&str; 10] = ["FW", "RTR", "CORE", "SW", "AP", "SRV", "UPS", "PRN", "CAM", "PC"];

/// Default severity by type and zone (see docs/STANDARD.md). The `severity` tag wins.
fn default_severity(device_type: &str, zone: &str) -> &'static str {
    let production = zone == "Shopfloor" || zone == "Server room";
    match device_type {
        "FW" | "RTR" | "CORE" | "SRV" => "P1",
        "SW" | "AP" | "UPS" | "PRN" | "PC" if production => "P2",
        "PRN" | "CAM" | "PC" => "P4",
        _ => "P3",
    }
}

/// Read names like `B1-SF-LINE03-AP-01`; Kuma tags override individual parts.
fn classify(m: &mut Monitor, labels: &HashMap<String, String>) {
    let parts: Vec<&str> = m.name.split('-').collect();
    let (mut building, mut zone, mut location, mut device_type) = (None, None, None, None);
    if let [b, z, l, t, n] = parts[..] {
        let z = ZONES.iter().find(|x| x.0 == z).map(|x| x.1);
        let ok = !b.is_empty() && !l.is_empty() && TYPES.contains(&t) && n.len() >= 2 && n.bytes().all(|c| c.is_ascii_digit());
        if let (Some(z), true) = (z, ok) {
            m.conforming = true;
            (building, zone, location, device_type) =
                (Some(b.to_string()), Some(z.to_string()), Some(l.to_string()), Some(t.to_string()));
        }
    }
    let tag = |k: &str| labels.get(k).filter(|v| !v.is_empty()).cloned();
    m.building = tag("building").or(building).unwrap_or_else(|| "Unclassified".into());
    let zone = tag("zone").map(|v| ZONES.iter().find(|x| x.0.eq_ignore_ascii_case(&v)).map_or(v, |x| x.1.to_string())).or(zone);
    m.zone = zone.unwrap_or_else(|| "Other".into());
    m.location = tag("location").or(location).unwrap_or_else(|| "Other".into());
    m.device_type = tag("device").map(|v| v.to_ascii_uppercase()).or(device_type).unwrap_or_else(|| "OTHER".into());
    m.area = format!("{} / {} / {}", m.building, m.zone, m.location);
    m.severity = tag("severity")
        .map(|v| v.to_ascii_uppercase())
        .filter(|v| matches!(v.as_str(), "P1" | "P2" | "P3" | "P4"))
        .unwrap_or_else(|| default_severity(&m.device_type, &m.zone).to_string());
}

pub fn parse(text: &str) -> Vec<Monitor> {
    let mut map: BTreeMap<String, Monitor> = BTreeMap::new();
    let mut has_status = std::collections::HashSet::new();
    for line in text.lines().filter(|l| l.starts_with("monitor_")) {
        let Some((metric, labels, value)) = parse_line(line) else { continue };
        let name = labels.get("monitor_name").cloned().unwrap_or_default();
        let id = labels.get("monitor_id").cloned().unwrap_or_else(|| name.clone());
        // "group" monitors only organise others; they are not devices.
        if labels.get("monitor_type").map(String::as_str) == Some("group") {
            continue;
        }
        let m = map.entry(id.clone()).or_insert_with(|| {
            let mut m = Monitor {
                id: id.clone(),
                kind: labels.get("monitor_type").cloned().unwrap_or_default(),
                name,
                ..Default::default()
            };
            classify(&mut m, &labels);
            m
        });
        match metric {
            "monitor_status" if (0.0..=3.0).contains(&value) => {
                m.status = value as u8;
                has_status.insert(id);
            }
            "monitor_response_time" if value >= 0.0 => m.ping_ms = Some(value),
            "monitor_uptime_ratio" if labels.get("window").map(String::as_str) == Some("30d") => {
                m.uptime_30d = Some(value)
            }
            _ => {}
        }
    }
    map.into_values().filter(|m| has_status.contains(&m.id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kuma_metrics() {
        let text = r#"# TYPE monitor_status gauge
monitor_status{monitor_id="1",monitor_name="B1-SF-LINE03-AP-01",monitor_type="ping"} 0
monitor_response_time{monitor_id="1",monitor_name="x",monitor_type="ping"} -1
monitor_status{building="B2",zone="of",severity="p1",monitor_id="2",monitor_name="front \"desk\", {old}",monitor_type="ping"} 1
monitor_uptime_ratio{monitor_id="2",monitor_name="x",monitor_type="ping",window="30d"} 0.99
monitor_status{monitor_id="3",monitor_name="nhom",monitor_type="group"} 1
"#;
        let m = parse(text);
        assert_eq!(m.len(), 2);
        assert!(m[0].conforming && !m[1].conforming);
        assert_eq!((m[0].area.as_str(), m[0].severity.as_str(), m[0].ping_ms), ("B1 / Shopfloor / LINE03", "P2", None));
        assert_eq!(m[1].name, "front \"desk\", {old}");
        assert_eq!((m[1].zone.as_str(), m[1].severity.as_str(), m[1].uptime_30d), ("Office", "P1", Some(0.99)));
    }
}
