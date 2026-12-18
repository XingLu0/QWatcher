fn main() {
    // Tauri 默认只跟踪配置和权限。单独替换 ICO 时也要重新链接 Windows 的 EXE 图标。
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build()
}
