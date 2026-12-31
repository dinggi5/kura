// 외부 응답 출처 추적(Taint Tracking) 공용 계약 및 저장 형식.

use crate::guard::{
    has_unsafe_control_chars, TAINT_FUTURE_TOLERANCE_SECS, TAINT_MAX_ENTRIES,
    TAINT_MAX_STR_CHARS, TAINT_TTL_SECS,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// GUI 하트비트 `capabilities`에 실어 출처 추적 프로토콜 지원을 알리는 식별자.
pub const CAPABILITY_TAINT_V1: &str = "taint-v1";
/// GUI 하트비트 `capabilities`에 실어 무인 자율 승인(`headless_auto_only`) 처리 지원을 알리는 식별자.
pub const CAPABILITY_HEADLESS_AUTO_V1: &str = "headless-auto-v1";
/// 출처 추적 저장 디렉터리 이름(`~/.kura/taint`).
pub const TAINT_DIR_NAME: &str = "taint";
/// 출처 추적 파일 스키마 버전.
pub const TAINT_STORE_VERSION: u8 = 1;
/// 지갑을 확인할 수 없을 때 사용하는 미귀속 저장소 키.
pub const TAINT_UNATTRIBUTED_KEY: &str = "unattributed";

/// 결제 요청에 부착하는 외부 응답 출처 검사 증거.
/// 구버전 MCP 요청은 두 필드가 생략되어 `taint_checked == false`, `tainted_from == None`으로 역직렬화된다.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub struct TaintEvidence {
    #[serde(default)]
    pub taint_checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tainted_from: Option<String>,
}

impl TaintEvidence {
    /// 출처 검사를 마쳤고 교차 출처 유도가 없음을 명시한다.
    pub fn clean() -> Self {
        Self {
            taint_checked: true,
            tainted_from: Some(String::new()),
        }
    }

    /// 출처 검사에서 교차 출처·리다이렉트·부분 검사·저장소 장애를 감지했음을 명시한다.
    pub fn tainted(from: impl Into<String>) -> Self {
        Self {
            taint_checked: true,
            tainted_from: Some(from.into()),
        }
    }

    /// 명시적으로 검사 완료 및 오염 없음 상태인지 판별한다.
    pub fn is_clear(&self) -> bool {
        self.taint_checked && self.tainted_from.as_deref() == Some("")
    }

    /// `tainted_from` 문자열이 규약 형식과 문자 위생을 만족하는지 검증한다.
    pub fn is_valid_tainted_from(s: &str) -> bool {
        if s.is_empty() {
            return true;
        }
        if s.chars().count() > TAINT_MAX_STR_CHARS || has_unsafe_control_chars(s) {
            return false;
        }
        if s == "partial:store" {
            return true;
        }
        let origin = s
            .strip_prefix("redirect:")
            .or_else(|| s.strip_prefix("partial:"))
            .unwrap_or(s);
        is_valid_normalized_origin(origin)
    }
}

/// `tainted_from` 사유 분류.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaintReason {
    Body,
    Redirect,
    Partial,
    Store,
}

/// 정규화된 `tainted_from` 값을 `(source, reason)`으로 해석한다.
/// 비어 있으면 `None`, 형식이 잘못되면 오류를 반환한다.
pub fn parse_tainted_from(raw: &str) -> Result<Option<(String, TaintReason)>, &'static str> {
    if raw.is_empty() {
        return Ok(None);
    }
    if !TaintEvidence::is_valid_tainted_from(raw) {
        return Err("invalid tainted_from format");
    }
    if raw == "partial:store" {
        return Ok(Some((String::new(), TaintReason::Store)));
    }
    if let Some(src) = raw.strip_prefix("redirect:") {
        return Ok(Some((src.to_string(), TaintReason::Redirect)));
    }
    if let Some(src) = raw.strip_prefix("partial:") {
        return Ok(Some((src.to_string(), TaintReason::Partial)));
    }
    Ok(Some((raw.to_string(), TaintReason::Body)))
}

fn is_valid_normalized_origin(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    if scheme != "http" && scheme != "https" {
        return false;
    }
    !rest.is_empty()
        && !rest
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '@'))
}

/// 외부 응답 1건에서 추출한 교차 출처·주소 기록.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub struct ResponseTaint {
    pub source_origin: String,
    pub at_secs: u64,
    #[serde(default)]
    pub cross_origins: Vec<String>,
    #[serde(default)]
    pub addresses: Vec<String>,
    #[serde(default)]
    pub from_redirect: bool,
    #[serde(default)]
    pub partial: bool,
}

/// `~/.kura/taint/<key>.json` 영속 저장소 스키마.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub struct TaintStoreFile {
    pub v: u8,
    #[serde(default)]
    pub entries: Vec<ResponseTaint>,
    /// 저장소 손상·쓰기 실패·만료 전 항목 밀림 등으로 추적 공백이 생긴 시각(유닉스 초).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_degraded_at: Option<u64>,
}

impl Default for TaintStoreFile {
    fn default() -> Self {
        Self {
            v: TAINT_STORE_VERSION,
            entries: Vec::new(),
            store_degraded_at: None,
        }
    }
}

/// 안전한 저장소 키(64자리 소문자 hex 해시 또는 `unattributed`)인지 검증한다.
pub fn taint_key_ok(key: &str) -> bool {
    key == TAINT_UNATTRIBUTED_KEY
        || (key.len() == 64 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// 데이터 디렉터리 아래 출처 추적 데이터·잠금 파일 경로를 반환한다.
pub fn taint_store_paths(data_dir: &Path, key: &str) -> Option<(PathBuf, PathBuf)> {
    if !taint_key_ok(key) {
        return None;
    }
    let dir = data_dir.join(TAINT_DIR_NAME);
    Some((dir.join(format!("{key}.json")), dir.join(format!("{key}.lock"))))
}

/// 저장소에서 만료(900초 초과) 항목과 미래 시각(60초 초과) 항목을 정리하고 상한(16건)을 적용한다.
/// 만료 전 정상 항목이 상한 때문에 밀려나거나 시계 이상이 발견되면 `store_degraded_at`을 갱신한다.
pub fn prune_taint_store(store: &mut TaintStoreFile, now: u64) {
    let mut saw_future = false;
    store.entries.retain(|e| {
        if e.at_secs > now.saturating_add(TAINT_FUTURE_TOLERANCE_SECS) {
            saw_future = true;
            return false;
        }
        now.saturating_sub(e.at_secs) <= TAINT_TTL_SECS
    });
    if saw_future {
        store.store_degraded_at = Some(
            store
                .store_degraded_at
                .map_or(now, |prev| prev.max(now)),
        );
    }
    // 최신순 정렬 후 동일한 출처·대상·주소·불완전 근거를 중복 병합해 반복 응답에 의한 오탐 밀림을 막는다.
    store.entries.sort_by_key(|b| std::cmp::Reverse(b.at_secs));
    let mut deduped: Vec<ResponseTaint> = Vec::with_capacity(store.entries.len());
    for entry in store.entries.drain(..) {
        let same = deduped.iter().any(|prev| {
            prev.source_origin == entry.source_origin
                && prev.cross_origins == entry.cross_origins
                && prev.addresses == entry.addresses
                && prev.from_redirect == entry.from_redirect
                && prev.partial == entry.partial
        });
        if !same {
            deduped.push(entry);
        }
    }
    store.entries = deduped;
    if store.entries.len() > TAINT_MAX_ENTRIES {
        let evicted_max = store.entries[TAINT_MAX_ENTRIES..]
            .iter()
            .map(|e| e.at_secs)
            .max()
            .unwrap_or(now);
        store.entries.truncate(TAINT_MAX_ENTRIES);
        store.store_degraded_at = Some(
            store
                .store_degraded_at
                .map_or(evicted_max, |prev| prev.max(evicted_max)),
        );
    }
    if let Some(deg) = store.store_degraded_at {
        if deg > now.saturating_add(TAINT_FUTURE_TOLERANCE_SECS) {
            store.store_degraded_at = Some(now);
        } else if now.saturating_sub(deg) > TAINT_TTL_SECS {
            store.store_degraded_at = None;
        }
    }
}
