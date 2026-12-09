use crate::engine::{TranslateRequest, TranslationProvider};
use crate::{TargetLanguage, Tone};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex as StateMutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex, Notify};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_WAIT: Duration = Duration::from_secs(10);
const JOB_TIMEOUT: Duration = Duration::from_secs(10);
/// Một lô gửi qua tab Google Translate không quá số ký tự này (văn bản đi qua URL khi tab
/// phải điều hướng, nên giữ nhỏ).
const MAX_BATCH_CHARS: usize = 1200;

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
    // `std::sync::Mutex`: khóa chỉ giữ trong vài dòng, không bao giờ qua `.await`, nhờ vậy
    // có thể dọn dẹp đồng bộ trong `Drop` khi một yêu cầu dịch bị hủy giữa chừng.
    state: StateMutex<BridgeState>,
    notify: Notify,
    translate_lock: Mutex<()>,
}

/// Khi future `enqueue_and_wait` bị hủy (người dùng gõ tiếp -> task dịch cũ bị abort) hoặc
/// kết thúc, gỡ job/waiter còn sót để tab không dịch một câu đã bị bỏ.
struct JobCleanup<'a> {
    bridge: &'a GoogleWebBridge,
    id: u64,
}

impl Drop for JobCleanup<'_> {
    fn drop(&mut self) {
        let mut st = self.bridge.lock_state();
        st.waiters.remove(&self.id);
        if st.pending_job.as_ref().map(|j| j.id) == Some(self.id) {
            st.pending_job = None;
        }
    }
}

impl GoogleWebBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: StateMutex::new(BridgeState {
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

    fn lock_state(&self) -> MutexGuard<'_, BridgeState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn liveness(&self) -> (bool, bool) {
        let st = self.lock_state();
        let now = Instant::now();
        let alive = |t: Option<Instant>| {
            t.map(|t| now.duration_since(t) < Duration::from_secs(20))
                .unwrap_or(false)
        };
        (alive(st.last_bridge_heartbeat), alive(st.last_tab_heartbeat))
    }

    pub async fn status_summary(&self) -> (bool, bool) {
        self.liveness()
    }

    pub fn ensure_started(self: &Arc<Self>, runtime: &tokio::runtime::Handle, port: u16) {
        let bridge = self.clone();
        runtime.spawn(async move {
            {
                let mut st = bridge.lock_state();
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

        let (ext_alive, tab_alive) = self.liveness();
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
            let mut st = self.lock_state();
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
        let _cleanup = JobCleanup { bridge: self, id };

        self.notify.notify_waiters();

        match tokio::time::timeout(JOB_TIMEOUT, rx).await {
            Ok(Ok(Ok(translated))) => Ok(translated),
            Ok(Ok(Err(err_msg))) => Err(anyhow!("{err_msg}")),
            Ok(Err(_)) => Err(anyhow!("Kênh nhận kết quả từ Google Translate đã đóng.")),
            Err(_) => Err(anyhow!(
                "Quá thời gian chờ phản hồi từ tab Google Translate (10s)."
            )),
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

/// Bridge chỉ phục vụ extension của chính BiLive. Trang web bất kỳ trong trình duyệt cũng
/// gọi được `127.0.0.1`, nên trước đây (CORS `*`) trang lạ có thể `GET /poll` lấy mất văn bản
/// đang dịch hoặc `POST /result` chèn bản dịch giả. Chỉ nhận: không có `Origin` (công cụ
/// ngoài trình duyệt), hoặc `Origin` là extension; Host phải là loopback (chặn DNS rebinding);
/// và không phải tải tài nguyên thuần (`Sec-Fetch-Mode: no-cors`/`navigate`).
#[derive(Debug, Default)]
struct RequestHead {
    method: String,
    target: String,
    content_length: usize,
    origin: Option<String>,
    host: Option<String>,
    sec_fetch_mode: Option<String>,
}

fn is_extension_origin(origin: &str) -> bool {
    origin.starts_with("chrome-extension://") || origin.starts_with("moz-extension://")
}

fn host_name(host: &str) -> &str {
    let host = host.trim();
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    host.split(':').next().unwrap_or("")
}

fn is_request_allowed(head: &RequestHead) -> bool {
    if let Some(origin) = &head.origin {
        if !is_extension_origin(origin) {
            return false;
        }
    }
    if let Some(host) = &head.host {
        if !matches!(host_name(host), "127.0.0.1" | "localhost" | "::1") {
            return false;
        }
    }
    if let Some(mode) = &head.sec_fetch_mode {
        let mode = mode.trim().to_ascii_lowercase();
        if mode == "no-cors" || mode == "navigate" {
            return false;
        }
    }
    true
}

fn cors_headers(origin: Option<&str>) -> String {
    match origin {
        Some(o) if is_extension_origin(o) => format!(
            "Access-Control-Allow-Origin: {o}\r\n\
             Vary: Origin\r\n\
             Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type\r\n\
             Access-Control-Allow-Private-Network: true\r\n"
        ),
        _ => String::new(),
    }
}

async fn write_json_response(
    stream: &mut TcpStream,
    status: &str,
    body: &str,
    origin: Option<&str>,
) -> Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         {}Connection: close\r\n\r\n{body}",
        body.len(),
        cors_headers(origin)
    );
    stream.write_all(resp.as_bytes()).await?;
    Ok(())
}

enum ReadOutcome {
    Request(RequestHead, Vec<u8>),
    TooLarge,
    Closed,
}

async fn read_request(stream: &mut TcpStream) -> Result<ReadOutcome> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(ReadOutcome::Closed);
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Ok(ReadOutcome::TooLarge);
        }
    }

    let head = {
        let headers_str = String::from_utf8_lossy(&buf[..header_end]);
        let mut lines = headers_str.lines();
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let mut head = RequestHead {
            method: parts.next().unwrap_or("").to_string(),
            target: parts.next().unwrap_or("/").to_string(),
            ..Default::default()
        };
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let k = k.trim();
                let v = v.trim();
                if k.eq_ignore_ascii_case("content-length") {
                    head.content_length = v.parse::<usize>().unwrap_or(0);
                } else if k.eq_ignore_ascii_case("origin") {
                    head.origin = Some(v.to_string());
                } else if k.eq_ignore_ascii_case("host") {
                    head.host = Some(v.to_string());
                } else if k.eq_ignore_ascii_case("sec-fetch-mode") {
                    head.sec_fetch_mode = Some(v.to_string());
                }
            }
        }
        head
    };

    if head.content_length > MAX_BODY_BYTES {
        return Ok(ReadOutcome::TooLarge);
    }
    while buf.len() < header_end + head.content_length {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let end = (header_end + head.content_length).min(buf.len());
    let body = buf[header_end..end].to_vec();
    Ok(ReadOutcome::Request(head, body))
}

async fn handle_http_connection(bridge: Arc<GoogleWebBridge>, mut stream: TcpStream) -> Result<()> {
    // Giới hạn thời gian đọc request để kết nối treo/chậm không chiếm task mãi (slowloris).
    let read = tokio::time::timeout(READ_TIMEOUT, read_request(&mut stream)).await;
    let (head, body_bytes) = match read {
        Ok(Ok(ReadOutcome::Request(h, b))) => (h, b),
        Ok(Ok(ReadOutcome::TooLarge)) => {
            write_json_response(&mut stream, "413 Payload Too Large", r#"{"error":"too large"}"#, None)
                .await?;
            return Ok(());
        }
        Ok(Ok(ReadOutcome::Closed)) | Ok(Err(_)) | Err(_) => return Ok(()),
    };

    if !is_request_allowed(&head) {
        write_json_response(&mut stream, "403 Forbidden", r#"{"error":"forbidden"}"#, None).await?;
        return Ok(());
    }
    let origin = head.origin.clone();
    let origin = origin.as_deref();

    if head.method.eq_ignore_ascii_case("OPTIONS") {
        let resp = format!(
            "HTTP/1.1 204 No Content\r\n{}Connection: close\r\n\r\n",
            cors_headers(origin)
        );
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    let (path, query) = head
        .target
        .split_once('?')
        .unwrap_or((head.target.as_str(), ""));

    match (head.method.as_str(), path) {
        ("GET", "/status") => {
            let (ext_alive, tab_alive) = bridge.liveness();
            let body = serde_json::json!({
                "ok": true,
                "extension_connected": ext_alive,
                "tab_connected": tab_alive
            })
            .to_string();
            write_json_response(&mut stream, "200 OK", &body, origin).await?;
        }
        ("GET", "/poll") => {
            let has_tab = query.split('&').any(|kv| kv == "tab=1");
            let deadline = Instant::now() + POLL_WAIT;
            // Đăng ký `notified` TRƯỚC khi kiểm tra job: nếu job xuất hiện giữa lúc kiểm tra và
            // lúc chờ thì thông báo không bị mất (trước đây có thể trễ tới 10s, đúng bằng timeout
            // của yêu cầu dịch).
            let job = loop {
                let notified = bridge.notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                {
                    let mut st = bridge.lock_state();
                    let now = Instant::now();
                    st.last_bridge_heartbeat = Some(now);
                    if has_tab {
                        st.last_tab_heartbeat = Some(now);
                    }
                    if let Some(j) = st.pending_job.take() {
                        break Some(j);
                    }
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break None;
                }
                // Vừa chờ job vừa theo dõi socket: nếu extension đã đóng kết nối (service worker MV3
                // bị tạm dừng/khởi động lại) thì thôi, không "nuốt" job rồi ghi vào socket đã chết.
                let mut probe = [0u8; 64];
                tokio::select! {
                    _ = tokio::time::timeout(remaining, notified) => {}
                    r = stream.read(&mut probe) => {
                        if matches!(r, Ok(0) | Err(_)) {
                            return Ok(());
                        }
                    }
                }
            };

            let body = serde_json::json!({ "job": job }).to_string();
            write_json_response(&mut stream, "200 OK", &body, origin).await?;
        }
        ("POST", "/result") => {
            let parsed: Result<BridgeResultPayload, _> = serde_json::from_slice(&body_bytes);
            match parsed {
                Ok(payload) => {
                    let tx = {
                        let mut st = bridge.lock_state();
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
                    write_json_response(&mut stream, "200 OK", r#"{"ok":true}"#, origin).await?;
                }
                Err(e) => {
                    let body = serde_json::json!({ "error": format!("Invalid JSON: {e}") }).to_string();
                    write_json_response(&mut stream, "400 Bad Request", &body, origin).await?;
                }
            }
        }
        _ => {
            write_json_response(&mut stream, "404 Not Found", r#"{"error":"not found"}"#, origin)
                .await?;
        }
    }

    Ok(())
}

/// Gom các câu thành từng nhóm, mỗi nhóm không vượt `max_chars` ký tự (tối thiểu 1 câu/nhóm).
fn group_by_chars(texts: &[String], max_chars: usize) -> Vec<&[String]> {
    let mut groups = Vec::new();
    let mut start = 0usize;
    let mut chars = 0usize;
    for (i, t) in texts.iter().enumerate() {
        let len = t.chars().count() + 1;
        if i > start && chars + len > max_chars {
            groups.push(&texts[start..i]);
            start = i;
            chars = 0;
        }
        chars += len;
    }
    if start < texts.len() {
        groups.push(&texts[start..]);
    }
    groups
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

    fn supports_batch(&self) -> bool {
        true
    }

    /// Tab Google Translate chỉ xử lý được 1 job/lần (mỗi job ~0,2-3,5s). Dịch N câu bằng N job
    /// tuần tự rất chậm, nên gửi các câu thành các dòng của cùng một văn bản (Google giữ nguyên
    /// ranh giới dòng). Nếu số dòng trả về không khớp, engine tự quay về dịch từng câu.
    async fn translate_batch(
        &self,
        texts: &[String],
        target_lang: TargetLanguage,
        _tone: Tone,
    ) -> Result<Vec<String>> {
        let tl = map_target_lang_to_google_web(target_lang);
        let mut all = Vec::with_capacity(texts.len());
        for group in group_by_chars(texts, MAX_BATCH_CHARS) {
            let out = self.bridge.enqueue_and_wait(&group.join("\n"), tl).await?;
            let lines: Vec<String> = out.split('\n').map(|l| l.trim().to_string()).collect();
            if lines.len() != group.len() {
                return Err(anyhow!(
                    "Google Translate trả về {} dòng cho {} câu",
                    lines.len(),
                    group.len()
                ));
            }
            all.extend(lines);
        }
        Ok(all)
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

    async fn spawn_test_server(bridge: Arc<GoogleWebBridge>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                if let Ok((stream, _)) = listener.accept().await {
                    let b = bridge.clone();
                    tokio::spawn(async move {
                        let _ = handle_http_connection(b, stream).await;
                    });
                }
            }
        });
        port
    }

    async fn raw_request(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).await.unwrap();
        String::from_utf8_lossy(&out).to_string()
    }

    #[tokio::test]
    async fn rejects_web_page_origins_and_resource_loads() {
        let bridge = GoogleWebBridge::new();
        let port = spawn_test_server(bridge).await;

        let evil = raw_request(
            port,
            "GET /poll?tab=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\n\r\n",
        )
        .await;
        assert!(evil.starts_with("HTTP/1.1 403"), "{evil}");
        assert!(!evil.contains("Access-Control-Allow-Origin"));

        let img = raw_request(
            port,
            "GET /poll?tab=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nSec-Fetch-Mode: no-cors\r\n\r\n",
        )
        .await;
        assert!(img.starts_with("HTTP/1.1 403"), "{img}");

        let rebinding = raw_request(
            port,
            "GET /status HTTP/1.1\r\nHost: attacker.example:17890\r\n\r\n",
        )
        .await;
        assert!(rebinding.starts_with("HTTP/1.1 403"), "{rebinding}");

        let ext = raw_request(
            port,
            "GET /status HTTP/1.1\r\nHost: 127.0.0.1:17890\r\nOrigin: chrome-extension://abcdef\r\nSec-Fetch-Mode: cors\r\n\r\n",
        )
        .await;
        assert!(ext.starts_with("HTTP/1.1 200"), "{ext}");
        assert!(ext.contains("Access-Control-Allow-Origin: chrome-extension://abcdef"));
    }

    #[tokio::test]
    async fn waiting_poll_gets_job_immediately_without_lost_wakeup() {
        let bridge = GoogleWebBridge::new();
        let port = spawn_test_server(bridge.clone()).await;
        let client = reqwest::Client::new();
        // Đăng ký extension + tab.
        let _ = client
            .get(format!("http://127.0.0.1:{port}/poll?tab=1"))
            .timeout(Duration::from_millis(200))
            .send()
            .await;
        let _ = bridge.status_summary().await;

        let url = format!("http://127.0.0.1:{port}/poll?tab=1");
        let c2 = client.clone();
        let poller = tokio::spawn(async move {
            let started = Instant::now();
            let v: serde_json::Value = c2.get(url).send().await.unwrap().json().await.unwrap();
            (started.elapsed(), v)
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let b = bridge.clone();
        let _enq = tokio::spawn(async move { b.enqueue_and_wait("Xin chào", "en").await });
        let (elapsed, v) = poller.await.unwrap();
        assert_eq!(v["job"]["text"], "Xin chào");
        assert!(elapsed < Duration::from_secs(2), "poll chậm: {elapsed:?}");
    }

    #[tokio::test]
    async fn aborting_a_request_clears_pending_job() {
        let bridge = GoogleWebBridge::new();
        {
            let mut st = bridge.lock_state();
            let now = Instant::now();
            st.last_bridge_heartbeat = Some(now);
            st.last_tab_heartbeat = Some(now);
        }
        let b = bridge.clone();
        let task = tokio::spawn(async move { b.enqueue_and_wait("câu cũ", "en").await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(bridge.lock_state().pending_job.is_some());
        task.abort();
        let _ = task.await;
        let st = bridge.lock_state();
        assert!(st.pending_job.is_none());
        assert!(st.waiters.is_empty());
    }

    #[test]
    fn groups_sentences_under_char_limit() {
        let texts: Vec<String> = ["aaaa", "bbbb", "cccc", "dddd"].iter().map(|s| s.to_string()).collect();
        let groups = group_by_chars(&texts, 10);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[1].len(), 2);
        // Một câu dài hơn giới hạn vẫn tạo nhóm riêng, không bị bỏ.
        let long = vec!["x".repeat(50)];
        assert_eq!(group_by_chars(&long, 10).len(), 1);
    }

    #[tokio::test]
    async fn batch_translates_all_sentences_in_one_tab_job() {
        let bridge = GoogleWebBridge::new();
        let port = spawn_test_server(bridge.clone()).await;
        let client = reqwest::Client::new();

        // Extension giả lập: nhận job, trả về từng dòng viết hoa.
        let jobs_seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = jobs_seen.clone();
        let c = client.clone();
        tokio::spawn(async move {
            loop {
                let v: serde_json::Value = c
                    .get(format!("http://127.0.0.1:{port}/poll?tab=1"))
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if v["job"].is_null() {
                    continue;
                }
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let text = v["job"]["text"].as_str().unwrap().to_uppercase();
                c.post(format!("http://127.0.0.1:{port}/result"))
                    .json(&serde_json::json!({
                        "id": v["job"]["id"], "translated": text, "error": null
                    }))
                    .send()
                    .await
                    .unwrap();
            }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;

        let provider = GoogleWebProvider::new(bridge);
        let texts = vec!["một".to_string(), "hai".to_string(), "ba".to_string()];
        let out = provider
            .translate_batch(&texts, TargetLanguage::English, Tone::Casual)
            .await
            .unwrap();
        assert_eq!(out, vec!["MỘT", "HAI", "BA"]);
        assert_eq!(jobs_seen.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
