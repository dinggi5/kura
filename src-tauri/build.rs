fn main() {
    // 신규 체크아웃 직후 cargo test가 실패하지 않도록 미생성 kura.mcpb 자리표시자를 둔다.
    // 번들 빌드 시 build-mcpb.sh가 바이트 비교로 실제 번들로 교체한다.
    let res = std::path::Path::new("resources/kura.mcpb");
    if !res.exists() {
        let _ = std::fs::create_dir_all("resources");
        let _ = std::fs::write(res, b"");
    }
    tauri_build::build()
}
