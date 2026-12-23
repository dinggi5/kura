// 검증된 x402 예시 서비스 정적 카탈로그 조회 커맨드(오프라인 전용, 외부 HTTP 호출 없음).

use crate::policy;

/// 오프라인에 수록된 검증된 x402 예시 서비스 목록을 반환한다.
#[tauri::command]
pub fn get_service_catalog() -> Vec<policy::ServiceEntry> {
    policy::catalog_services().to_vec()
}

#[cfg(test)]
mod tests {
    use super::get_service_catalog;

    #[test]
    fn get_service_catalog_returns_all_verified_entries() {
        let entries = get_service_catalog();
        assert_eq!(entries.len(), 7);
        assert!(entries.iter().any(|e| e.id == "exa-search"));
        assert!(entries.iter().any(|e| e.id == "weatherxm-testnet"));
    }
}
