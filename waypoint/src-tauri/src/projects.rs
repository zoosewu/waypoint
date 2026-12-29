//! 「作者的其他專案」的本機快取：清單存 API 原始資料，小圖以完整網址的雜湊當檔名。
use crate::storage::{atomic_file, paths};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const SITE: &str = "https://zoosewu.github.io/";
const API: &str = "https://zoosewu.github.io/apex-code/api/v1/projects.json";
const SELF_ID: &str = "waypoint";
const DAY: i64 = 86_400;

#[derive(Serialize, Deserialize)]
struct Cached {
    at: i64,
    data: Value,
}

fn dir() -> PathBuf {
    paths::data_dir().join("projects-cache")
}
fn list_path(dir: &Path) -> PathBuf {
    dir.join("projects.json")
}
fn image_path(dir: &Path, url: &str) -> PathBuf {
    dir.join(format!("{:x}.jpg", Sha256::digest(url)))
}

fn valid(data: &Value) -> bool {
    data["projects"].as_array().is_some_and(|projects| {
        projects.iter().all(|p| {
            p["id"].is_string() && p["name"].is_string() && p["links"]["repo"].is_string()
        })
    })
}
fn read(dir: &Path) -> Option<Cached> {
    let cached: Cached = serde_json::from_slice(&std::fs::read(list_path(dir)).ok()?).ok()?;
    valid(&cached.data).then_some(cached)
}

async fn get(url: &str) -> reqwest::Result<reqwest::Response> {
    reqwest::Client::new()
        .get(url)
        .timeout(Duration::from_secs(10))
        .send()
        .await?
        .error_for_status()
}

/// 快取超過一天才重新讀取；失敗時維持原本的快取。
async fn refresh(dir: &Path, api: &str) -> Option<Value> {
    // 背景更新與「關於」頁同時觸發時只抓一次。
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = LOCK.lock().await;
    let cached = read(dir);
    let now = chrono::Utc::now().timestamp();
    if cached.as_ref().is_some_and(|c| (0..DAY).contains(&(now - c.at))) {
        return cached.map(|c| c.data);
    }
    let fetched = async { get(api).await?.json::<Value>().await }.await;
    let Some(data) = fetched.ok().filter(valid) else {
        return cached.map(|c| c.data);
    };
    let entry = Cached { at: now, data };
    if let Err(e) = serde_json::to_vec(&entry)
        .map_err(std::io::Error::from)
        .and_then(|bytes| atomic_file::write(&list_path(dir), &bytes))
    {
        crate::write_log_line(&format!("save projects cache: {e}"));
    }
    prune(dir, &entry.data);
    Some(entry.data)
}

/// 刪除清單已不再引用的小圖。
fn prune(dir: &Path, data: &Value) {
    let used: Vec<PathBuf> = data["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["thumbnail"]["src"].as_object())
        .flat_map(|src| src.values().filter_map(Value::as_str))
        .map(|url| image_path(dir, url))
        .collect();
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "jpg") && !used.contains(&path) {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn thumbnail(dir: &Path, url: &str) -> Result<Vec<u8>, String> {
    let path = image_path(dir, url);
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok(bytes);
    }
    let bytes = async { get(url).await?.bytes().await }
        .await
        .map_err(|e| e.to_string())?;
    if !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err("小圖不是 JPEG".into());
    }
    if let Err(e) = atomic_file::write(&path, &bytes) {
        crate::write_log_line(&format!("save project thumbnail: {e}"));
    }
    Ok(bytes.into())
}

/// 與 ReleasePanel.svelte 顯示的小圖一致：排除自己，優先使用繁體中文版。
fn thumbnail_urls(data: &Value) -> impl Iterator<Item = &str> {
    data["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["id"] != SELF_ID)
        .filter_map(|p| {
            let src = &p["thumbnail"]["src"];
            src["zh-TW"].as_str().or_else(|| src["en"].as_str())
        })
        .filter(|url| url.starts_with(SITE))
}

/// 隨自動檢查更新預先抓好清單與小圖。
pub async fn prefetch() {
    let dir = dir();
    if let Some(data) = refresh(&dir, API).await {
        for url in thumbnail_urls(&data) {
            let _ = thumbnail(&dir, url).await;
        }
    }
}

#[tauri::command]
pub async fn cached_projects() -> Option<Value> {
    read(&dir()).map(|c| c.data)
}
#[tauri::command]
pub async fn refresh_projects() -> Option<Value> {
    refresh(&dir(), API).await
}
#[tauri::command]
pub async fn project_thumbnail(url: String) -> Result<tauri::ipc::Response, String> {
    if !url.starts_with(SITE) {
        return Err("不支援的小圖網址".into());
    }
    thumbnail(&dir(), &url).await.map(tauri::ipc::Response::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};

    const OFFLINE: &str = "http://127.0.0.1:1/";
    const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0];

    fn list(name: &str) -> Value {
        json!({"projects": [{"id": "demo", "name": name, "links": {"repo": "https://example.com"},
            "future": 1, "thumbnail": {"src": {"zh-TW": "https://example.com/a.jpg?v=2"}}}]})
    }
    fn store(dir: &Path, at: i64, data: Value) {
        atomic_file::write(&list_path(dir), &serde_json::to_vec(&Cached { at, data }).unwrap()).unwrap();
    }
    fn now() -> i64 {
        chrono::Utc::now().timestamp()
    }
    /// 只回應一次的 HTTP 伺服器。
    fn serve(body: Vec<u8>) -> String {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = socket.read(&mut [0; 4096]);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).unwrap();
            socket.write_all(&body).unwrap();
        });
        url
    }

    #[tokio::test]
    async fn offline_keeps_stale_cache_and_is_empty_without_one() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let dir = tempfile::tempdir().unwrap();
        assert!(refresh(dir.path(), OFFLINE).await.is_none());
        store(dir.path(), 1, list("Old"));
        assert_eq!(refresh(dir.path(), OFFLINE).await, Some(list("Old")));
        assert_eq!(read(dir.path()).unwrap().at, 1);
    }

    #[tokio::test]
    async fn refreshes_only_after_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let url = serve(list("New").to_string().into());
        store(dir.path(), now() - DAY + 60, list("Old"));
        assert_eq!(refresh(dir.path(), &url).await, Some(list("Old")));
        store(dir.path(), now() - DAY, list("Old"));
        std::fs::write(image_path(dir.path(), "https://example.com/a.jpg?v=1"), JPEG).unwrap();
        std::fs::write(image_path(dir.path(), "https://example.com/a.jpg?v=2"), JPEG).unwrap();
        assert_eq!(refresh(dir.path(), &url).await, Some(list("New")));
        assert_eq!(read(dir.path()).unwrap().data, list("New"));
        assert!(!image_path(dir.path(), "https://example.com/a.jpg?v=1").exists());
        assert!(image_path(dir.path(), "https://example.com/a.jpg?v=2").exists());
    }

    #[tokio::test]
    async fn malformed_response_never_replaces_cache() {
        let dir = tempfile::tempdir().unwrap();
        store(dir.path(), 1, list("Old"));
        for body in ["<html>", "{}", r#"{"projects":[{"id":1}]}"#] {
            let url = serve(body.into());
            assert_eq!(refresh(dir.path(), &url).await, Some(list("Old")));
        }
        assert_eq!(read(dir.path()).unwrap().data, list("Old"));
    }

    #[tokio::test]
    async fn thumbnails_are_cached_by_full_url() {
        let dir = tempfile::tempdir().unwrap();
        let url = serve(JPEG.into()) + "a.jpg?v=1";
        assert_eq!(thumbnail(dir.path(), &url).await.unwrap(), JPEG);
        // 伺服器已關閉，第二次只能來自本機。
        assert_eq!(thumbnail(dir.path(), &url).await.unwrap(), JPEG);
        assert!(thumbnail(dir.path(), &url.replace("v=1", "v=2")).await.is_err());
        let html = serve(b"<html>".to_vec());
        assert!(thumbnail(dir.path(), &html).await.is_err());
        assert!(!image_path(dir.path(), &html).exists());
    }

    #[test]
    fn prefetches_other_projects_in_display_language() {
        let src = |name: &str| json!({"src": {"zh-TW": format!("{SITE}{name}.zh.jpg"), "en": format!("{SITE}{name}.en.jpg")}});
        let data = json!({"projects": [
            {"id": "waypoint", "thumbnail": src("self")}, {"id": "a", "thumbnail": src("a")},
            {"id": "b", "thumbnail": null}, {"id": "c"},
            {"id": "d", "thumbnail": {"src": {"en": "https://elsewhere.example/d.jpg"}}},
        ]});
        assert_eq!(thumbnail_urls(&data).collect::<Vec<_>>(), [format!("{SITE}a.zh.jpg")]);
    }
}
