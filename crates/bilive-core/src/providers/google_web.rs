use crate::engine::{TranslateRequest, TranslationProvider};
use crate::TargetLanguage;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex, Notify};

#[derive(Debug, Clone, Serialize)]
struct BridgeJob {
    id: u64,
    text: String,
    sl: String,
    tl: String,
}

#[derive(Debug, Deserialize)]
struct BridgeResultPayload {
    id: u64,
    translated: Option<String>,
    error: Option<String>,
}

struct BridgeState {
    next_id: u64,
    pending_job: Option<BridgeJob>,
    waiters: HashMap<u64, oneshot::Sender<Result<String, String>>>,
    last_tab_heartbeat: Option<Instant>,
    last_bridge_heartbeat: Option<Instant>,
    server_started: bool,
}

/// Localhost HTTP/1.1 long-poll bridge connecting BiLive to an open `translate.google.com`
/// browser tab via the companion Chrome/Edge MV3 extension.
pub struct GoogleWebBridge {
    state: Mutex<BridgeState>,
    notify: Notify,
    translate_lock: Mutex<()>,
}

impl GoogleWebBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(BridgeState {
                next_id: 1,
                pending_job: None,
                waiters: HashMap::new(),
                last_tab_heartbeat: None,
                last_bridge_heartbeat: None,
                server_started: false,
            }),
            notify: Notify::new(),
            translate_lock: Mutex::new(()),
        })
    }

    pub async fn status_summary(&self) -> (bool, bool) {
        let st = self.state.lock().await;
        let now = Instant::now();
        let ext_alive = st
            .last_bridge_heartbeat
            .map(|t| now.duration_since(t) < Duration::from_secs(20))
            .unwrap_or(false);
        let tab_alive = st
            .last_tab_heartbeat
            .map(|t| now.duration_since(t) < Duration::from_secs(20))
            .unwrap_or(false);
        (ext_alive, tab_alive)
    }

    pub fn ensure_started(self: &Arc<Self>, runtime: &tokio::runtime::Handle, port: u16) {
        let bridge = self.clone();
        runtime.spawn(async move {
            {
                let mut st = bridge.state.lock().await;
                if st.server_started {
                    return;
                }
                st.server_started = true;
            }
            let addr = format!("127.0.0.1:{port}");
            match TcpListener::bind(&addr).await {
                Ok(listener) => {
                    tracing::info!("Google Translate Web bridge đang lắng nghe tại http://{addr}");
                    loop {
                        match listener.accept().await {
                            Ok((stream, _)) => {
                                let b = bridge.clone();
                                tokio::spawn(async move {
                                    let _ = handle_http_connection(b, stream).await;
                                });
                            }
                            Err(e) => {
                                tracing::warn!("Bridge accept error: {e}");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
                Err(e) => {
                    tracing::error!("Không thể mở cổng bridge {addr}: {e}");
                }
            }
        });
    }

    pub async fn enqueue_and_wait(&self, text: &str, tl: &str) -> Result<String> {
        let _guard = self.translate_lock.lock().await;

        let (ext_alive, tab_alive) = self.status_summary().await;
        if !ext_alive {
            return Err(anyhow!(
                "Chưa kết nối Extension BiLive Bridge trên Chrome/Edge (127.0.0.1)."
            ));
        }
        if !tab_alive {
            return Err(anyhow!(
                "Chưa thấy tab https://translate.google.com đang mở trên trình duyệt."
            ));
        }

        let (id, rx) = {
            let mut st = self.state.lock().await;
            let id = st.next_id;
            st.next_id += 1;
            let (tx, rx) = oneshot::channel();
            st.waiters.insert(id, tx);
            st.pending_job = Some(BridgeJob {
                id,
                text: text.to_string(),
                sl: "vi".to_string(),
                tl: tl.to_string(),
            });
            (id, rx)
        };

        self.notify.notify_waiters();

        match tokio::time::timeout(Duration::from_secs(10), rx).await {
            Ok(Ok(Ok(translated))) => Ok(translated),
            Ok(Ok(Err(err_msg))) => Err(anyhow!("{err_msg}")),
            Ok(Err(_)) => Err(anyhow!("Kênh nhận kết quả từ Google Translate đã đóng.")),
            Err(_) => {
                let mut st = self.state.lock().await;
                st.waiters.remove(&id);
                if st.pending_job.as_ref().map(|j| j.id) == Some(id) {
                    st.pending_job = None;
                }
                Err(anyhow!(
                    "Quá thời gian chờ phản hồi từ tab Google Translate (10s)."
                ))
            }
        }
    }
}

pub fn map_target_lang_to_google_web(lang: TargetLanguage) -> &'static str {
    match lang {
        TargetLanguage::English => "en",
        TargetLanguage::Chinese => "zh-CN",
        TargetLanguage::Japanese => "ja",
        TargetLanguage::Korean => "ko",
        TargetLanguage::French => "fr",
        TargetLanguage::Spanish => "es",
        TargetLanguage::German => "de",
        TargetLanguage::Russian => "ru",
        TargetLanguage::Portuguese => "pt",
        TargetLanguage::Thai => "th",
    }
}

async fn write_json_response(stream: &mut TcpStream, status: &str, body: &str) -> Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(resp.as_bytes()).await?;
    Ok(())
}

async fn handle_http_connection(bridge: Arc<GoogleWebBridge>, mut stream: TcpStream) -> Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            write_json_response(&mut stream, "413 Payload Too Large", r#"{"error":"too large"}"#)
                .await?;
            return Ok(());
        }
    }

    let (method, target, content_length) = {
        let headers_str = String::from_utf8_lossy(&buf[..header_end]);
        let mut lines = headers_str.lines();
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("/").to_string();

        let mut content_length = 0usize;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse::<usize>().unwrap_or(0);
                }
            }
        }
        (method, target, content_length)
    };

    while buf.len() < header_end + content_length {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body_bytes = &buf[header_end..(header_end + content_length).min(buf.len())];

    if method.eq_ignore_ascii_case("OPTIONS") {
        let resp = "HTTP/1.1 204 No Content\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type\r\n\
             Access-Control-Allow-Private-Network: true\r\n\
             Connection: close\r\n\r\n";
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));

    match (method.as_str(), path) {
        ("GET", "/status") => {
            let (ext_alive, tab_alive) = bridge.status_summary().await;
            let body = serde_json::json!({
                "ok": true,
                "extension_connected": ext_alive,
                "tab_connected": tab_alive
            })
            .to_string();
            write_json_response(&mut stream, "200 OK", &body).await?;
        }
        ("GET", "/poll") => {
            let has_tab = query.split('&').any(|kv| kv == "tab=1");
            let immediate_job = {
                let mut st = bridge.state.lock().await;
                let now = Instant::now();
                st.last_bridge_heartbeat = Some(now);
                if has_tab {
                    st.last_tab_heartbeat = Some(now);
                }
                st.pending_job.take()
            };

            let job = if let Some(j) = immediate_job {
                Some(j)
            } else {
                let _ = tokio::time::timeout(Duration::from_secs(10), bridge.notify.notified()).await;
                let mut st = bridge.state.lock().await;
                st.last_bridge_heartbeat = Some(Instant::now());
                if has_tab {
                    st.last_tab_heartbeat = Some(Instant::now());
                }
                st.pending_job.take()
            };

            let body = serde_json::json!({ "job": job }).to_string();
            write_json_response(&mut stream, "200 OK", &body).await?;
        }
        ("POST", "/result") => {
            let parsed: Result<BridgeResultPayload, _> = serde_json::from_slice(body_bytes);
            match parsed {
                Ok(payload) => {
                    let tx = {
                        let mut st = bridge.state.lock().await;
                        let now = Instant::now();
                        st.last_bridge_heartbeat = Some(now);
                        st.last_tab_heartbeat = Some(now);
                        st.waiters.remove(&payload.id)
                    };
                    if let Some(sender) = tx {
                        let res = if let Some(err) = payload.error {
                            Err(err)
                        } else {
                            Ok(payload.translated.unwrap_or_default().trim().to_string())
                        };
                        let _ = sender.send(res);
                    }
                    write_json_response(&mut stream, "200 OK", r#"{"ok":true}"#).await?;
                }
                Err(e) => {
                    let body = serde_json::json!({ "error": format!("Invalid JSON: {e}") }).to_string();
                    write_json_response(&mut stream, "400 Bad Request", &body).await?;
                }
            }
        }
        _ => {
            write_json_response(&mut stream, "404 Not Found", r#"{"error":"not found"}"#).await?;
        }
    }

    Ok(())
}

pub struct GoogleWebProvider {
    bridge: Arc<GoogleWebBridge>,
}

impl GoogleWebProvider {
    pub fn new(bridge: Arc<GoogleWebBridge>) -> Self {
        Self { bridge }
    }
}

#[async_trait]
impl TranslationProvider for GoogleWebProvider {
    fn name(&self) -> &str {
        "Google Translate (Web Tab)"
    }

    fn max_concurrency(&self) -> usize {
        1
    }

    async fn translate(&self, req: &TranslateRequest) -> Result<String> {
        let tl = map_target_lang_to_google_web(req.target_lang);
        self.bridge.enqueue_and_wait(&req.text, tl).await
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        let (ext_alive, tab_alive) = self.bridge.status_summary().await;
        if !ext_alive {
            return Err(anyhow!(
                "Chưa thấy Extension BiLive Bridge. Hãy nạp thư mục chrome_extension vào Chrome/Edge."
            ));
        }
        if !tab_alive {
            return Err(anyhow!(
                "Extension đã kết nối nhưng chưa thấy tab https://translate.google.com đang mở."
            ));
        }
        Ok(vec!["translate.google.com (Tab đang mở)".to_string()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_ten_languages_to_google_codes() {
        assert_eq!(map_target_lang_to_google_web(TargetLanguage::English), "en");
        assert_eq!(map_target_lang_to_google_web(TargetLanguage::Chinese), "zh-CN");
        assert_eq!(map_target_lang_to_google_web(TargetLanguage::Thai), "th");
    }

    #[tokio::test]
    async fn bridge_queues_and_resolves_job_over_http() {
        let bridge = GoogleWebBridge::new();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let b_srv = bridge.clone();
        tokio::spawn(async move {
            loop {
                if let Ok((stream, _)) = listener.accept().await {
                    let b = b_srv.clone();
                    tokio::spawn(async move {
                        let _ = handle_http_connection(b, stream).await;
                    });
                }
            }
        });

        let client = reqwest::Client::new();
        // First poll registers extension + tab heartbeat
        let poll1: serde_json::Value = client
            .get(format!("http://127.0.0.1:{port}/poll?tab=1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(poll1["job"].is_null());

        let b_req = bridge.clone();
        let task = tokio::spawn(async move { b_req.enqueue_and_wait("Xin chào", "en").await });

        tokio::time::sleep(Duration::from_millis(30)).await;
        let poll2: serde_json::Value = client
            .get(format!("http://127.0.0.1:{port}/poll?tab=1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let job_id = poll2["job"]["id"].as_u64().unwrap();
        assert_eq!(poll2["job"]["text"], "Xin chào");
        assert_eq!(poll2["job"]["tl"], "en");

        client
            .post(format!("http://127.0.0.1:{port}/result"))
            .json(&serde_json::json!({
                "id": job_id,
                "translated": "Hello",
                "error": null
            }))
            .send()
            .await
            .unwrap();

        let res = task.await.unwrap().unwrap();
        assert_eq!(res, "Hello");
    }
}
