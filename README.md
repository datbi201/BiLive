# BiLive (MVP v0.1.0)

Ứng dụng Desktop Windows viết bằng Rust giúp soạn thảo văn bản song ngữ theo thời gian thực cho Chat (Zalo, Teams, Slack) và Email (Outlook, Gmail).

## Tính năng MVP (Giai đoạn 1)

- **Kích hoạt thông minh `Ctrl + Shift + Click`:** Tự kiểm tra qua Windows UI Automation, chỉ mở cửa sổ phụ khi click đúng ô nhập liệu (`Edit` / `Document`).
- **System Tray Icon:** Chuột phải để **Enable / Disable** nhanh, mở Cài đặt lõi dịch, đặt lại kích thước cửa sổ hoặc Thoát.
- **Cửa sổ phụ Resizable:** Kéo thay đổi kích thước tự do, ghi nhớ kích thước, luôn nổi phía trên ô nhập liệu.
- **Lõi dịch tách rời (`bilive-core`):** Hỗ trợ **BYOK** (Gemini Flash, OpenAI/OpenAI-compatible, DeepL) và **Local AI** (Ollama offline), kèm **Debounce** + **Autocheck theo đoạn** + hủy request cũ chống race condition.
- **Xuất song ngữ an toàn (`Ctrl + Enter`):** Tự ghép Tiếng Việt + Bản dịch, sao lưu Clipboard cũ, dán vào đúng cửa sổ đích và khôi phục Clipboard.

## Build nhanh trên Windows

```powershell
cargo test -p bilive-core
cargo build --release -p bilive-app
```
