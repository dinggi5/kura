// 파일 무결성 기준점 — 마지막으로 쓴 파일 다이제스트를 앱 폴더 밖 보안 저장소에 둔다.
// 파일만 지우거나 예전 사본으로 되돌리거나 고치면 기준점과 어긋나 최초 실행과 구분된다.

use crate::i18n::ts;
use sha2::{Digest, Sha256};
use std::path::Path;

const HEAD_V1: u8 = 1;

/// 읽은 파일을 기준점과 대조한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// 기준점도 파일도 없다(최초 실행).
    Fresh,
    /// 기준점 없이 파일만 있다(이전 판에서 올라옴). 다음 기록 때 기준점을 만든다.
    Unanchored,
    /// 파일이 기준점과 일치한다.
    Verified,
    /// 기준점은 있는데 파일이 없거나 다르다.
    Broken,
}

pub(crate) fn unavailable() -> String {
    ts!(
        "키체인에서 장부 기준점을 확인하지 못해 결제를 멈췄습니다.",
        "Payments are paused because the ledger checkpoint in Keychain couldn't be verified."
    )
    .into()
}

fn account(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    format!("file-head:{}", alloy::primitives::hex::encode(&digest[..16]))
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn decode(raw: &[u8]) -> Option<Vec<[u8; 32]>> {
    let (&[v, n], rest) = raw.split_first_chunk::<2>()?;
    if v != HEAD_V1 || n == 0 || rest.len() != n as usize * 32 {
        return None;
    }
    Some(
        rest.chunks_exact(32)
            .map(|c| c.try_into().expect("32바이트 조각"))
            .collect(),
    )
}

fn encode(digests: &[[u8; 32]]) -> Vec<u8> {
    let mut out = vec![HEAD_V1, digests.len() as u8];
    for d in digests {
        out.extend_from_slice(d);
    }
    out
}

fn head(path: &Path) -> Result<Option<Vec<[u8; 32]>>, String> {
    match crate::secure_store::get(&account(path)).map_err(|_| unavailable())? {
        None => Ok(None),
        // 형식이 깨진 기준점은 어떤 파일도 받아들이지 않는다.
        Some(raw) => Ok(Some(decode(&raw).unwrap_or_default())),
    }
}

/// 디스크에서 읽은 원문(`None` = 파일 없음)을 기준점과 대조한다. 보안 저장소 오류는 `Err`.
pub(crate) fn check(path: &Path, bytes: Option<&[u8]>) -> Result<Check, String> {
    Ok(match (head(path)?, bytes) {
        (None, None) => Check::Fresh,
        (None, Some(_)) => Check::Unanchored,
        (Some(list), Some(b)) if list.contains(&digest(b)) => Check::Verified,
        (Some(_), _) => Check::Broken,
    })
}

/// 기준점을 먼저 «이전 또는 새 내용» 으로 넓힌 뒤 파일을 쓰고, 쓰기가 끝나면 새 내용으로 좁힌다.
/// 중간에 멈춰도 두 내용 모두 정상으로 읽힌다. 기준점을 넓히지 못하면 파일을 쓰지 않는다.
pub(crate) fn commit<E>(
    path: &Path,
    bytes: &[u8],
    write: impl FnOnce() -> Result<(), E>,
    store_err: impl Fn(String) -> E,
) -> Result<(), E> {
    let next = digest(bytes);
    let mut pending = vec![next];
    let current = head(path).map_err(&store_err);
    // 지금 받아들이는 내용만 넓힌 기준점에 남긴다. 바깥에서 바뀐 사본이 함께 인정되지 않게 한다.
    if let (Ok(old), Ok(accepted)) = (std::fs::read(path), &current) {
        let old = digest(&old);
        if old != next && accepted.as_ref().is_none_or(|list| list.contains(&old)) {
            pending.push(old);
        }
    }
    current?;
    let key = account(path);
    if crate::secure_store::set(&key, &encode(&pending)).is_err() {
        return Err(store_err(unavailable()));
    }
    write()?;
    // 좁히기에 실패해도 넓힌 기준점이 새 내용을 이미 받아들인다.
    let _ = crate::secure_store::set(&key, &encode(&[next]));
    Ok(())
}

/// 사람이 확인하고 새로 시작할 때 기준점을 지워 최초 실행 상태로 되돌린다.
pub(crate) fn forget(path: &Path) -> Result<(), String> {
    crate::secure_store::delete(&account(path)).map_err(|_| unavailable())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> (crate::store::test_dir::Guard, std::path::PathBuf) {
        let guard = crate::store::test_dir::use_temp("integrity");
        let path = guard.0.join("f.json");
        (guard, path)
    }

    fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
        commit(path, bytes, || crate::store::write_atomic(&path.to_path_buf(), bytes), |e| e)
    }

    #[test]
    fn first_run_and_legacy_files_are_told_apart_from_missing_ones() {
        let (_g, path) = temp();
        assert_eq!(check(&path, None).unwrap(), Check::Fresh);
        assert_eq!(check(&path, Some(b"old")).unwrap(), Check::Unanchored);
        write(&path, b"a").unwrap();
        assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Verified);
        assert_eq!(check(&path, None).unwrap(), Check::Broken);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Broken);
    }

    #[test]
    fn earlier_copies_are_rejected_after_a_new_write() {
        let (_g, path) = temp();
        write(&path, b"a").unwrap();
        write(&path, b"b").unwrap();
        assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Broken);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
    }

    #[test]
    fn an_interrupted_write_accepts_either_content() {
        let (_g, path) = temp();
        write(&path, b"a").unwrap();
        let r: Result<(), String> = commit(&path, b"b", || Err("멈춤".into()), |e| e);
        assert!(r.is_err());
        assert_eq!(check(&path, Some(b"a")).unwrap(), Check::Verified);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
    }

    #[test]
    fn a_tampered_copy_is_not_accepted_alongside_a_new_write() {
        let (_g, path) = temp();
        write(&path, b"a").unwrap();
        std::fs::write(&path, b"x").unwrap();
        let r: Result<(), String> = commit(&path, b"b", || Err("멈춤".into()), |e| e);
        assert!(r.is_err());
        assert_eq!(check(&path, Some(b"x")).unwrap(), Check::Broken);
        assert_eq!(check(&path, Some(b"b")).unwrap(), Check::Verified);
    }

    #[test]
    fn store_failures_block_reads_and_writes() {
        let (_g, path) = temp();
        crate::secure_store::set_failing(true);
        assert!(check(&path, None).is_err());
        assert!(write(&path, b"a").is_err());
        assert!(!path.exists());
        crate::secure_store::set_failing(false);
    }

    #[test]
    fn a_malformed_head_accepts_nothing() {
        let (_g, path) = temp();
        crate::secure_store::set(&account(&path), b"\x01\x05xx").unwrap();
        assert_eq!(check(&path, Some(b"")).unwrap(), Check::Broken);
    }
}
