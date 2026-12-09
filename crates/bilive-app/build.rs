//! Nhúng icon (assets/icon.ico) và thông tin phiên bản vào BiLive.exe khi build cho Windows.
//! Cần `rc.exe` (Windows SDK, có sẵn khi cài Rust MSVC) hoặc `windres` (MinGW). Nếu thiếu thì
//! chỉ cảnh báo, không làm hỏng bản build.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("ProductName", "BiLive")
        .set("FileDescription", "BiLive - Bilingual real-time composer")
        .set("CompanyName", "datbi201")
        .set("LegalCopyright", "MIT License")
        .set("OriginalFilename", "bilive-app.exe");
    if let Err(e) = res.compile() {
        println!("cargo:warning=Khong nhung duoc icon vao exe: {e}");
    }
}
