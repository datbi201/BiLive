# BiLive v0.3.2

<img src="crates/bilive-app/assets/icon_256.png" width="96" align="right" alt="BiLive icon">

Ứng dụng Desktop Windows viết bằng Rust giúp soạn thảo văn bản song ngữ theo thời gian thực cho Chat (Zalo, Teams, Slack) và Email (Outlook, Gmail).

## Tính năng

- **Kích hoạt `Ctrl + Shift + Click`** vào ô nhập liệu (kiểm tra bằng Windows UI Automation, hỗ trợ cả Zalo PC / Electron).
- **Nhập giọng nói bằng nút Micro (tích hợp VoiceToApp):** bấm nút **Micro** trên thanh công cụ để bật/dừng ghi âm qua Phần mềm B (`Agy / Antigravity`, `Claude`, `Gemini`, `GPT`); hỗ trợ cả chế độ phím tắt (`Ctrl+M`/`Ctrl+L`) lẫn tọa độ theo profile màn hình, tự nạp cấu hình từ `%LOCALAPPDATA%\VoiceToApp`, đọc chữ ưu tiên qua UIA, giữ nguyên clipboard gốc, dán vào ô nhập liệu rồi dịch ngay.
- **Chế độ `Ẩn ô Việt` (mới ở v0.3):** ẩn ô nhập tiếng Việt trên BiLive, đọc và dịch real-time ngay từ văn bản bạn gõ trực tiếp trong ô nhập liệu của ứng dụng đích; có nút chuyển nhanh **Toàn bộ ô** (mặc định khi mở) và **Chỉ phần mới** (chỉ dịch phần gõ thêm từ lúc mở BiLive). Hỗ trợ viết lại tiếng Việt bằng AI (nút cây đũa thần) cập nhật ngược vào ô đích và nhấn `Ctrl + Enter` trực tiếp từ ứng dụng đích để thay thế kết quả.
- **Icon khay hệ thống:**
  - **1 click**: bật/tắt nhanh (icon xanh = đang bật, xám = tạm tắt).
  - **Kích đúp**: mở cửa sổ soạn thảo.
  - **Chuột phải**: menu Cài đặt, Đặt lại kích thước, Thoát.
- **Khởi động:** trong Cài đặt có **Chạy cùng Windows** và **Chạy thẳng xuống system tray**.
- **Cỡ chữ & Khung soạn thảo linh hoạt:** nút **− / +** (hoặc `Ctrl + −` / `Ctrl + =`) chỉnh cỡ chữ; chiều cao 2 ô nhập/dịch tự động mở rộng theo độ dài văn bản và có thanh kéo ở giữa để chia tỉ lệ chiều cao theo ý muốn (nhấp đúp để cân bằng 50/50).
- **Lịch sử nhập liệu (`Ctrl+H` / nút Lịch sử):** tự động lưu cặp văn bản gốc và bản dịch vào `history.json`, hỗ trợ tìm kiếm, nạp lại vào khung soạn thảo hoặc copy nhanh.
- **Giao diện trực quan:** nút **Cài đặt** dùng icon bánh răng; hiển thị logo hãng dịch vụ đang dùng ngay cạnh nút Cài đặt (Google Translate, Gemini, OpenAI / NVIDIA NIM / Groq / OpenRouter, DeepL, Ollama).
- **Lõi dịch (`bilive-core`):** Google Translate (trực tiếp, không cần API key), Gemini, OpenAI/OpenAI-compatible (OpenRouter, Groq, NVIDIA NIM), DeepL, Ollama offline. Có debounce, cache theo câu, hủy yêu cầu cũ khi gõ tiếp, dịch theo lô (DeepL, Google Translate), timeout và thử lại.
- **Xuất song ngữ `Ctrl + Enter`:** ghép tiếng Việt + bản dịch, dán vào đúng cửa sổ đích và giữ nguyên kết quả đã xuất trong Clipboard để tiện dán lại khi cần.
  - Tick **Gồm văn bản gốc** để xuất cả tiếng Việt + bản dịch; bỏ tick để chỉ xuất bản dịch.
- **Văn phong Thân mật / Lịch sự:** chỉ có tác dụng với Gemini, OpenAI/compatible và Ollama (gửi kèm trong prompt). Google Translate và DeepL chỉ nhận văn bản + ngôn ngữ đích nên nút này tự ẩn đi.

## Bảo mật

- API key lưu trong **Windows Credential Manager** (mục `BiLive/...`), không ghi vào `config.toml`. Key của bản cũ được chuyển tự động ở lần chạy đầu.

## Build trên Windows

```powershell
cargo test -p bilive-core
cargo build --release -p bilive-app
```

Icon được nhúng vào `bilive-app.exe` lúc build (cần `rc.exe` của Windows SDK, có sẵn khi cài Rust MSVC; nếu thiếu thì chỉ cảnh báo).
