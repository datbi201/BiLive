# BiLive — Quy tắc dự án cho Coding Agent

- **Kiến trúc 3 crate:**
  - `crates/bilive-core`: Lõi dịch độc lập nền tảng (Provider trait cho BYOK AI & Local AI, Debounce, Segment Cache/Autocheck, Formatter song ngữ).
  - `crates/bilive-win32`: Hook chuột+phím `Ctrl + Shift + Click`, Windows UI Automation kiểm tra đúng ô nhập liệu, lưu `HWND`, sao lưu/khôi phục Clipboard + `SendInput` `Ctrl+V`.
  - `crates/bilive-app`: Giao diện cửa sổ nổi `egui/eframe` thay đổi kích thước được, System Tray icon (chuột phải Enable/Disable), màn hình cấu hình lõi dịch.
- **Nguyên tắc:**
  - Không lưu API Key vào kho Git.
  - Không để `bilive-core` phụ thuộc vào `windows` hoặc `eframe`.
  - Chạy `cargo test -p bilive-core` trước khi commit.
