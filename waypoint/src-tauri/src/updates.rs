use crate::storage::{atomic_file, paths};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{sync::Mutex, time::Duration};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::oneshot;

const MANIFEST: &str = "https://github.com/zoosewu/waypoint/releases/latest/download/latest.json";
const ASSETS: &str = "https://github.com/zoosewu/waypoint/releases/download/";
const DAY: i64 = 86_400;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    auto_check: bool,
    last_check: i64,
    latest: Option<String>,
    skipped: Option<String>,
    supported: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            auto_check: true,
            last_check: 0,
            latest: None,
            skipped: None,
            supported: false,
        }
    }
}

#[derive(Clone, Serialize, Default)]
pub struct View {
    #[serde(flatten)]
    prefs: Preferences,
    current: String,
    phase: &'static str,
    progress: Option<u8>,
    error: String,
    dismissed: bool,
    revision: u64,
}

#[derive(Default)]
pub struct Updates {
    view: View,
    cancel: Option<oneshot::Sender<()>>,
    ready: Option<(Update, Vec<u8>)>,
}
type Shared = Mutex<Updates>;

fn path() -> std::path::PathBuf {
    paths::data_dir().join("updates.json")
}
fn save(p: &Preferences) -> Result<(), String> {
    atomic_file::write(&path(), &serde_json::to_vec(p).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}
fn notify(app: &AppHandle, state: &mut Updates) {
    state.view.revision += 1;
    for label in ["list", "settings"] {
        let _ = app.emit_to(label, "waypoint://update", &state.view);
    }
}

pub fn start(app: &AppHandle) {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut prefs: Preferences = std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let current = app.package_info().version.to_string();
    prefs.latest = prefs.latest.filter(|v| newer(v, &current));
    let view = View {
        prefs,
        current,
        phase: "idle",
        ..Default::default()
    };
    app.manage(Mutex::new(Updates {
        view,
        ..Default::default()
    }));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        loop {
            // 先於 check：下次喚醒從 last_check 起算一天，清單快取必須早於它才會同時到期。
            if app.state::<Shared>().lock().unwrap().view.prefs.auto_check {
                crate::projects::prefetch().await;
            }
            check(&app, false).await;
            let last = app.state::<Shared>().lock().unwrap().view.prefs.last_check;
            let now = chrono::Utc::now().timestamp();
            let delay = if last > now - DAY && last <= now {
                last + DAY - now
            } else {
                DAY
            };
            tokio::time::sleep(Duration::from_secs(delay as u64)).await;
        }
    });
}

fn platform() -> String {
    let os = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        std::env::consts::OS
    };
    format!("{os}-{}", std::env::consts::ARCH)
}
fn newer(latest: &str, current: &str) -> bool {
    let (Ok(l), Ok(c)) = (Version::parse(latest), Version::parse(current)) else {
        return false;
    };
    l.pre.is_empty() && c.pre.is_empty() && l.build.is_empty() && c.build.is_empty() && l > c
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn offers_only_newer_stable_versions() {
        for version in ["0.2.35", "0.10.0", "1.0.0"] {
            assert!(newer(version, "0.2.34"));
        }
        for version in ["0.2.34", "0.2.9", "1.0.0-rc.1", "1.x.0", "v1.0.0"] {
            assert!(!newer(version, "0.2.34"));
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    platforms: std::collections::HashMap<String, serde_json::Value>,
}

async fn check(app: &AppHandle, manual: bool) {
    let shared = app.state::<Shared>();
    {
        let mut s = shared.lock().unwrap();
        let p = &s.view.prefs;
        let elapsed = chrono::Utc::now().timestamp() - p.last_check;
        if !matches!(s.view.phase, "idle" | "checkFailed" | "failed")
            || (!manual && (!p.auto_check || (0..DAY).contains(&elapsed)))
        {
            return;
        }
        s.view.phase = "checking";
        notify(app, &mut s);
    }
    let result = async {
        reqwest::Client::new()
            .get(MANIFEST)
            .timeout(Duration::from_secs(15))
            .send()
            .await?
            .error_for_status()?
            .json::<Manifest>()
            .await
    }
    .await;
    let mut s = shared.lock().unwrap();
    s.view.phase = "idle";
    if let Ok(m) = result {
        s.view.prefs.latest = newer(&m.version, &s.view.current).then_some(m.version);
        s.view.prefs.supported = m.platforms.contains_key(&platform())
            && (!cfg!(target_os = "linux") || std::env::var_os("APPIMAGE").is_some());
        s.view.prefs.last_check = chrono::Utc::now().timestamp();
        if let Err(e) = save(&s.view.prefs) {
            crate::write_log_line(&format!("save update preferences: {e}"));
        }
    } else if manual {
        s.view.phase = "checkFailed";
    }
    notify(app, &mut s);
}

#[tauri::command]
pub fn update_view(app: AppHandle) -> View {
    app.state::<Shared>().lock().unwrap().view.clone()
}
#[tauri::command]
pub async fn check_update(app: AppHandle) {
    check(&app, true).await;
}

#[tauri::command]
pub fn update_preference(
    app: AppHandle,
    action: String,
    enabled: Option<bool>,
) -> Result<(), String> {
    let shared = app.state::<Shared>();
    let mut s = shared.lock().unwrap();
    let mut p = s.view.prefs.clone();
    match action.as_str() {
        "auto" => p.auto_check = enabled.ok_or("missing preference")?,
        "skip" => {
            p.skipped = p
                .latest
                .as_deref()
                .and_then(|v| v.rsplit_once('.'))
                .map(|(series, _)| series.to_owned())
        }
        "later" => {
            s.view.dismissed = true;
            notify(&app, &mut s);
            return Ok(());
        }
        _ => return Err("unknown preference".into()),
    }
    save(&p)?;
    s.view.prefs = p;
    notify(&app, &mut s);
    Ok(())
}

async fn fetch_update(app: &AppHandle, wanted: &str) -> Result<(Update, Vec<u8>), String> {
    let update = app
        .updater_builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("請重新檢查更新")?;
    if update.version != wanted
        || !newer(wanted, &update.current_version)
        || !update.download_url.as_str().starts_with(ASSETS)
    {
        return Err("版本或下載網址不符".into());
    }
    let entry = &update.raw_json["platforms"][platform()];
    if entry["url"].as_str() != Some(update.download_url.as_str()) {
        return Err("更新檔與平台不符".into());
    }
    let hash = entry
        .get("sha256")
        .map(|v| v.as_str().ok_or("無效的 SHA-256"))
        .transpose()?;
    let mut received = 0u64;
    let bytes = update
        .download(
            |chunk, total| {
                received += chunk as u64;
                let percent = total
                    .filter(|&n| n > 0)
                    .map(|n| (received.saturating_mul(100) / n).min(100) as u8);
                let shared = app.state::<Shared>();
                let mut s = shared.lock().unwrap();
                if percent != s.view.progress {
                    s.view.progress = percent;
                    notify(app, &mut s);
                }
            },
            || {},
        )
        .await
        .map_err(|e| match e {
            tauri_plugin_updater::Error::Minisign(_) => "簽章驗證失敗".into(),
            tauri_plugin_updater::Error::Reqwest(_) => "無法連線".into(),
            other => other.to_string(),
        })?;
    if hash.is_some_and(|expected| {
        !expected.eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(&bytes)))
    }) {
        return Err("SHA-256 驗證失敗".into());
    }
    Ok((update, bytes))
}

#[tauri::command]
pub async fn download_update(app: AppHandle) -> Result<(), String> {
    let shared = app.state::<Shared>();
    let (tx, rx) = oneshot::channel();
    let wanted = {
        let mut s = shared.lock().unwrap();
        if !matches!(s.view.phase, "idle" | "failed" | "checkFailed") || !s.view.prefs.supported {
            return Err("目前無法下載".into());
        }
        let wanted = s.view.prefs.latest.clone().ok_or("請先檢查更新")?;
        s.cancel = Some(tx);
        s.view.phase = "downloading";
        s.view.progress = None;
        notify(&app, &mut s);
        wanted
    };
    let result = tokio::select! { biased; _ = rx => None, result = fetch_update(&app, &wanted) => Some(result) };
    let mut s = shared.lock().unwrap();
    s.cancel.take();
    match result {
        Some(Ok(package)) => {
            s.ready = Some(package);
            s.view.phase = "ready";
        }
        Some(Err(e)) => {
            s.view.error = e;
            s.view.phase = "failed";
        }
        None => s.view.phase = "idle",
    }
    notify(&app, &mut s);
    Ok(())
}

#[tauri::command]
pub fn cancel_update(app: AppHandle) {
    if let Some(tx) = app.state::<Shared>().lock().unwrap().cancel.take() {
        let _ = tx.send(());
    }
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let shared = app.state::<Shared>();
    let package = {
        let mut s = shared.lock().unwrap();
        let package = s.ready.take().ok_or("更新尚未就緒")?;
        s.view.phase = "installing";
        notify(&app, &mut s);
        package
    };
    if let Err(e) = crate::hotkey::prepare_restart(&app).await {
        let mut s = shared.lock().unwrap();
        s.ready = Some(package);
        s.view.phase = "ready";
        notify(&app, &mut s);
        return Err(e);
    }
    if let Err(e) = package.0.install(package.1) {
        let mut s = shared.lock().unwrap();
        s.view.error = e.to_string();
        s.view.phase = "failed";
        notify(&app, &mut s);
        return Ok(());
    }
    app.restart();
}
