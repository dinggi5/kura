// x402 서비스 목록(내장 검증 예시 + 사용자 로컬 추가) 조회·추가·삭제 커맨드(오프라인 전용, 외부 HTTP 호출 없음).

use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;

use crate::i18n::{tf, ts};
use crate::policy::{
    self, all_services_in, append_custom_service, custom_service_id_ok, custom_services_path,
    read_custom_services_in, CustomServiceInput, CustomServiceRecord, ServiceEntry,
    CUSTOM_SERVICES_MAX_BYTES,
};
use crate::store::{data_dir, write_atomic};

static CATALOG_LOCK: Mutex<()> = Mutex::new(());

fn catalog_guard() -> std::sync::MutexGuard<'static, ()> {
    CATALOG_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// GUI에 전달하는 x402 서비스 목록 응답(내장 + 사용자 추가 병합 + 사용자 파일 오류).
#[derive(Serialize, Clone, Debug)]
pub struct ServiceCatalogView {
    pub services: Vec<ServiceEntry>,
    pub custom_error: Option<String>,
}

fn write_custom_services_in(dir: &Path, records: &[CustomServiceRecord]) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(records)
        .map_err(|e| tf!("서비스 목록 직렬화 실패: {e}", "Failed to serialize services: {e}"))?;
    bytes.push(b'\n');
    if bytes.len() > CUSTOM_SERVICES_MAX_BYTES {
        return Err(ts!(
            "사용자 서비스 목록이 최대 크기(256 KiB)를 초과해 저장하지 않았습니다.",
            "Custom services list exceeds the 256 KiB limit, so nothing was saved."
        )
        .into());
    }
    write_atomic(&custom_services_path(dir), &bytes)
}

fn localize_validation_error(err: String) -> String {
    if err.contains("URL must start with https://") {
        return ts!(
            "서비스 주소는 https:// 로 시작해야 합니다.",
            "Service URL must start with https://."
        )
        .into();
    }
    if err.contains("Local or private host is not allowed") {
        return ts!(
            "로컬·사설 네트워크 주소는 등록할 수 없습니다.",
            "Local or private network addresses cannot be added."
        )
        .into();
    }
    if err.contains("already registered") {
        return ts!(
            "이 네트워크에 같은 주소의 서비스가 이미 등록되어 있습니다.",
            "A service with this URL is already registered on this network."
        )
        .into();
    }
    if err.contains("Category must be") {
        return ts!(
            "분류를 입력하십시오 (최대 24자).",
            "Enter a category (up to 24 characters)."
        )
        .into();
    }
    if err.contains("Up to ") {
        return tf!(
            "사용자 서비스는 최대 {}개까지 추가할 수 있습니다.",
            "Up to {} custom services can be saved.",
            policy::MAX_CUSTOM_SERVICES
        );
    }
    err
}

/// 내장 예시와 사용자가 추가한 로컬 x402 서비스를 함께 반환한다.
#[tauri::command]
pub fn get_service_catalog() -> ServiceCatalogView {
    let Ok(dir) = data_dir() else {
        return ServiceCatalogView {
            services: policy::catalog_services().to_vec(),
            custom_error: None,
        };
    };
    let (services, custom_error) = all_services_in(&dir);
    let custom_error = custom_error.map(|e| {
        tf!(
            "사용자 추가 서비스 파일(custom_services.json)을 읽지 못했습니다: {e}",
            "Couldn't read custom_services.json: {e}"
        )
    });
    ServiceCatalogView {
        services,
        custom_error,
    }
}

/// 사용자 입력을 검증해 로컬 `custom_services.json`에 x402 서비스를 추가한다.
/// 기존 파일이 손상되어 있으면 덮어쓰지 않고 오류를 반환한다.
#[tauri::command]
pub fn add_custom_service(input: CustomServiceInput) -> Result<ServiceEntry, String> {
    let dir = data_dir()?;
    let _g = catalog_guard();
    let mut existing = read_custom_services_in(&dir).map_err(|e| {
        tf!(
            "기존 사용자 서비스 파일을 읽지 못해 저장하지 않았습니다: {e}",
            "Couldn't read existing custom services file, so nothing was saved: {e}"
        )
    })?;
    let created = append_custom_service(&mut existing, input).map_err(localize_validation_error)?;
    write_custom_services_in(&dir, &existing)?;
    Ok(created.to_service_entry())
}

/// 로컬 `custom_services.json`에서 사용자가 추가한 x402 서비스를 제거한다.
#[tauri::command]
pub fn remove_custom_service(id: String) -> Result<bool, String> {
    let id = id.trim().to_string();
    if !custom_service_id_ok(&id) {
        return Err(ts!(
            "기본 내장 서비스는 삭제할 수 없습니다.",
            "Built-in services cannot be removed."
        )
        .into());
    }
    let dir = data_dir()?;
    let _g = catalog_guard();
    let mut existing = read_custom_services_in(&dir).map_err(|e| {
        tf!(
            "기존 사용자 서비스 파일을 읽지 못해 삭제하지 않았습니다: {e}",
            "Couldn't read existing custom services file, so nothing was removed: {e}"
        )
    })?;
    let before = existing.len();
    existing.retain(|rec| rec.id != id);
    if existing.len() == before {
        return Ok(false);
    }
    write_custom_services_in(&dir, &existing)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_dir;

    fn sample_input(url: &str) -> CustomServiceInput {
        CustomServiceInput {
            name: "My Custom API".into(),
            url: url.into(),
            category: "data".into(),
            chain_id: policy::BASE_MAINNET_ID,
            approx_usdc: "0.004".into(),
            summary: "Custom x402 endpoint".into(),
            docs_url: "https://docs.example.com".into(),
        }
    }

    #[test]
    fn get_service_catalog_returns_all_verified_entries() {
        let _d = test_dir::use_temp("catalog-verified");
        let view = get_service_catalog();
        assert!(view.custom_error.is_none());
        assert_eq!(view.services.len(), 6);
        assert!(view.services.iter().any(|e| e.id == "exa-search"));
        assert!(view.services.iter().any(|e| e.id == "weatherxm-current"));
    }

    #[test]
    fn add_and_remove_custom_service_round_trip() {
        let _d = test_dir::use_temp("catalog-roundtrip");
        let mut inp = sample_input("https://api.example.com/v1/feed");
        inp.category = "금융".into();
        let created = add_custom_service(inp).unwrap();
        assert!(created.custom);
        assert_eq!(created.id, "custom-my-custom-api");
        assert_eq!(created.category, "금융");

        let view = get_service_catalog();
        assert!(view.custom_error.is_none());
        assert_eq!(view.services.len(), 7);
        assert!(view.services.iter().any(|s| s.id == created.id && s.custom));

        assert!(remove_custom_service("exa-search".into()).is_err());
        assert!(remove_custom_service(created.id.to_string()).unwrap());
        assert!(!remove_custom_service(created.id.to_string()).unwrap());
        assert_eq!(get_service_catalog().services.len(), 6);
    }

    #[test]
    fn corrupt_custom_file_blocks_overwrite_and_reports_error() {
        let _d = test_dir::use_temp("catalog-corrupt");
        let dir = data_dir().unwrap();
        std::fs::write(custom_services_path(&dir), b"not-json").unwrap();

        let view = get_service_catalog();
        assert_eq!(view.services.len(), 6);
        assert!(view.custom_error.is_some());

        assert!(add_custom_service(sample_input("https://api.example.com/v1/feed")).is_err());
        assert!(remove_custom_service("custom-anything".into()).is_err());
    }
}
