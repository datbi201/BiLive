# BiLive v0.2.5

<img src="crates/bilive-app/assets/icon_256.png" width="96" align="right" alt="BiLive icon">

Ứng dụng Desktop Windows viết bằng Rust giúp soạn thảo văn bản song ngữ theo thời gian thực cho Chat (Zalo, Teams, Slack) và Email (Outlook, Gmail).

## Tính năng

- **Kích hoạt `Ctrl + Shift + Click`** vào ô nhập liệu (kiểm tra bằng Windows UI Automation, hỗ trợ cả Zalo PC / Electron).
- **Icon khay hệ thống:**
  - **1 click**: bật/tắt nhanh (icon xanh = đang bật, xám = tạm tắt).
  - **Kích đúp**: mở cửa sổ soạn thảo.
  - **Chuột phải**: menu Cài đặt, Đặt lại kích thước, Thoát.
- **Khởi động:** trong Cài đặt có **Chạy cùng Windows** và **Chạy thẳng xuống system tray**.
- **Cỡ chữ 2 ô soạn thảo:** nút **− / +** (hoặc `Ctrl + −` / `Ctrl + =`), ghi nhớ giữa các lần mở.
- **Lõi dịch (`bilive-core`):** Gemini, OpenAI/OpenAI-compatible (OpenRouter, Groq, NVIDIA NIM), DeepL, Ollama offline, tab Google Translate qua extension. Có debounce, cache theo câu, hủy yêu cầu cũ khi gõ tiếp, dịch theo lô (DeepL, Google Translate), timeout và thử lại.
- **Xuất song ngữ `Ctrl + Enter`:** ghép tiếng Việt + bản dịch, dán vào đúng cửa sổ đích.
  - Clipboard cũ được sao lưu đủ mọi định dạng (chữ, ảnh, file) và khôi phục sau khi dán.
  - Nội dung tạm không lọt vào Lịch sử clipboard (Win+V).
  - Tick **Gồm văn bản gốc** để xuất cả tiếng Việt + bản dịch; bỏ tick để chỉ xuất bản dịch.
- **Văn phong Thân mật / Lịch sự:** chỉ có tác dụng với Gemini, OpenAI/compatible và Ollama (gửi kèm trong prompt). Google Translate (tab web) và DeepL chỉ nhận văn bản + ngôn ngữ đích nên nút này tự ẩn đi.

## Bảo mật

- API key lưu trong **Windows Credential Manager** (mục `BiLive/...`), không ghi vào `config.toml`. Key của bản cũ được chuyển tự động ở lần chạy đầu.
- Cầu nối `127.0.0.1:17890` chỉ nhận yêu cầu từ extension BiLive, chặn trang web lạ.

## Build trên Windows

```powershell
cargo test -p bilive-core
cargo build --release -p bilive-app
```

Icon được nhúng vào `bilive-app.exe` lúc build (cần `rc.exe` của Windows SDK, có sẵn khi cài Rust MSVC; nếu thiếu thì chỉ cảnh báo).

Extension Chrome/Edge nằm trong thư mục `extension/` (xem `extension/README.txt`).
