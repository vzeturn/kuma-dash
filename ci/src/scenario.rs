use crate::Res;
use crate::browser::{Browser, request};
use crate::vm::{ADDRESS, Vm, file, until};
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const URL: &str = "https://127.0.0.1:8443";
/// Of machines that live for minutes and are reached from this computer only.
const PASSWORD: &str = "Test-only.4711-kuma";
const FIRST: &str = "B1-SR-IDF1-CORE-01";
const SECOND: &str = "B1-SR-IDF1-CORE-02";
const SSH: &[&str] = &["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR"];

pub fn run(release: &str, firmware: &str, folder: &str) -> Res<()> {
    let (iso, package) = (file(release, "-amd64.iso")?, file(release, "-amd64.tar.gz")?);
    let name = Path::new(&iso).file_name().unwrap_or_default().to_string_lossy().to_string();
    let version = name.strip_prefix("kuma-dash-").and_then(|f| f.strip_suffix("-amd64.iso")).ok_or("the name of the ISO breaks the standard")?;
    let product = format!("kuma-dash {version}");

    let mut vm = Vm::start(folder, firmware, &iso)?;
    vm.wait(&format!("{product}: installation"), 180)?;
    vm.answer("Machine name", "")?;
    vm.answer("Fixed IP address", &format!("{ADDRESS}/24"))?;
    vm.answer("Gateway", "10.0.2.2")?;
    vm.answer("DNS servers", "")?;
    vm.answer("time server", "")?;
    vm.wait("Is this correct", 60)?;
    vm.picture("installer-questions")?;
    vm.answer("Is this correct", "")?;
    let shown = vm.wait("type SAVED", 900)?;
    let word = |start: &str| {
        let line = shown.lines().map(str::trim).find(|l| l.starts_with(start)).unwrap_or_default().to_string();
        line.split_whitespace().nth(2).map(str::to_string).ok_or(format!("no password for {start}"))
    };
    let (first_admin, first_linux) = (word("Dashboard")?, word("Linux")?);
    vm.picture("installer-finished")?;
    vm.answer("type SAVED", "")?; // Enter alone must not lose the passwords
    vm.remove_iso()?;
    vm.answer("type SAVED", "SAVED")?;

    vm.wait(&format!("https://{ADDRESS}/?tv=1"), 180)?;
    vm.wait(&product, 5)?;
    vm.picture("started-from-disk")?;
    vm.answer("login:", "itadmin")?;
    vm.answer("Password:", &first_linux)?;
    vm.answer("Current password:", &first_linux)?;
    vm.answer("New password:", PASSWORD)?;
    vm.answer("Retype new password:", PASSWORD)?;
    vm.wait("itadmin@kuma-dash:~", 60)?;
    vm.picture("console-signed-in")?;

    until("the web page answers and Uptime Kuma is connected", 300, || Ok(devices(&first_admin)?.is_empty()))?;
    let web = Browser::start(folder)?;
    web.go(&format!("https://admin:{first_admin}@127.0.0.1:8443/"))?;
    web.go(&format!("{URL}/"))?; // the browser keeps the sign-in, the address without it is the one people use
    web.sees("admin (admin)")?;
    web.sees(&product)?;
    web.picture("10-web-first-sign-in")?;
    web.click("[data-tab=settings]")?;
    web.click("[data-user=admin]")?;
    web.fill("#user-form [name=password]", PASSWORD)?;
    web.picture("11-web-new-password")?;
    web.click("#user-form button.btn:not(.ghost)")?;
    until("the new password works", 60, || Ok(devices(PASSWORD)?.is_empty()))?;
    drop(web);
    if request(&["-u", &format!("admin:{first_admin}"), &format!("{URL}/api/snapshot")], None)?.0 != 401 {
        return Err("the first password still works".into());
    }
    add(FIRST)?;
    until("a device is monitored", 180, || Ok(devices(PASSWORD)? == [FIRST]))?;

    ssh(&documented("Backup")?)?;
    until("back after the backup", 180, || Ok(devices(PASSWORD)? == [FIRST]))?;
    add(SECOND)?;
    until("a second device is monitored", 180, || Ok(devices(PASSWORD)? == [FIRST, SECOND]))?;
    let restore = documented("Restore")?;
    let _ = ssh(&restore); // the name in the instructions is no real file: nothing may be lost
    until("a wrong file name changes nothing", 180, || Ok(devices(PASSWORD)? == [FIRST, SECOND]))?;
    ssh(&restore.replace("/root/kuma-dash-YYYYMMDD-HHMMSS.tgz", "$(ls /root/kuma-dash-*.tgz | tail -n 1)"))?;
    until("the backup is restored", 180, || Ok(devices(PASSWORD)? == [FIRST]))?;
    ssh(&documented("Undo")?.replace("before-NUMBER", "$(ls /var/lib/private | grep before- | tail -n 1)"))?;
    until("the restore is undone", 180, || Ok(devices(PASSWORD)? == [FIRST, SECOND]))?;

    crate::vm::run("sshpass", &[&["-p", PASSWORD, "scp", "-P", "2222"], SSH, &[&package, "itadmin@127.0.0.1:package.tar.gz"]].concat())?;
    let said = ssh("cd /home/itadmin; tar xzf package.tar.gz; bash kuma-dash/install.sh 2>&1")?;
    if !said.contains("were kept") || said.contains("WARNING") {
        return Err("the update did not keep the settings".into());
    }
    until("the update kept devices and passwords", 180, || Ok(devices(PASSWORD)? == [FIRST, SECOND]))?;

    let started = ssh("uptime -s")?;
    let _ = ssh("systemctl reboot"); // the connection may end first
    until("the machine has restarted", 180, || Ok(ssh("uptime -s")? != started))?;
    until("everything is there after the restart", 300, || Ok(devices(PASSWORD)? == [FIRST, SECOND]))?;
    vm.wait("login:", 60)?;
    vm.picture("after-restart")?;
    let web = Browser::start(folder)?;
    web.go(&format!("https://admin:{PASSWORD}@127.0.0.1:8443/"))?;
    web.go(&format!("{URL}/"))?;
    web.sees("admin (admin)")?;
    web.picture("12-web-after-restart")?;
    println!("PASSED {name} {firmware}");
    Ok(())
}

/// Names of the devices that are up; an error as long as Uptime Kuma is not connected ("No devices yet" means it is).
fn devices(password: &str) -> Res<Vec<String>> {
    let (_, text) = request(&["-u", &format!("admin:{password}"), &format!("{URL}/api/snapshot")], None)?;
    let v: Value = serde_json::from_str(&text)?;
    if v["error"].as_str().is_some_and(|e| !e.is_empty() && e != "No devices yet") {
        return Err(text.into());
    }
    let up = v["devices"].as_array().ok_or("no devices")?.iter().filter(|d| d["status"] == 1);
    let mut names: Vec<String> = up.filter_map(|d| d["name"].as_str().map(str::to_string)).collect();
    names.sort();
    Ok(names)
}

fn add(name: &str) -> Res<()> {
    let device = json!({"name": name, "kind": "ping", "target": "127.0.0.1", "interval": 20, "retries": 0});
    let body = json!({"action": "save_devices", "devices": [device]});
    let (_, text) = request(&["-u", &format!("admin:{PASSWORD}"), "-H", "X-Requested-With: test", &format!("{URL}/api/kuma")], Some(&body))?;
    if serde_json::from_str::<Value>(&text)? == json!({"failed": []}) { Ok(()) } else { Err(text.into()) }
}

/// Runs commands as root over SSH.
fn ssh(commands: &str) -> Res<String> {
    let remote = format!("cat > step; echo '{PASSWORD}' | sudo -S -p '' bash step 2>&1");
    let mut child = Command::new("sshpass").args(["-p", PASSWORD, "ssh", "-p", "2222"]).args(SSH).args(["itadmin@127.0.0.1", &remote])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    child.stdin.take().ok_or("ssh")?.write_all(commands.as_bytes())?;
    let out = child.wait_with_output()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() { Ok(text) } else { Err(format!("{commands}\n{text}").into()) }
}

/// The commands under this heading of docs/DEPLOY.md, so that the instructions themselves are tested.
fn documented(title: &str) -> Res<String> {
    let text = std::fs::read_to_string("docs/DEPLOY.md")?;
    let (_, after) = text.split_once(&format!("**{title}")).ok_or("heading")?;
    let lines = after.lines().skip_while(|l| !l.starts_with("      ")).take_while(|l| l.starts_with("      "));
    Ok(lines.map(|l| l.trim().trim_start_matches("sudo ")).collect::<Vec<_>>().join("\n"))
}
