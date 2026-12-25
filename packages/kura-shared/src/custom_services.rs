// 사용자 추가 x402 서비스 로컬 저장소(`custom_services.json`) 검증·병합 단일 정본.
// GUI(src-tauri)가 검증 후 원자적으로 쓰고, GUI·MCP·CLI가 동일한 규칙으로 읽는다.
// 추가·열람만으로 외부 서버 요청이나 자동 신뢰·자동 승인을 부여하지 않는다.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::catalog::{catalog_services, ServiceEntry, CATALOG_CATEGORIES};
pub use crate::custom_services_url::validate_public_https_url;
use crate::guard::has_unsafe_control_chars;
use crate::settings::{BASE_SEPOLIA_ID, SUPPORTED_CHAIN_IDS};

/// 로컬 데이터 폴더 내 사용자 추가 x402 서비스 파일명.
pub const CUSTOM_SERVICES_FILE: &str = "custom_services.json";
/// 사용자 추가 x402 서비스 최대 등록 개수.
pub const MAX_CUSTOM_SERVICES: usize = 50;
/// `custom_services.json` 최대 파일 크기(256 KiB).
pub const CUSTOM_SERVICES_MAX_BYTES: usize = 256 * 1024;
/// 사용자 추가 x402 서비스 ID 접두사.
pub const CUSTOM_SERVICE_PREFIX: &str = "custom-";

const MAX_NAME_CHARS: usize = 60;
const MAX_CATEGORY_CHARS: usize = 24;
const MAX_SUMMARY_CHARS: usize = 200;
const MAX_SLUG_CHARS: usize = 32;

/// 사용자가 새 x402 서비스를 추가할 때 전달하는 입력 계약.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CustomServiceInput {
    pub name: String,
    pub url: String,
    pub category: String,
    pub chain_id: u64,
    #[serde(default)]
    pub approx_usdc: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub docs_url: String,
}

/// `custom_services.json`에 저장되는 사용자 추가 x402 서비스 레코드.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CustomServiceRecord {
    pub id: String,
    pub name: String,
    pub category: String,
    pub chain_id: u64,
    pub origin: String,
    pub url: String,
    #[serde(default)]
    pub approx_usdc: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub docs_url: String,
}

impl CustomServiceRecord {
    /// GUI·MCP·CLI 공용 `ServiceEntry`로 변환한다.
    pub fn to_service_entry(&self) -> ServiceEntry {
        let network = if self.chain_id == BASE_SEPOLIA_ID {
            "base-sepolia"
        } else {
            "base"
        };
        ServiceEntry {
            id: Cow::Owned(self.id.clone()),
            name: Cow::Owned(self.name.clone()),
            category: Cow::Owned(self.category.clone()),
            chain_id: self.chain_id,
            network: Cow::Borrowed(network),
            origin: Cow::Owned(self.origin.clone()),
            method: Cow::Borrowed(""),
            url: Cow::Owned(self.url.clone()),
            approx_usdc: Cow::Owned(self.approx_usdc.clone()),
            sample_body: None,
            docs_url: Cow::Owned(self.docs_url.clone()),
            summary_ko: Cow::Owned(self.summary.clone()),
            summary_en: Cow::Owned(self.summary.clone()),
            note_ko: Cow::Borrowed(""),
            note_en: Cow::Borrowed(""),
            custom: true,
        }
    }
}

/// 데이터 폴더 기준 `custom_services.json` 경로.
pub fn custom_services_path(dir: &Path) -> PathBuf {
    dir.join(CUSTOM_SERVICES_FILE)
}

/// 사용자 추가 서비스 ID 형식 검증(`custom-<slug>`, 1~48자 소문자·숫자·단일 하이픈).
pub fn custom_service_id_ok(id: &str) -> bool {
    let Some(slug) = id.strip_prefix(CUSTOM_SERVICE_PREFIX) else {
        return false;
    };
    !slug.is_empty()
        && slug.len() <= 48
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--")
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn normalize_approx_usdc(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    let mut parts = s.split('.');
    let int_part = parts.next().unwrap_or("");
    let frac_part = parts.next();
    if parts.next().is_some()
        || int_part.is_empty()
        || int_part.len() > 6
        || !int_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("Estimated cost must be a positive decimal amount".into());
    }
    let clean_int = int_part.trim_start_matches('0');
    let clean_int = if clean_int.is_empty() { "0" } else { clean_int };
    let clean_frac = match frac_part {
        Some(f) => {
            if f.is_empty() || f.len() > 6 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return Err("Estimated cost supports up to 6 decimal places".into());
            }
            f.trim_end_matches('0')
        }
        None => "",
    };
    let is_zero = clean_int == "0" && clean_frac.is_empty();
    if is_zero {
        return Err("Estimated cost must be greater than zero".into());
    }
    if clean_frac.is_empty() {
        Ok(clean_int.to_string())
    } else {
        Ok(format!("{clean_int}.{clean_frac}"))
    }
}

fn canonical_url_key(url: &str) -> String {
    let without_slash = url.trim_end_matches('/');
    without_slash.to_string()
}

fn slugify_base(name: &str, origin: &str) -> String {
    let from_str = |src: &str| {
        let mut out = String::new();
        let mut last_dash = true;
        for ch in src.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
                last_dash = false;
            } else if !last_dash && !out.is_empty() {
                out.push('-');
                last_dash = true;
            }
            if out.len() >= MAX_SLUG_CHARS {
                break;
            }
        }
        out.trim_matches('-').to_string()
    };
    let slug = from_str(name);
    if !slug.is_empty() {
        return slug;
    }
    let host = origin.strip_prefix("https://").unwrap_or(origin);
    let host_slug = from_str(host);
    if !host_slug.is_empty() {
        return host_slug;
    }
    "service".to_string()
}

fn next_unique_id(base_slug: &str, existing_ids: &HashSet<String>) -> String {
    let first = format!("{CUSTOM_SERVICE_PREFIX}{base_slug}");
    if !existing_ids.contains(&first) && custom_service_id_ok(&first) {
        return first;
    }
    for n in 2..=9999 {
        let suffix = format!("-{n}");
        let max_base = 48usize.saturating_sub(suffix.len());
        let trimmed = base_slug
            .get(..base_slug.len().min(max_base))
            .unwrap_or(base_slug)
            .trim_end_matches('-');
        let prefix = if trimmed.is_empty() { "service" } else { trimmed };
        let candidate = format!("{CUSTOM_SERVICE_PREFIX}{prefix}{suffix}");
        if !existing_ids.contains(&candidate) && custom_service_id_ok(&candidate) {
            return candidate;
        }
    }
    format!("{CUSTOM_SERVICE_PREFIX}service-extra")
}

fn validate_record_fields(rec: &CustomServiceRecord) -> Result<CustomServiceRecord, String> {
    if !custom_service_id_ok(&rec.id) {
        return Err(format!("Invalid custom service id: {:?}", rec.id));
    }
    if catalog_services().iter().any(|b| b.id == rec.id) {
        return Err("Custom service id conflicts with built-in service".into());
    }
    let name = rec.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || has_unsafe_control_chars(name) {
        return Err(format!("Service name must be 1..={MAX_NAME_CHARS} characters"));
    }
    let raw_cat = rec.category.trim();
    if raw_cat.is_empty()
        || raw_cat.chars().count() > MAX_CATEGORY_CHARS
        || has_unsafe_control_chars(raw_cat)
    {
        return Err(format!(
            "Category must be 1..={MAX_CATEGORY_CHARS} characters"
        ));
    }
    let lower_cat = raw_cat.to_ascii_lowercase();
    let category = if CATALOG_CATEGORIES.contains(&lower_cat.as_str()) {
        lower_cat
    } else {
        raw_cat.to_string()
    };
    if !SUPPORTED_CHAIN_IDS.contains(&rec.chain_id) {
        return Err(format!("Unsupported chain_id: {}", rec.chain_id));
    }
    let (origin, url) = validate_public_https_url(&rec.url)?;
    let approx_usdc = normalize_approx_usdc(&rec.approx_usdc)?;
    let summary = rec.summary.trim();
    if summary.chars().count() > MAX_SUMMARY_CHARS || summary.chars().any(char::is_control) {
        return Err(format!("Summary must be at most {MAX_SUMMARY_CHARS} characters"));
    }
    let docs_url = if rec.docs_url.trim().is_empty() {
        String::new()
    } else {
        validate_public_https_url(&rec.docs_url)?.1
    };
    Ok(CustomServiceRecord {
        id: rec.id.clone(),
        name: name.to_string(),
        category,
        chain_id: rec.chain_id,
        origin,
        url,
        approx_usdc,
        summary: summary.to_string(),
        docs_url,
    })
}

/// 저장된 사용자 서비스 목록 전체를 검증한다(상한·중복 ID/URL 차단).
pub fn validate_stored_custom_services(
    raw: Vec<CustomServiceRecord>,
) -> Result<Vec<CustomServiceRecord>, String> {
    if raw.len() > MAX_CUSTOM_SERVICES {
        return Err(format!("Custom services exceed limit ({MAX_CUSTOM_SERVICES})"));
    }
    let mut ids = HashSet::new();
    let mut urls = HashSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for rec in raw {
        let clean = validate_record_fields(&rec)?;
        if !ids.insert(clean.id.clone()) {
            return Err(format!("Duplicate custom service id: {}", clean.id));
        }
        let key = (clean.chain_id, canonical_url_key(&clean.url));
        if !urls.insert(key) {
            return Err(format!("Duplicate custom service URL: {}", clean.url));
        }
        out.push(clean);
    }
    Ok(out)
}

/// 새 사용자 입력을 검증해 기존 목록에 추가하고 생성된 레코드를 반환한다.
pub fn append_custom_service(
    existing: &mut Vec<CustomServiceRecord>,
    input: CustomServiceInput,
) -> Result<CustomServiceRecord, String> {
    if existing.len() >= MAX_CUSTOM_SERVICES {
        return Err(format!("Up to {MAX_CUSTOM_SERVICES} custom services can be saved"));
    }
    let (origin, url) = validate_public_https_url(&input.url)?;
    let url_key = canonical_url_key(&url);
    if catalog_services()
        .iter()
        .any(|b| b.chain_id == input.chain_id && canonical_url_key(b.url.as_ref()) == url_key)
        || existing
            .iter()
            .any(|e| e.chain_id == input.chain_id && canonical_url_key(&e.url) == url_key)
    {
        return Err("A service with this URL is already registered on this network".into());
    }
    let existing_ids: HashSet<String> = existing.iter().map(|e| e.id.clone()).collect();
    let slug = slugify_base(&input.name, &origin);
    let id = next_unique_id(&slug, &existing_ids);
    let candidate = CustomServiceRecord {
        id,
        name: input.name,
        category: input.category,
        chain_id: input.chain_id,
        origin,
        url,
        approx_usdc: input.approx_usdc,
        summary: input.summary,
        docs_url: input.docs_url,
    };
    let clean = validate_record_fields(&candidate)?;
    existing.push(clean.clone());
    Ok(clean)
}

/// 데이터 폴더의 `custom_services.json`을 크기 상한과 스키마 검증을 거쳐 읽는다.
/// 파일이 없으면 빈 목록을 반환하고, 손상·초과·검증 실패 시 오류를 반환한다.
pub fn read_custom_services_in(dir: &Path) -> Result<Vec<CustomServiceRecord>, String> {
    let path = custom_services_path(dir);
    let file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut buf = Vec::new();
    let limit = CUSTOM_SERVICES_MAX_BYTES as u64;
    file.take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > CUSTOM_SERVICES_MAX_BYTES {
        return Err(format!("custom_services.json exceeds {CUSTOM_SERVICES_MAX_BYTES} bytes"));
    }
    let parsed: Vec<CustomServiceRecord> =
        serde_json::from_slice(&buf).map_err(|e| e.to_string())?;
    validate_stored_custom_services(parsed)
}

/// 내장 검증 예시와 데이터 폴더의 사용자 추가 서비스를 병합해 반환한다.
/// `custom_services.json`이 손상된 경우 내장 목록은 유지하고 오류 문자열을 함께 반환한다.
pub fn all_services_in(dir: &Path) -> (Vec<ServiceEntry>, Option<String>) {
    let mut entries = catalog_services().to_vec();
    match read_custom_services_in(dir) {
        Ok(custom) => {
            entries.extend(custom.iter().map(CustomServiceRecord::to_service_entry));
            (entries, None)
        }
        Err(err) => (entries, Some(err)),
    }
}
