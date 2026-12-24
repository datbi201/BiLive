# BiLive v0.4.0

<img src="crates/bilive-app/assets/icon_256.png" width="96" align="right" alt="BiLive icon">

Ứng dụng Desktop Windows viết bằng Rust giúp soạn thảo văn bản song ngữ theo thời gian thực cho Chat (Zalo, Teams, Slack) và Email (Outlook, Gmail).

## Tính năng mới ở v0.4.0

- **Đa engine dịch miễn phí (bỏ Ollama local):** tham khảo từ `OverTrans-Gemini` và `F-Trans`, bổ sung chế độ **Auto** (ưu tiên Google đầu bảng) và xoay vòng qua 4 nhóm engine miễn phí không cần API key:
  1. **Google Translate (5 endpoint nội bộ):** `translate_a/t?client=gtx` (POST) → `translate_a/t?client=dict-chrome-ex` (POST) → `translate-pa.googleapis.com/v1/translateHtml` (tự lấy & cache key) → `batchexecute` RPC (`MkEWBc`) → `translate_a/single` (POST).
  2. **Microsoft Translator v3.0** (`X-MT-Signature` HMAC-SHA256).
  3. **Bing Translator** (token + cookie jar, tự làm mới phiên khi 401).
  4. **Yandex Browser Translate** (`browser.translate.yandex.net`).
- **Failover & Circuit Breaker chống lỗi `429`:**
  - Bật mặc định với **2 công tắc độc lập** trong Cài đặt: *Cho phép chuyển sang BYOK khác* và *Cho phép chuyển sang engine miễn phí*, kèm danh sách ưu tiên chỉnh thứ tự bằng nút `↑`/`↓`.
  - Cooldown tự động theo header `Retry-After` (mặc định 60 giây cho HTTP 429), cooldown độc lập cho từng endpoint phụ của Google; cache tách biệt theo từng engine thực tế nên kết quả dự phòng không làm nhiễm cache engine chính.
  - Chế độ **Auto (Miễn phí)** chỉ xoay vòng 4 engine miễn phí, không tự tiêu quota API key trả phí.
  - Nút **Viết lại tiếng Việt** tự failover giữa `Gemini` và `OpenAI / Compatible` đã có key.
- **Giảm gốc rễ 429 cho LLM:** bật **batch JSON-array** cho cả **Gemini** và **OpenAI / Compatible**, hạ `max_concurrency` xuống `1`, tự loại bỏ thẻ `<think>...</think>` và code fence markdown, mở rộng slider Debounce lên `200–2000 ms`.
- **Log chẩn đoán xoay vòng (`bilive.log`):** lưu cạnh `config.toml` tại `%APPDATA%\datbi201\BiLive\config\bilive.log` (giới hạn 1 MB, xoay sang `.log.1`), chỉ ghi thời gian, provider, mã HTTP, `Retry-After` và sự kiện failover — không lưu API key hay nội dung tin nhắn.
- **Tương thích cấu hình cũ:** file `config.toml` hoặc `history.json` từ bản cũ có `OllamaLocal` tự động chuyển sang `Auto` mà không gây lỗi.

## Tính năng cốt lõi

- **Kích hoạt `Ctrl + Shift + Click`** vào ô nhập liệu (Windows UI Automation, hỗ trợ Zalo PC / Electron / Microsoft Word `_WwG`).
- **Nhập giọng nói bằng nút Micro (tích hợp VoiceToApp):** hỗ trợ `Agy / Antigravity`, `Claude`, `Gemini`, `GPT` theo phím tắt hoặc tọa độ từng màn hình.
- **Chế độ `Ẩn ô Việt`:** đọc và dịch real-time trực tiếp từ ô nhập liệu ứng dụng đích (Toàn bộ ô / Chỉ phần mới), nhấn `Ctrl + Enter` để thay thế.
- **Icon khay hệ thống:** 1 click bật/tắt, kích đúp mở cửa sổ, chuột phải mở menu.
- **Bảo mật:** API key (`Gemini`, `OpenAI / Compatible`, `DeepL`) lưu trong **Windows Credential Manager** (`BiLive/...`), không ghi vào `config.toml`.

## Build & Kiểm thử trên Windows

```powershell
cargo test --workspace
cargo build --release -p bilive-app
```

Icon được nhúng vào `bilive-app.exe` lúc build (cần `rc.exe` của Windows SDK).
