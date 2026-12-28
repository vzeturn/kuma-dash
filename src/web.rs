//! API and static files.
use crate::{kpi, settings::{self, Settings}};
use crate::{auth::{Auth, Role, User}, db, metrics::Monitor, now};
use axum::{
    extract::{Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use rusqlite::Connection;
use serde::Deserialize;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Live {
    pub updated: Option<i64>,
    pub error: Option<String>,
    pub monitors: Vec<Monitor>,
}

pub struct App {
    /// From the settings file; `conf` adds what was saved in the dashboard.
    pub base: settings::Map,
    pub conf: std::sync::RwLock<Arc<Settings>>,
    pub db: Mutex<Connection>,
    pub live: Mutex<Live>,
    pub stale_after: i64,
    /// Present when the dashboard may manage Uptime Kuma
    pub kuma: Option<crate::kuma::Client>,
    pub snow_error: Mutex<Option<String>>,
}

impl App {
    pub fn conf(&self) -> Arc<Settings> {
        self.conf.read().unwrap().clone()
    }
}

pub const NO_DEVICES: &str = "No devices yet";

type S = State<Arc<App>>;
type ApiResult = Result<Response, ApiError>;

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        eprintln!("Database error: {e}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Database error".into())
    }
}

macro_rules! asset {
    ($path:literal, $type:literal) => {
        get(|| async { ([(header::CONTENT_TYPE, $type)], include_bytes!($path).as_slice()) })
    };
}

/// The same words as on the ISO, the boot menu and the console (docs/RELEASE-NAMING.md).
const PRODUCT: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(|| async { Html(include_str!("../static/index.html").replace("{{product}}", PRODUCT)) }))
        .route("/charts.js", asset!("../static/charts.js", "text/javascript; charset=utf-8"))
        .route("/tv.js", asset!("../static/tv.js", "text/javascript; charset=utf-8"))
        .route("/map.js", asset!("../static/map.js", "text/javascript; charset=utf-8"))
        .route("/manage.js", asset!("../static/manage.js", "text/javascript; charset=utf-8"))
        .route("/settings.js", asset!("../static/settings.js", "text/javascript; charset=utf-8"))
        .route("/app.js", asset!("../static/app.js", "text/javascript; charset=utf-8"))
        .route("/app.css", asset!("../static/app.css", "text/css; charset=utf-8"))
        .route("/latin-400.woff2", asset!("../static/fonts/latin-400.woff2", "font/woff2"))
        .route("/latin-700.woff2", asset!("../static/fonts/latin-700.woff2", "font/woff2"))
        .route("/vietnamese-400.woff2", asset!("../static/fonts/vietnamese-400.woff2", "font/woff2"))
        .route("/vietnamese-700.woff2", asset!("../static/fonts/vietnamese-700.woff2", "font/woff2"))
        .route("/logo", get(logo))
        .route("/api/brand", get(|State(a): S| async move { let c = a.conf(); Json(serde_json::json!({ "org": c.org, "logo": c.logo.is_some() })) }))
        .route("/api/snapshot", get(snapshot))
        .route("/api/incidents/{id}", post(update_incident))
        .route("/api/incidents/{id}/snow", post(snow_action))
        .route("/api/kuma", get(kuma_overview).post(kuma_action))
        .route("/api/settings", get(settings_view).post(settings_change))
        .route("/api/settings/snow-test", post(snow_test))
        .route("/api/trends", get(trends))
        .route("/api/report", get(report))
        .route("/api/report.csv", get(report_csv))
        .route("/api/audit", get(audit_log))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

/// Authenticate every request and add security headers.
async fn guard(State(app): S, mut req: Request, next: Next) -> Response {
    let conf = app.conf();
    let mut res = match tokio::task::block_in_place(|| conf.auth.identify(req.headers())) {
        Some(user) => {
            req.extensions_mut().insert(user);
            next.run(req).await
        }
        None => {
            let mut r = (StatusCode::UNAUTHORIZED, "Sign-in required").into_response();
            if matches!(conf.auth, Auth::Local(..)) {
                r.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"it-monitoring\""));
            }
            r
        }
    };
    let h = res.headers_mut();
    for (k, v) in [
        ("content-security-policy", "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
    ] {
        h.insert(k, HeaderValue::from_static(v));
    }
    res
}

async fn snapshot(State(app): S, Extension(user): Extension<User>) -> ApiResult {
    let conf = app.conf();
    let t = now();
    let (updated, error, monitors) = {
        let l = app.live.lock().unwrap();
        (l.updated, l.error.clone(), l.monitors.clone())
    };
    let c = app.db.lock().unwrap();
    let uplinks = crate::topology::uplinks(&monitors, &conf.topology);
    let mut devices = Vec::new();
    for m in monitors {
        let since = db::since(&c, &m.id)?;
        let mut v = serde_json::to_value(&m).unwrap_or_default();
        v["since"] = since.into();
        if let Some((uplink, inferred)) = uplinks.get(&m.id) {
            v["uplink"] = uplink.clone().into();
            v["inferred"] = (*inferred).into();
        }
        devices.push(v);
    }
    let mut incidents = Vec::new();
    for i in db::incidents(&c, &conf.sla, t, None)? {
        let ticket = db::snow_get(&c, i.id)?;
        let mut v = serde_json::to_value(&i).unwrap_or_default();
        v["snow"] = serde_json::to_value(ticket).unwrap_or_default();
        incidents.push(v);
    }
    Ok(Json(serde_json::json!({
        "user": user, "updated": updated, "error": error, "now": t,
        "stale": updated.is_none_or(|u| t - u > app.stale_after),
        "devices": devices,
        "managed": app.kuma.is_some(),
        "incidents": incidents,
        "snow": conf.snow.as_ref().map(|s| serde_json::json!({ "url": s.cfg.url, "error": *app.snow_error.lock().unwrap() })),
    }))
    .into_response())
}

fn kuma_client<'a>(app: &'a App, user: &User) -> Result<&'a crate::kuma::Client, ApiError> {
    if user.role < Role::Operator {
        return Err(ApiError(StatusCode::FORBIDDEN, "Not allowed".into()));
    }
    app.kuma.as_ref().ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Set KUMA_USER and KUMA_PASSWORD to manage Uptime Kuma here".into()))
}

async fn kuma_overview(State(app): S, Extension(user): Extension<User>) -> ApiResult {
    let kuma = kuma_client(&app, &user)?;
    let v = kuma.overview().await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(v).into_response())
}

async fn kuma_action(
    State(app): S,
    Extension(user): Extension<User>,
    headers: HeaderMap,
    Json(action): Json<crate::kuma::Action>,
) -> ApiResult {
    let kuma = kuma_client(&app, &user)?;
    if !headers.contains_key("x-requested-with") || (user.role < Role::Admin && !action.operator_may()) {
        return Err(ApiError(StatusCode::FORBIDDEN, "Not allowed".into()));
    }
    let what = action.describe();
    let result = kuma.run(action).await;
    let outcome = match &result {
        Ok(failed) if failed.is_empty() => "done".to_string(),
        Ok(failed) => format!("{} failed", failed.len()),
        Err(_) => "failed".into(),
    };
    db::audit(&app.db.lock().unwrap(), now(), &user.name, "kuma", &format!("{what}: {outcome}"))?;
    let failed = result.map_err(|e| ApiError(StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))?;
    Ok(Json(serde_json::json!({ "failed": failed })).into_response())
}

async fn settings_view(State(app): S, Extension(user): Extension<User>) -> ApiResult {
    if user.role < Role::Admin {
        return Err(ApiError(StatusCode::FORBIDDEN, "Admins only".into()));
    }
    Ok(Json(app.conf().view()).into_response())
}

/// Checks a change by building the new settings, then stores them and puts them into use at once.
async fn settings_change(
    State(app): S,
    Extension(user): Extension<User>,
    headers: HeaderMap,
    Json(change): Json<settings::Change>,
) -> ApiResult {
    if user.role < Role::Admin || !headers.contains_key("x-requested-with") {
        return Err(ApiError(StatusCode::FORBIDDEN, "Not allowed".into()));
    }
    let what = match &change {
        settings::Change::SaveUser { name, role, password } => {
            format!("user {name}, role {role}{}", if password.is_empty() { "" } else { ", new password" })
        }
        settings::Change::DeleteUser { name } => format!("user {name} deleted"),
        settings::Change::General { .. } => "general".into(),
        settings::Change::Sla { targets } => format!("SLA {targets:?}"),
        settings::Change::Snow { url, .. } => format!("ServiceNow {url}"),
        settings::Change::Cabling { uplinks } => format!("cabling, {} uplinks", uplinks.len()),
        settings::Change::Logo { data } => if data.is_empty() { "logo removed" } else { "logo" }.into(),
    };
    tokio::task::block_in_place(|| -> anyhow::Result<()> {
        let mut c = app.db.lock().unwrap(); // held throughout, so changes cannot overwrite each other
        let values = app.conf().apply(change)?;
        let mut stored = settings::stored(&c)?;
        stored.extend(values.clone());
        let next = Settings::build(&app.base, &stored)?;
        settings::store(&mut c, &values)?;
        db::audit(&c, now(), &user.name, "settings", &what)?;
        *app.conf.write().unwrap() = Arc::new(next);
        *app.snow_error.lock().unwrap() = None;
        Ok(())
    })
    .map_err(|e| ApiError(StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))?;
    Ok(Json(app.conf().view()).into_response())
}

async fn snow_test(State(app): S, Extension(user): Extension<User>, headers: HeaderMap) -> ApiResult {
    if user.role < Role::Admin || !headers.contains_key("x-requested-with") {
        return Err(ApiError(StatusCode::FORBIDDEN, "Not allowed".into()));
    }
    let conf = app.conf();
    let client = conf.snow.as_ref().ok_or_else(|| ApiError(StatusCode::UNPROCESSABLE_ENTITY, "Save an address and account first".into()))?;
    client.test().await.map_err(|e| ApiError(StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn logo(State(app): S) -> Response {
    match &app.conf().logo {
        Some((kind, data)) => ([(header::CONTENT_TYPE, kind.clone())], data.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct Update {
    owner: String,
    ticket: String,
    note: String,
}

async fn update_incident(
    State(app): S,
    Extension(user): Extension<User>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Json(u): Json<Update>,
) -> ApiResult {
    // A custom header makes browsers block cross-site forged requests (CSRF).
    if user.role < Role::Operator || !headers.contains_key("x-requested-with") {
        return Err(ApiError(StatusCode::FORBIDDEN, "Not allowed".into()));
    }
    if u.owner.len() > 100 || u.ticket.len() > 60 || u.note.len() > 2000 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "Input too long".into()));
    }
    let t = now();
    let c = app.db.lock().unwrap();
    let tx = c.unchecked_transaction()?;
    if !db::update_incident(&tx, id, &user.name, &u.owner, &u.ticket, &u.note, t)? {
        return Err(ApiError(StatusCode::NOT_FOUND, "Incident not found".into()));
    }
    let detail = format!("#{id} owner={:?} ticket={:?} note={:?}", u.owner, u.ticket, u.note);
    db::audit(&tx, t, &user.name, "incident-update", &detail)?;
    tx.commit()?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
struct SnowRequest {
    action: String,
    #[serde(default)]
    text: String,
}

async fn snow_action(
    State(app): S,
    Extension(user): Extension<User>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Json(r): Json<SnowRequest>,
) -> ApiResult {
    let conf = app.conf();
    if user.role < Role::Operator || !headers.contains_key("x-requested-with") {
        return Err(ApiError(StatusCode::FORBIDDEN, "Not allowed".into()));
    }
    let bad = |m: &str| ApiError(StatusCode::BAD_REQUEST, m.into());
    let client = conf.snow.as_ref().ok_or_else(|| bad("ServiceNow is not configured"))?;
    let text = r.text.trim().to_string();
    if text.len() > 2000 || (text.is_empty() && r.action != "create") {
        return Err(bad("Enter a note of up to 2000 characters"));
    }
    let action = match r.action.as_str() {
        "create" => crate::snow::Action::Create,
        "note" => crate::snow::Action::Note(text.clone()),
        "resolve" => crate::snow::Action::Resolve(text.clone()),
        _ => return Err(bad("Unknown action")),
    };
    let result = client.act(&app, id, &user.name, action).await;
    let outcome = match &result {
        Ok(()) => "ok".to_string(),
        Err(e) => format!("failed: {e}"),
    };
    let detail = format!("#{id} {} {text:?} {outcome}", r.action);
    db::audit(&app.db.lock().unwrap(), now(), &user.name, "snow-action", &detail)?;
    result.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
struct Range {
    hours: i64,
}

/// Charts, state timeline and per-type KPIs for the last N hours.
async fn trends(State(app): S, Query(q): Query<Range>) -> ApiResult {
    let conf = app.conf();
    let hours = q.hours.clamp(1, 168);
    let to = now();
    let from = to - hours * 3600;
    let step = (hours * 3600 / 60).max(60);
    let monitors = app.live.lock().unwrap().monitors.clone();
    let c = app.db.lock().unwrap();
    let report = db::device_report(&c, from, to)?;
    let incidents = db::incidents(&c, &conf.sla, to, Some((from, to)))?;

    // (devices, down now, up seconds, down seconds, incidents) per device type.
    let mut types: std::collections::BTreeMap<&str, (i64, i64, i64, i64, i64)> = Default::default();
    let mut timeline = Vec::new();
    // Up and down seconds per building and per zone.
    let mut areas: std::collections::BTreeMap<(&str, &str), (i64, i64)> = Default::default();
    for m in &monitors {
        let t = types.entry(&m.device_type).or_default();
        t.0 += 1;
        t.1 += i64::from(m.status == 0);
        if let Some(r) = report.iter().find(|r| r.monitor_id == m.id) {
            for key in [("Building", m.building.as_str()), ("Zone", m.zone.as_str())] {
                let a = areas.entry(key).or_default();
                a.0 += r.up_seconds;
                a.1 += r.down_seconds;
            }
            t.2 += r.up_seconds;
            t.3 += r.down_seconds;
            if r.down_seconds > 0 || m.status == 0 {
                timeline.push((r.down_seconds, m.name.clone(), db::segments(&c, &m.id, from, to)?));
            }
        }
        t.4 += incidents.iter().filter(|i| i.monitor_id == m.id).count() as i64;
    }
    timeline.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    timeline.truncate(15);
    let types: Vec<_> = types
        .into_iter()
        .map(|(k, v)| serde_json::json!({
            "type": k, "total": v.0, "down": v.1, "uptime": v.2, "downtime": v.3, "incidents": v.4,
            "availability": (v.2 + v.3 > 0).then(|| v.2 as f64 / (v.2 + v.3) as f64),
        }))
        .collect();
    Ok(Json(serde_json::json!({
        "from": from, "to": to, "step": step,
        "kpi": kpi::build(&c, &monitors, from, to, conf.slo)?,
        "series": db::series(&c, from, step)?,
        "types": types,
        "areas": areas.iter().map(|(k, v)| serde_json::json!({ "kind": k.0, "name": k.1,
            "availability": (v.0 + v.1 > 0).then(|| v.0 as f64 / (v.0 + v.1) as f64) })).collect::<Vec<_>>(),
        "timeline": timeline.iter().map(|t| serde_json::json!({ "name": t.1, "downtime": t.0, "segments": t.2 })).collect::<Vec<_>>(),
    }))
    .into_response())
}

#[derive(Deserialize)]
struct Month {
    month: String,
    #[serde(default)]
    kind: String,
}

/// Days from 1970-01-01 to the first of the month.
fn days(y: i64, m: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5;
    y.div_euclid(400) * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// "2026-12" to [month start, next month start) in local time, capped at now.
fn range(month: &str, tz: i64, now: i64) -> Result<(i64, i64), ApiError> {
    let bad = || ApiError(StatusCode::BAD_REQUEST, "Month must be YYYY-MM and not in the future".into());
    let (y, m) = month.split_once('-').ok_or_else(bad)?;
    let (y, m): (i64, i64) = (y.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) {
        return Err(bad());
    }
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    let from = days(y, m) * 86400 - tz;
    let to = (days(ny, nm) * 86400 - tz).min(now);
    if to <= from {
        return Err(bad());
    }
    Ok((from, to))
}

async fn report(State(app): S, Query(q): Query<Month>) -> ApiResult {
    let conf = app.conf();
    let t = now();
    let (from, to) = range(&q.month, conf.tz_offset, t)?;
    let c = app.db.lock().unwrap();
    let inc = db::incidents(&c, &conf.sla, t, Some((from, to)))?;
    let avg = |v: Vec<i64>| (!v.is_empty()).then(|| v.iter().sum::<i64>() / v.len() as i64);
    let met = inc.iter().filter(|i| !i.ack_breached && !i.resolve_breached).count();
    Ok(Json(serde_json::json!({
        "devices": db::device_report(&c, from, to)?,
        "incidents": inc.len(),
        "mtta": avg(inc.iter().filter_map(|i| i.acked.map(|a| a - i.started)).collect()),
        "mttr": avg(inc.iter().filter_map(|i| i.resolved.map(|r| r - i.started)).collect()),
        "sla_met": (!inc.is_empty()).then(|| met as f64 / inc.len() as f64),
        "sla": conf.sla,
    }))
    .into_response())
}

/// Quote a CSV cell and neutralise spreadsheet formulas.
fn cell(s: &str) -> String {
    let guard = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}

async fn report_csv(State(app): S, Extension(user): Extension<User>, Query(q): Query<Month>) -> ApiResult {
    let conf = app.conf();
    let t = now();
    let (from, to) = range(&q.month, conf.tz_offset, t)?;
    let c = app.db.lock().unwrap();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let kind = if q.kind == "incidents" { "incidents" } else { "devices" };
    let local = |ts: Option<i64>| -> Result<String, rusqlite::Error> {
        match ts {
            Some(ts) => c.query_row("SELECT datetime(?1,'unixepoch')", [ts + conf.tz_offset], |r| r.get(0)),
            None => Ok(String::new()),
        }
    };
    if kind == "incidents" {
        rows.push(["ID", "Severity", "Location", "Device", "Started", "Acknowledged", "Resolved", "Owner", "Ticket", "Note", "Response breached", "Resolution breached", "Estimated"].map(String::from).to_vec());
        for i in db::incidents(&c, &conf.sla, t, Some((from, to)))? {
            rows.push(vec![
                i.id.to_string(), i.severity, i.area, i.name,
                local(Some(i.started))?, local(i.acked)?, local(i.resolved)?,
                i.owner, i.ticket, i.note,
                i.ack_breached.to_string(), i.resolve_breached.to_string(), i.estimated.to_string(),
            ]);
        }
    } else {
        rows.push(["Location", "Device", "Availability %", "Coverage %", "Downtime min"].map(String::from).to_vec());
        for d in db::device_report(&c, from, to)? {
            rows.push(vec![
                d.area, d.name,
                d.availability.map(|a| format!("{:.3}", a * 100.0)).unwrap_or_default(),
                format!("{:.1}", d.coverage * 100.0),
                (d.down_seconds / 60).to_string(),
            ]);
        }
    }
    db::audit(&c, t, &user.name, "report-export", &format!("{kind} {}", q.month))?;
    let body: String = rows
        .iter()
        .map(|r| r.iter().map(|v| cell(v)).collect::<Vec<_>>().join(",") + "\r\n")
        .collect();
    let name = format!("attachment; filename=\"{kind}-{}.csv\"", q.month.replace(|ch: char| !ch.is_ascii_digit() && ch != '-', ""));
    Ok((
        [(header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, name)],
        format!("\u{feff}{body}"),
    )
        .into_response())
}

async fn audit_log(State(app): S, Extension(user): Extension<User>) -> ApiResult {
    if user.role < Role::Admin {
        return Err(ApiError(StatusCode::FORBIDDEN, "Admins only".into()));
    }
    let rows = db::audit_log(&app.db.lock().unwrap())?;
    Ok(Json(rows).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Design rules: palette colours, their 50%/25% tints and white only.
    #[test]
    fn stylesheet_uses_palette_only() {
        const ALLOWED: [&str; 12] = ["FDB913", "1C2B39", "0082C4", "003468", "7BBA3E", "F79228", "00A7B5",
            "8E959C", "C6CACE", "FBC994", "FDE4C9", "FFFFFF"];
        let css = include_str!("../static/app.css");
        for part in css.split(':').skip(1) {
            let value = part.split([';', '}']).next().unwrap_or("").trim();
            if let Some(hex) = value.strip_prefix('#') {
                assert!(ALLOWED.contains(&hex.to_ascii_uppercase().as_str()), "colour outside the palette #{hex}");
            }
        }
        for banned in ["rgb(", "hsl(", "gradient", "box-shadow", "text-shadow", "italic"] {
            let body = css.split_once("*/").map_or(css, |c| c.1);
            assert!(!body.contains(banned), "{banned} is not allowed");
        }
    }

    #[test]
    fn month_range_and_csv() {
        assert_eq!(days(1970, 1), 0);
        assert_eq!(days(2026, 12) - days(2026, 11), 30);
        assert_eq!(days(2028, 3) - days(2028, 2), 29);
        assert!(range("2026-13", 0, i64::MAX).is_err());
        assert_eq!(cell("=1+1"), "\"'=1+1\"");
    }
}
