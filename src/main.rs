mod auth;
mod db;
mod kpi;
mod kuma;
mod metrics;
mod settings;
mod snow;
mod topology;
mod web;

use anyhow::{Context, Result};
use std::{
    env,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn var(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}

async fn fetch(client: &reqwest::Client, url: &str, (user, key): &(String, String)) -> Result<String> {
    let res = client.get(url).basic_auth(user, Some(key)).send().await?;
    anyhow::ensure!(res.status() != 401, "Uptime Kuma refused the sign-in. If API keys are in use there, set KUMA_API_KEY");
    anyhow::ensure!(res.status().is_success(), "Kuma returned HTTP {}", res.status().as_u16());
    Ok(res.text().await?)
}

async fn poll(app: Arc<web::App>, url: String, key: (String, String), every: u64) -> Result<()> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;
    // Signing in with the account means this may be a new Kuma that still needs one.
    if let (Some(kuma), false) = (&app.kuma, key.0.is_empty()) {
        while let Err(e) = kuma.setup().await {
            eprintln!("Uptime Kuma is not ready: {e:#}");
            app.live.lock().unwrap().error = Some(format!("Uptime Kuma is not ready: {e}"));
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
    let mut tick = tokio::time::interval(Duration::from_secs(every));
    loop {
        tick.tick().await;
        let result = async {
            let monitors = metrics::parse(&fetch(&client, &url, &key).await?);
            anyhow::ensure!(!monitors.is_empty(), "{}", web::NO_DEVICES);
            let t = now();
            db::record(&mut app.db.lock().unwrap(), &monitors, t, app.stale_after)?;
            Ok::<_, anyhow::Error>((t, monitors))
        }
        .await;
        let mut live = app.live.lock().unwrap();
        match result {
            Ok((t, monitors)) => {
                (live.updated, live.error, live.monitors) = (Some(t), None, monitors);
            }
            Err(e) => {
                eprintln!("Poll failed: {e:#}");
                live.error = Some(e.to_string());
            }
        }
    }
}

/// `--config FILE`: KEY=VALUE lines. Variables that are already set win.
fn load_config() -> Result<()> {
    // A variable set to nothing means "not set".
    for (key, value) in env::vars_os() {
        if value.is_empty() {
            env::remove_var(key);
        }
    }
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        anyhow::ensure!(arg == "--config", "Usage: kuma-dash [--config FILE]");
        let path = args.next().context("--config needs a file")?;
        let text = std::fs::read_to_string(&path).with_context(|| format!("Cannot read {path}"))?;
        for (key, value) in config_lines(&text) {
            if env::var_os(key).is_none() {
                env::set_var(key, value);
            }
        }
    }
    Ok(())
}

/// Skips comments and empty values, so an unfilled setting keeps its default.
fn config_lines(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn config_file() {
        let got: Vec<_> = super::config_lines("\u{feff}A=1\r\n# B=2\r\nC=\r\nD = x=y z \r\n").collect();
        assert_eq!(got, [("A", "1"), ("D", "x=y z")]);
    }
}

fn main() -> Result<()> {
    load_config()?; // before any thread starts
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    let base = var("KUMA_URL", "http://127.0.0.1:3001");
    let url = format!("{}/metrics", base.trim_end_matches('/'));
    let (user, password) = (var("KUMA_USER", ""), var("KUMA_PASSWORD", ""));
    // Kuma accepts the account on /metrics until the first API key is created there.
    let key = match env::var("KUMA_API_KEY") {
        Ok(k) => (String::new(), k),
        Err(_) => (user.clone(), password.clone()),
    };
    anyhow::ensure!(!key.1.is_empty(), "Set KUMA_API_KEY, or KUMA_USER and KUMA_PASSWORD");
    let kuma = (!user.is_empty() && !password.is_empty()).then(|| kuma::Client::new(&base, user, password)).transpose()?;
    let every: u64 = var("POLL_SECONDS", "15").parse().context("POLL_SECONDS must be a number")?;
    anyhow::ensure!(every > 0, "POLL_SECONDS must be greater than 0");
    let bind: std::net::SocketAddr = var("BIND", "127.0.0.1:8080").parse().context("Invalid BIND")?;
    let db = db::open(&var("DB_PATH", "kuma-dash.db"))?;
    // Way back in when nobody can sign in any more: forget what was saved in the dashboard.
    if var("RESET_SETTINGS", "") == "1" {
        db.execute("DELETE FROM settings", [])?;
        println!("Settings saved in the dashboard were removed. Take RESET_SETTINGS out of the settings file.");
    }
    let base_settings = settings::from_environment();
    let conf = settings::Settings::build(&base_settings, &settings::stored(&db)?)?;
    anyhow::ensure!(
        bind.ip().is_loopback() || !matches!(conf.auth, auth::Auth::Open),
        "Sign-in is required to listen on the network (AUTH_MODE=proxy or DASH_USERS)"
    );

    let app = Arc::new(web::App {
        base: base_settings,
        conf: std::sync::RwLock::new(Arc::new(conf)),
        kuma,
        snow_error: Mutex::default(),
        db: Mutex::new(db),
        live: Mutex::default(),
        stale_after: (every * 3).max(30) as i64,
    });
    let listener = tokio::net::TcpListener::bind(bind).await?;
    println!("Dashboard: http://{bind}");
    tokio::select! {
        r = axum::serve(listener, web::router(app.clone())) => r?,
        r = poll(app.clone(), url, key, every) => r?,
        r = snow::run(app) => r?,
    }
    Ok(())
}
