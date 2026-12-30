// 크로스 플랫폼 파일 교체 유틸 — GUI(src-tauri)와 MCP·CLI(kura-mcp) 공용.

use std::fs;
use std::io;
use std::path::Path;

/// 파일을 원자적으로 교체한다.
/// Windows에서는 동시 읽기·백신 스캔으로 `rename`이 일시적 공유 위반(`ERROR_ACCESS_DENIED`/`ERROR_SHARING_VIOLATION`)을
/// 낼 수 있어 대상이 디렉터리가 아닐 때만 짧은 백오프로 재시도한다.
pub fn rename_atomic(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        fs::rename(from, to)
    }
    #[cfg(windows)]
    {
        const ERROR_ACCESS_DENIED: i32 = 5;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        const DELAYS_MS: [u64; 5] = [5, 10, 20, 40, 80];
        let mut last_err = match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        for delay in DELAYS_MS {
            if !matches!(
                last_err.raw_os_error(),
                Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
            ) || to.is_dir()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(delay));
            match fs::rename(from, to) {
                Ok(()) => return Ok(()),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }
}
