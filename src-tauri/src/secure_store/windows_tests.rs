// Windows Credential Manager 실물 저장·조회·덮어쓰기·삭제·재시작 영속성 검증 테스트.

use super::{windows as wincred, StoreTier, StoredItem};
use alloy::primitives::hex;
use std::process::{Command, Stdio};
use windows_sys::Win32::Security::Credentials::CRED_MAX_CREDENTIAL_BLOB_SIZE;

const CHILD_ACCOUNT: &str = "KURA_TEST_WINCRED_CHILD_ACCOUNT";
const CHILD_HEX: &str = "KURA_TEST_WINCRED_CHILD_HEX";

struct Cleanup(String);

impl Cleanup {
    fn unique(tag: &str) -> Self {
        let r: u64 = rand::random();
        Self(format!(
            "kura-test-wincred:{tag}:{}:{r:016x}",
            std::process::id()
        ))
    }

    fn account(&self) -> &str {
        &self.0
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = wincred::delete(&self.0);
    }
}

#[test]
fn wincred_roundtrip_overwrite_delete_and_tier() {
    assert!(!wincred::is_protected());
    let item = Cleanup::unique("roundtrip");
    let acct = item.account();

    assert_eq!(wincred::get(acct).unwrap(), None);
    // 없는 항목 삭제는 멱등 성공이어야 한다.
    wincred::delete(acct).unwrap();

    // K_cp(32바이트, 0x00 포함 바이너리) 저장 및 조회.
    let k_cp: Vec<u8> = (0u8..32).collect();
    wincred::set(acct, &k_cp).unwrap();
    assert_eq!(
        wincred::get(acct).unwrap(),
        Some(StoredItem {
            bytes: k_cp,
            tier: StoreTier::Legacy,
        })
    );

    // HEAD_V2 크기(130바이트) 및 AnchorV2 유사 JSON 덮어쓰기.
    let head_v2 = vec![0x02u8; 130];
    wincred::set(acct, &head_v2).unwrap();
    assert_eq!(
        wincred::get(acct).unwrap().map(|s| (s.bytes, s.tier)),
        Some((head_v2, StoreTier::Legacy))
    );

    let anchor_like = serde_json::json!({
        "v": 2,
        "owner": "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266",
        "wallet_id": format!("0x{}", "11".repeat(16)),
        "seq": 42,
        "digest": format!("0x{}", "22".repeat(32)),
        "min_wallet_version": 4,
        "checkpoint_key_commit": format!("0x{}", "33".repeat(32)),
        "sig": format!("0x{}1b", "44".repeat(64)),
    })
    .to_string()
    .into_bytes();
    wincred::set(acct, &anchor_like).unwrap();
    assert_eq!(
        wincred::get(acct).unwrap().map(|s| s.bytes),
        Some(anchor_like)
    );

    // 빈 바이트 저장 및 조회도 UB 없이 동작해야 한다.
    wincred::set(acct, b"").unwrap();
    assert_eq!(
        wincred::get(acct).unwrap(),
        Some(StoredItem {
            bytes: Vec::new(),
            tier: StoreTier::Legacy,
        })
    );

    // 삭제 후 조회는 None, 재삭제도 성공.
    wincred::delete(acct).unwrap();
    assert_eq!(wincred::get(acct).unwrap(), None);
    wincred::delete(acct).unwrap();
}

#[test]
fn wincred_rejects_invalid_account_and_oversized_blob() {
    let item = Cleanup::unique("limits");
    let acct = item.account();

    assert!(wincred::set("", b"x").is_err());
    assert!(wincred::get("").is_err());
    assert!(wincred::delete("").is_err());
    assert!(wincred::set("bad\0name", b"x").is_err());
    assert!(wincred::get("bad\0name").is_err());
    assert!(wincred::delete("bad\0name").is_err());

    let max = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;
    let exact = vec![0xABu8; max];
    wincred::set(acct, &exact).unwrap();
    assert_eq!(wincred::get(acct).unwrap().map(|s| s.bytes), Some(exact));

    let too_big = vec![0xCDu8; max + 1];
    assert!(wincred::set(acct, &too_big).is_err());
}

#[test]
fn wincred_persists_across_process_restart() {
    if let (Ok(acct), Ok(payload_hex)) = (std::env::var(CHILD_ACCOUNT), std::env::var(CHILD_HEX)) {
        let payload = hex::decode(payload_hex).expect("유효한 hex 페이로드");
        wincred::set(&acct, &payload).expect("자식 프로세스 Credential 저장");
        return;
    }

    let item = Cleanup::unique("restart");
    let payload: Vec<u8> = [0x00, 0x02, 0xFF, 0x7F]
        .into_iter()
        .cycle()
        .take(192)
        .collect();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "secure_store::windows_tests::wincred_persists_across_process_restart",
            "--nocapture",
        ])
        .env(CHILD_ACCOUNT, item.account())
        .env(CHILD_HEX, hex::encode(&payload))
        .stdin(Stdio::null())
        .status()
        .expect("자식 테스트 프로세스 실행");
    assert!(status.success(), "자식 프로세스 종료 실패: {status}");

    let loaded = wincred::get(item.account())
        .expect("재시작 후 조회 성공")
        .expect("재시작 후 항목이 남아 있어야 한다");
    assert_eq!(loaded.tier, StoreTier::Legacy);
    assert_eq!(loaded.bytes, payload);

    wincred::delete(item.account()).expect("테스트 항목 삭제");
    assert_eq!(wincred::get(item.account()).unwrap(), None);
}
