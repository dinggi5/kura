// 캐시 파일 읽기·쓰기·축출. 파일 이름은 칸 값의 SHA-256이라 URL이 이름에 드러나지 않는다.
// 이름이 겹쳐도 다른 칸의 응답을 돌려주지 않도록 읽을 때 모든 칸 값을 다시 대조한다.

use super::Scope;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use kura_shared::{CACHE_ENTRY_MAX_BYTES, CACHE_MAX_TTL_SECS};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub const CACHE_VERSION: u32 = 1;
/// 시계가 조금 어긋난 기록은 허용하되 그보다 미래인 기록은 버린다.
const CLOCK_SKEW_SECS: u64 = 60;
/// 한 번의 정리에서 살펴볼 디렉터리 항목 상한.
const SCAN_LIMIT: usize = 4 * kura_shared::CACHE_MAX_ENTRIES;
/// 쓰다 멈춘 임시 파일을 지우기까지 기다리는 시간.
const STALE_TMP_SECS: u64 = 600;

/// 캐시 파일 한 개(`~/.kura/cache/<hex>.json`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CachedResponse {
    pub v: u32,
    pub chain_id: u64,
    pub owner: String,
    pub from: String,
    pub agent: String,
    pub url: String,
    pub stored_at: u64,
    pub expires_at: u64,
    pub status: u16,
    /// 소문자 MIME(파라미터 제외).
    pub content_type: String,
    /// 출처 재검사에 다시 넣을 응답 헤더.
    pub headers: Vec<(String, String)>,
    pub body_b64: String,
    pub sha256: String,
    pub bytes: u64,
    /// 처음 결제한 USDC 십진 금액.
    pub amount: String,
    pub pay_to: String,
    pub origin: String,
}

impl CachedResponse {
    fn matches(&self, s: &Scope) -> bool {
        self.v == CACHE_VERSION
            && self.chain_id == s.chain_id
            && self.owner == s.owner
            && self.from == s.from
            && self.agent == s.agent
            && self.url == s.url
    }
}

fn put(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u64).to_le_bytes());
    h.update(bytes);
}

impl Scope {
    /// 칸 값마다 길이를 앞에 붙여 경계가 섞이지 않게 한다.
    pub fn file_name(&self) -> String {
        let mut h = Sha256::new();
        put(&mut h, &self.chain_id.to_le_bytes());
        put(&mut h, self.owner.as_bytes());
        put(&mut h, self.from.as_bytes());
        put(&mut h, self.agent.as_bytes());
        put(&mut h, self.url.as_bytes());
        format!("{}.json", alloy::hex::encode(h.finalize()))
    }
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    alloy::hex::encode(Sha256::digest(bytes))
}

fn cache_file_name(name: &str) -> bool {
    name.len() == 69
        && name.ends_with(".json")
        && name[..64]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// base64·JSON 부풀림을 감안한 파일 크기 상한.
fn max_file_bytes() -> u64 {
    (CACHE_ENTRY_MAX_BYTES as u64) * 2 + 64 * 1024
}

fn regular_len(path: &Path) -> Option<u64> {
    let m = path.symlink_metadata().ok()?;
    m.file_type().is_file().then_some(m.len())
}

/// 칸에 맞는 유효한 응답과 본문을 돌려준다. 만료·손상된 파일은 지운다.
pub fn lookup_in(dir: &Path, scope: &Scope, now: u64) -> Option<(CachedResponse, Vec<u8>)> {
    let path = dir.join(scope.file_name());
    let len = regular_len(&path)?;
    if len > max_file_bytes() {
        let _ = fs::remove_file(&path);
        return None;
    }
    let Ok(rec) = fs::read(&path).map(|b| serde_json::from_slice::<CachedResponse>(&b)) else {
        return None;
    };
    let Ok(rec) = rec else {
        let _ = fs::remove_file(&path);
        return None;
    };
    if !rec.matches(scope) {
        return None;
    }
    let body = B64.decode(&rec.body_b64).ok();
    let valid = now < rec.expires_at
        && rec.stored_at <= now.saturating_add(CLOCK_SKEW_SECS)
        && rec.expires_at.saturating_sub(rec.stored_at) <= CACHE_MAX_TTL_SECS
        && body.as_ref().is_some_and(|b| {
            b.len() as u64 == rec.bytes
                && b.len() <= CACHE_ENTRY_MAX_BYTES
                && std::str::from_utf8(b).is_ok()
                && sha256_hex(b) == rec.sha256
        });
    if !valid {
        let _ = fs::remove_file(&path);
        return None;
    }
    body.map(|b| (rec, b))
}

/// 캐시 디렉터리를 0700으로 만들거나 확인한다(심볼릭 링크는 거부).
fn private_dir(dir: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.recursive(true).create(dir)?;
    let meta = dir.symlink_metadata()?;
    if !meta.file_type().is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o777 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// 0600 임시 파일에 쓴 뒤 이름을 바꿔 읽는 쪽이 반쯤 쓴 파일을 보지 않게 한다.
pub(super) fn write_private(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(format!(".{name}.{}.tmp", crate::payment::new_id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = opts
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_data()))
        .and_then(|()| kura_shared::rename_atomic(&tmp, &dir.join(name)));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// 응답을 저장하고 용량 상한을 맞춘다.
pub fn store_in(dir: &Path, rec: &CachedResponse, now: u64) -> Result<(), String> {
    let scope = Scope {
        chain_id: rec.chain_id,
        owner: rec.owner.clone(),
        from: rec.from.clone(),
        agent: rec.agent.clone(),
        agent_id: String::new(),
        url: rec.url.clone(),
    };
    let name = scope.file_name();
    let bytes = serde_json::to_vec(rec).map_err(|e| e.to_string())?;
    private_dir(dir).map_err(|e| e.to_string())?;
    write_private(dir, &name, &bytes).map_err(|e| e.to_string())?;
    evict_in(
        dir,
        now,
        kura_shared::CACHE_MAX_ENTRIES,
        kura_shared::CACHE_TOTAL_MAX_BYTES,
        &name,
    );
    Ok(())
}

/// 정리에 필요한 필드만 읽는다.
#[derive(Deserialize)]
struct Stamp {
    v: u32,
    stored_at: u64,
    expires_at: u64,
}

fn age_secs(meta: &fs::Metadata, now: u64) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(u64::MAX, |d| now.saturating_sub(d.as_secs()))
}

/// 만료·손상 파일을 지우고, 개수·총용량 상한을 넘으면 오래 저장된 것부터 지운다(`keep`은 남긴다).
pub fn evict_in(dir: &Path, now: u64, max_entries: usize, max_bytes: u64, keep: &str) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut live: Vec<(u64, String, u64)> = Vec::new();
    for entry in rd.flatten().take(SCAN_LIMIT) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        // 심볼릭 링크와 디렉터리는 따라가지도 지우지도 않는다.
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        if name.starts_with('.') && name.ends_with(".tmp") {
            if age_secs(&meta, now) > STALE_TMP_SECS {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if !cache_file_name(&name) {
            continue;
        }
        let stamp = (meta.len() <= max_file_bytes())
            .then(|| fs::read(&path).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice::<Stamp>(&b).ok())
            .filter(|s| s.v == CACHE_VERSION);
        match stamp {
            Some(s) if name == keep || now < s.expires_at => {
                live.push((s.stored_at, name, meta.len()));
            }
            _ => {
                let _ = fs::remove_file(&path);
            }
        }
    }
    live.sort();
    let mut count = live.len();
    let mut total: u64 = live.iter().map(|(_, _, len)| len).sum();
    for (_, name, len) in live {
        if count <= max_entries && total <= max_bytes {
            break;
        }
        if name == keep {
            continue;
        }
        if fs::remove_file(dir.join(&name)).is_ok() {
            count -= 1;
            total = total.saturating_sub(len);
        }
    }
}
