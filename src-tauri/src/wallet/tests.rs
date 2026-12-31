// 지갑 키 파생·암호화·KDF 업그레이드·계정 관리·파일 저장 실패 경로 단위 테스트.

use super::accounts::{clean_label, LABEL_MAX_CHARS};
use super::crypto::{
    derive_key, encrypt_with, normalize_mnemonic, signer_for_account, signer_from_phrase, KDF_M_V2,
    KDF_M_V3, KDF_P_V2, KDF_P_V3, KDF_T_V2, KDF_T_V3,
};
use super::storage::carry_metadata;
use super::*;
use crate::store::data_dir;
use std::path::PathBuf;

fn upgraded_wallet(w: &EncryptedWallet, phrase: &str, password: &str) -> Option<EncryptedWallet> {
    if w.protection().ok()? != protection::WalletProtection::Legacy {
        return None;
    }
    let new = w
        .prepare_v4(password, &decrypt_protected(w, password).ok()?)
        .ok()?;
    assert_eq!(derive_address(phrase).unwrap(), w.address);
    carry_metadata(new, w, w)
}

const ROOT: &str = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266";
// 표준 BIP-39 테스트 벡터의 0번 계정 주소 파생을 검증한다.
#[test]
fn derive_known_vector() {
    let phrase = "test test test test test test test test test test test junk";
    let addr = derive_address(phrase).expect("파생 성공");
    assert_eq!(addr, "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
}

// 새 12단어 니모닉 생성과 주소 파생 왕복을 검증한다.
#[test]
fn generate_and_derive_roundtrip() {
    let mut rng = rand::thread_rng();
    let mnemonic = Mnemonic::<English>::new_with_count(&mut rng, 12).expect("니모닉 생성");
    let phrase = mnemonic.to_phrase();
    assert_eq!(phrase.split_whitespace().count(), 12);
    let addr = derive_address(&phrase).expect("파생 성공");
    assert!(addr.starts_with("0x") && addr.len() == 42);
}

// 올바른 비밀번호로 암호화·복호화 왕복이 일치한다.
#[test]
fn encrypt_decrypt_roundtrip() {
    let phrase = "test test test test test test test test test test test junk";
    let addr = derive_address(phrase).unwrap();
    let w = encrypt_wallet(phrase, &addr, "비밀번호123").expect("암호화");
    let out = decrypt_wallet(&w, "비밀번호123").expect("복호화");
    assert_eq!(out.as_str(), phrase);
}

// 틀린 비밀번호는 AES-GCM 인증에 실패한다.
#[test]
fn wrong_password_fails() {
    let phrase = "test test test test test test test test test test test junk";
    let addr = derive_address(phrase).unwrap();
    let w = encrypt_wallet(phrase, &addr, "맞는비번").expect("암호화");
    assert!(decrypt_wallet(&w, "틀린비번").is_err());
}

// 복호화한 니모닉이 12단어로 정확히 분리된다.
#[test]
fn reveal_splits_into_twelve_words() {
    let phrase = "test test test test test test test test test test test junk";
    let addr = derive_address(phrase).unwrap();
    let w = encrypt_wallet(phrase, &addr, "pw").unwrap();
    let words: Vec<String> = decrypt_wallet(&w, "pw")
        .unwrap()
        .split_whitespace()
        .map(String::from)
        .collect();
    assert_eq!(words.len(), 12);
    assert_eq!(words[0], "test");
    assert_eq!(words[11], "junk");
}

// 새로 생성한 지갑의 backed_up 기본값은 false 다.
#[test]
fn new_wallet_is_not_backed_up() {
    let w = encrypt_wallet(HARDHAT, ROOT, "pw").unwrap();
    assert!(!w.backed_up);
}

// backed_up·kdf 필드가 없는 구버전 v2 파일이 v2 기본 KDF 로 로드된다.
#[test]
fn legacy_v2_without_backed_up_field_loads() {
    let json =
        r#"{"version":2,"address":"0xabc","salt":"AA==","nonce":"AA==","ciphertext":"AA=="}"#;
    let w: EncryptedWallet = serde_json::from_str(json).expect("파싱 성공");
    assert!(!w.backed_up);
    assert_eq!((w.kdf_m, w.kdf_t, w.kdf_p), (KDF_M_V2, KDF_T_V2, KDF_P_V2));
}

// 새 지갑은 v4 와 강화 KDF 파라미터로 암호화된다.
#[test]
fn new_wallet_uses_strengthened_kdf() {
    let w = encrypt_wallet(HARDHAT, ROOT, "pw").unwrap();
    assert_eq!(w.version, 4);
    assert_eq!((w.kdf_m, w.kdf_t, w.kdf_p), (KDF_M_V3, KDF_T_V3, KDF_P_V3));
}

// kdf 필드가 없는 v2 JSON 이 v2 기본 파라미터로 복호화된다.
#[test]
fn real_v2_file_without_kdf_fields_decrypts() {
    let phrase = "test test test test test test test test test test test junk";
    let v2 = encrypt_with(phrase, "0x0", "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
    let mut json: serde_json::Value = serde_json::to_value(&v2).unwrap();
    let obj = json.as_object_mut().unwrap();
    obj.remove("kdf_m");
    obj.remove("kdf_t");
    obj.remove("kdf_p");
    let w: EncryptedWallet = serde_json::from_value(json).unwrap();
    assert_eq!(decrypt_wallet(&w, "pw").unwrap().as_str(), phrase);
}

// v2→v4 업그레이드는 내용과 backed_up 을 보존하고, 이미 v4 이면 None 을 반환한다.
#[test]
fn upgrade_v2_to_v4_preserves_contents() {
    let phrase = "test test test test test test test test test test test junk";
    let mut v2 = encrypt_with(phrase, ROOT, "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
    v2.backed_up = true;

    let v4 = upgraded_wallet(&v2, phrase, "pw").expect("v2는 업그레이드 대상");
    assert_eq!(v4.version, 4);
    assert_eq!(
        (v4.kdf_m, v4.kdf_t, v4.kdf_p),
        (KDF_M_V3, KDF_T_V3, KDF_P_V3)
    );
    assert_eq!(v4.address, ROOT);
    assert!(v4.backed_up);
    assert_eq!(decrypt_wallet(&v4, "pw").unwrap().as_str(), phrase);

    assert!(upgraded_wallet(&v4, phrase, "pw").is_none());
}

// KDF 업그레이드 중 변경된 최신 메타데이터를 병합하고, 암호문이 다르거나 이미 v4 이면 건너뛴다.
#[test]
fn upgrade_carries_latest_metadata_or_skips() {
    let phrase = "test test test test test test test test test test test junk";
    let v2 = encrypt_with(phrase, ROOT, "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
    let nw = upgraded_wallet(&v2, phrase, "pw").unwrap();

    let mut latest = v2.clone();
    latest.accounts = vec![
        Account {
            index: 0,
            address: ROOT.into(),
            label: String::new(),
        },
        Account {
            index: 1,
            address: "0xB".into(),
            label: String::new(),
        },
    ];
    latest.active = 1;
    latest.backed_up = true;
    let out = carry_metadata(nw.clone(), &v2, &latest).expect("같은 지갑이면 쓴다");
    assert_eq!(out.version, 4);
    assert_eq!(
        (out.accounts.len(), out.active, out.backed_up),
        (2, 1, true)
    );

    let other = encrypt_with(phrase, ROOT, "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
    assert!(
        carry_metadata(nw.clone(), &v2, &other).is_none(),
        "암호문이 다르면 안 쓴다"
    );
    assert!(
        carry_metadata(nw.clone(), &v2, &nw).is_none(),
        "이미 v4 면 안 쓴다"
    );
}

// 복구 문구 정규화가 공백·줄바꿈·대문자를 정리한다.
#[test]
fn normalize_collapses_whitespace_and_lowercases() {
    let out =
        normalize_mnemonic("  TEST   test\ntest\ttest test test test test test test test JUNK ");
    assert_eq!(out.split_whitespace().count(), 12);
    assert_eq!(
        &*out,
        "test test test test test test test test test test test junk"
    );
}

// 비정규 복구 문구 가져오기 시 v4 암호화와 backed_up=true 가 적용된다.
#[test]
fn import_builds_backed_up_v4_from_messy_phrase() {
    let w = build_imported_wallet(
        "  TEST test\ntest test test test test test test test test junk ",
        "pw",
    )
    .expect("정상 문구");
    assert_eq!(w.version, 4);
    assert_eq!((w.kdf_m, w.kdf_t, w.kdf_p), (KDF_M_V3, KDF_T_V3, KDF_P_V3));
    assert!(w.backed_up);
    assert_eq!(w.address, "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
    assert_eq!(
        decrypt_wallet(&w, "pw").unwrap().as_str(),
        "test test test test test test test test test test test junk"
    );
}

// 체크섬이 틀린 복구 문구는 거부한다.
#[test]
fn import_rejects_bad_checksum() {
    let bad = "abandon abandon abandon abandon abandon abandon \
               abandon abandon abandon abandon abandon abandon";
    assert!(build_imported_wallet(bad, "pw").is_err());
}

// 체크섬이 유효한 표준 0-엔트로피 벡터를 허용한다.
#[test]
fn import_accepts_valid_all_zero_vector() {
    let ok = "abandon abandon abandon abandon abandon abandon \
              abandon abandon abandon abandon abandon about";
    let w = build_imported_wallet(ok, "pw").expect("유효한 표준 벡터");
    assert_eq!(w.address, "0x9858EfFD232B4033E47d90003D41EC34EcaEda94");
}

// 허용되지 않은 단어 수의 복구 문구는 거부한다.
#[test]
fn import_rejects_wrong_word_count() {
    assert!(build_imported_wallet("test test test", "pw").is_err());
    assert!(build_imported_wallet("", "pw").is_err());
}

// 표준 BIP-44 인덱스(0·1·2)별 주소 파생 순서를 검증한다.
#[test]
fn derive_hardhat_accounts_by_index() {
    let phrase = "test test test test test test test test test test test junk";
    let a1 = signer_for_account(phrase, 1).unwrap().address().to_string();
    let a2 = signer_for_account(phrase, 2).unwrap().address().to_string();
    assert_eq!(a1, "0x70997970C51812dc3A010C7d01b50e0d17dc79C8");
    assert_eq!(a2, "0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC");
    assert_eq!(
        signer_for_account(phrase, 0).unwrap().address(),
        signer_from_phrase(phrase).unwrap().address()
    );
}

// accounts·active 필드가 없는 구버전 파일이 계정 0 하나로 정규화된다.
#[test]
fn legacy_file_normalizes_to_single_account() {
    let json =
        r#"{"version":3,"address":"0xAbc","salt":"AA==","nonce":"AA==","ciphertext":"AA=="}"#;
    let w: EncryptedWallet = serde_json::from_str(json).unwrap();
    assert_eq!(
        w.accounts(),
        vec![Account {
            index: 0,
            address: "0xAbc".into(),
            label: String::new()
        }]
    );
    assert_eq!(w.active_account().index, 0);
    assert_eq!(w.active_account().address, "0xAbc");
}

// 계정 목록 정렬, 계정 0 주소 정본 우선, 존재하지 않는 active 의 계정 0 폴백을 검증한다.
#[test]
fn accounts_sorted_zero_from_address_and_active_fallback() {
    let json = r#"{"version":3,"address":"0xZero","salt":"AA==","nonce":"AA==","ciphertext":"AA==",
        "accounts":[{"index":2,"address":"0xTwo","label":"AI"},{"index":0,"address":"0xStale","label":"나"},{"index":1,"address":"0xOne"}],
        "active":2}"#;
    let w: EncryptedWallet = serde_json::from_str(json).unwrap();
    let list = w.accounts();
    assert_eq!(
        list.iter().map(|a| a.index).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(list[0].address, "0xZero");
    assert_eq!(list[0].label, "나");
    assert_eq!(list[1].label, "");
    assert_eq!(w.active_account().address, "0xTwo");

    let mut w2 = w;
    w2.active = 9;
    assert_eq!(w2.active_account().index, 0);
}

// 작업 내 고정 계정이 파일 설정보다 우선하며 중첩 시 안쪽 값이 적용된다.
#[tokio::test]
async fn pinned_account_overrides_file() {
    let got = with_pinned_account(5, async { active_account_index() }).await;
    assert_eq!(got, 5);
    let inner =
        with_pinned_account(5, with_pinned_account(6, async { active_account_index() })).await;
    assert_eq!(inner, 6);
}

// 라벨 정리 시 공백·제어 문자 제거 및 최대 길이 제한을 검증한다.
#[test]
fn clean_label_trims_and_caps() {
    assert_eq!(
        clean_label(
            "  AI 전용
 "
        ),
        "AI 전용"
    );
    assert_eq!(clean_label(""), "");
    let long = "가".repeat(40);
    assert_eq!(clean_label(&long).chars().count(), LABEL_MAX_CHARS);
}

// v2→v4 업그레이드가 계정 목록과 활성 계정을 보존한다.
#[test]
fn upgrade_preserves_accounts() {
    let phrase = "test test test test test test test test test test test junk";
    let mut v2 = encrypt_with(phrase, ROOT, "pw", 2, KDF_M_V2, KDF_T_V2, KDF_P_V2).unwrap();
    v2.accounts = vec![Account {
        index: 1,
        address: "0xOne".into(),
        label: "둘째".into(),
    }];
    v2.active = 1;
    let v4 = upgraded_wallet(&v2, phrase, "pw").unwrap();
    assert_eq!(v4.accounts, v2.accounts);
    assert_eq!(v4.active_account().address, "0xOne");
}

// 임시 HOME 에서 계정 추가·전환·요청 대조·계정별 내역·정산 교차 반영·대기 중 전환 차단을 통합 검증한다.
// 프로세스 전역 HOME 을 변경하므로 `--test-threads=1` 로 단독 실행한다.
#[tokio::test]
#[ignore = "HOME 을 바꾼다 — 혼자 돌릴 것 (--test-threads=1)"]
async fn account_flow_in_temp_home() {
    let home = std::env::var("KURA_HARNESS_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::temp_dir().join(format!("kura-accounts-{}", std::process::id()))
        });
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    std::env::set_var("HOME", &home);
    std::env::set_var("KURA_TEST_HOME", &home);
    assert_eq!(data_dir().unwrap(), home.join(".kura"));

    // 가져오기 -> 계정 0 활성.
    let phrase = "test test test test test test test test test test test junk";
    import_wallet("pw".into(), phrase.into()).unwrap();
    let st = get_wallet_status().unwrap();
    assert_eq!(st.accounts.len(), 1);
    assert_eq!(st.active, 0);
    assert_eq!(
        st.address.as_deref(),
        Some("0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266")
    );

    // 틀린 비밀번호로는 계정 추가 거부.
    assert!(add_account("wrong".into()).is_err());

    // 계정 추가 -> 인덱스 1, 2 파생 및 활성 전환.
    let st = add_account("pw".into()).unwrap();
    assert_eq!(st.active, 1);
    assert_eq!(
        st.address.as_deref(),
        Some("0x70997970C51812dc3A010C7d01b50e0d17dc79C8")
    );
    let st = add_account("pw".into()).unwrap();
    assert_eq!(st.active, 2);
    assert_eq!(st.accounts.len(), 3);
    assert_eq!(active_account_index(), 2);

    // 라벨 변경 및 미존재 계정 거부.
    let st = rename_account(1, "  AI 전용 \n".into()).unwrap();
    assert_eq!(st.accounts[1].label, "AI 전용");
    assert!(rename_account(9, "x".into()).is_err());

    // 계정 전환 및 미존재 계정 거부.
    assert!(switch_account(7).is_err());
    let st = switch_account(0).unwrap();
    assert_eq!(st.active, 0);
    assert_eq!(active_account().unwrap().index, 0);

    // 활성 계정 서명자와 고정 계정 서명자 검증.
    assert_eq!(
        unlock_signer("pw").unwrap().1.address().to_string(),
        "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"
    );
    let pinned = with_pinned_account(1, async {
        unlock_signer("pw").unwrap().1.address().to_string()
    })
    .await;
    assert_eq!(pinned, "0x70997970C51812dc3A010C7d01b50e0d17dc79C8");

    // 요청 각인 계정 대조 및 미각인(계정 0) 요청 처리.
    let mut req = crate::ipc::PaymentRequest {
        id: "1".into(),
        token: "USDC".into(),
        to: "0x0".into(),
        amount: "1".into(),
        memo: String::new(),
        created: crate::store::now_secs(),
        kind: "transfer".into(),
        resource: String::new(),
        chain_id: 0,
        account: 1,
        from: "0x70997970C51812dc3A010C7d01b50e0d17dc79C8".into(),
        agent: None,
        lease: false,
        result_protocol: 0,
        taint: Default::default(),
        project: String::new(),
        agent_sig: None,
        headless_auto_only: false,
    };
    assert!(crate::ipc::ensure_request_account(&req).is_err());
    switch_account(1).unwrap();
    assert!(crate::ipc::ensure_request_account(&req).is_ok());
    req.account = 2;
    assert!(crate::ipc::ensure_request_account(&req).is_err());
    req.account = 1;
    req.from = String::new();
    switch_account(0).unwrap();
    assert!(crate::ipc::ensure_request_account(&req).is_ok());
    assert_eq!(crate::ipc::request_account_index(&req), 0);
    switch_account(2).unwrap();
    assert!(crate::ipc::ensure_request_account(&req).is_err());
    switch_account(0).unwrap();

    // 계정별 내역 파일 분리.
    with_pinned_account(1, async {
        crate::history::log_attempt("USDC", "0xto", "1", "signed", "0xnonce1");
    })
    .await;
    crate::history::log_attempt("USDC", "0xto", "2", "sent", "0xhash0");
    let dir = home.join(".kura");
    assert!(dir.join("history-a1.json").exists());
    assert!(dir.join("history.json").exists());
    assert_eq!(crate::history::get_history(None).unwrap().len(), 1);
    let seen = with_pinned_account(1, async {
        crate::history::get_history(None).unwrap().len()
    })
    .await;
    assert_eq!(seen, 1);

    // 비활성 계정 서명 건에 대한 x402 정산 교차 반영.
    fs::write(
        dir.join("x402_settlements.json"),
        r#"[{"nonce":"0xnonce1","tx":"0xsettle","success":true}]"#,
    )
    .unwrap();
    assert_eq!(crate::history::apply_inbox(), 1);
    let a1 = fs::read_to_string(dir.join("history-a1.json")).unwrap();
    assert!(
        a1.contains("\"settled\"") && a1.contains("0xsettle"),
        "{a1}"
    );
    assert!(!dir.join("x402_settlements.json").exists());

    // 승인 대기 중 계정 전환 차단 및 각인 계정 복귀 허용.
    switch_account(1).unwrap();
    req.from = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266".into();
    req.account = 0;
    fs::write(
        dir.join("payment_request.json"),
        serde_json::to_string(&req).unwrap(),
    )
    .unwrap();
    assert!(switch_account(2).is_err());
    assert!(add_account("pw".into()).is_err());
    assert!(switch_account(0).is_ok());
    assert!(crate::ipc::ensure_request_account(&req).is_ok());
    assert!(switch_account(1).is_err());
    fs::remove_file(dir.join("payment_request.json")).unwrap();
    assert!(switch_account(1).is_ok());

    // 저장된 wallet.enc 의 평문 메타데이터 및 니모닉 비노출 확인.
    let raw = fs::read_to_string(dir.join("wallet.enc")).unwrap();
    assert!(raw.contains("\"active\": 1"), "{raw}");
    assert!(raw.contains("0x3C44CdDdB6a900fa2b585dd299e03d12FA4293BC"));
    assert!(!raw.contains("junk"));

    if std::env::var("KURA_HARNESS_HOME").is_err() {
        let _ = fs::remove_dir_all(&home);
    }
}

// --- wallet.enc 저장 실패 경로 ---

const HARDHAT: &str = "test test test test test test test test test test test junk";

fn enc_bytes() -> Vec<u8> {
    fs::read(enc_path().unwrap()).unwrap()
}

// 재작성 실패(NotWritten) 시 기존 파일을 유지하고, 디렉터리 동기화 실패(NotDurable)는 성공 처리한다.
#[test]
fn wallet_enc_rewrite_failures() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _d = crate::store::test_dir::use_temp("wallet-rewrite");
    import_wallet("pw".into(), HARDHAT.into()).unwrap();
    let before = enc_bytes();

    crate::store::fault::next(crate::store::fault::Fail::NotWritten);
    assert!(rename_account(0, "새 이름".into()).is_err());
    assert_eq!(enc_bytes(), before, "못 썼으면 옛 지갑 그대로");

    crate::store::fault::next(crate::store::fault::Fail::NotDurable);
    let st = rename_account(0, "새 이름".into()).expect("동기화만 실패 → 성공");
    assert_eq!(st.accounts[0].label, "새 이름");
    assert_eq!(
        read_encrypted().unwrap().accounts()[0].label,
        "새 이름",
        "제자리에 갔다"
    );
    assert_eq!(
        decrypt_wallet(&read_encrypted().unwrap(), "pw")
            .unwrap()
            .as_str(),
        HARDHAT
    );
}

// 새 지갑 생성은 기존 wallet.enc 를 덮어쓰지 않는다.
#[test]
fn new_wallet_never_overwrites_wallet_enc() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _d = crate::store::test_dir::use_temp("wallet-create");
    crate::store::fault::next(crate::store::fault::Fail::NotDurable);
    import_wallet("pw".into(), HARDHAT.into()).expect("동기화만 실패 → 성공");
    let first = enc_bytes();

    assert!(create_wallet("other".into()).is_err(), "이미 지갑이 있다");
    assert!(import_wallet("other".into(), HARDHAT.into()).is_err());
    let other = build_imported_wallet(HARDHAT, "other").unwrap();
    let e = create_encrypted(&other).expect_err("확인 뒤 끼어든 경우 — 파일 단계에서 막힌다");
    assert!(
        e.contains("이미 파일") || e.contains("already exists"),
        "{e}"
    );
    assert_eq!(enc_bytes(), first, "첫 지갑 그대로");
    assert!(decrypt_wallet(&read_encrypted().unwrap(), "pw").is_ok());
}

// 평문 마이그레이션은 암호화본의 디스크 동기화와 복호화 검증이 완료된 뒤에만 원본을 삭제한다.
#[test]
fn migrate_keeps_plaintext_unless_encrypted_copy_is_durable() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let legacy = format!(
        r#"{{"mnemonic":"{HARDHAT}","address":"0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"}}"#
    );
    for (fail, enc_left) in [
        (crate::store::fault::Fail::NotWritten, false),
        (crate::store::fault::Fail::NotDurable, true),
    ] {
        let _d = crate::store::test_dir::use_temp("wallet-migrate");
        fs::write(legacy_path().unwrap(), &legacy).unwrap();
        crate::store::fault::next(fail);
        assert!(migrate_wallet("pw".into()).is_err(), "{fail:?}");
        assert!(
            legacy_path().unwrap().exists(),
            "{fail:?}: 평문 원본을 남긴다"
        );
        assert_eq!(enc_path().unwrap().exists(), enc_left, "{fail:?}");
    }
    let _d = crate::store::test_dir::use_temp("wallet-migrate");
    fs::write(legacy_path().unwrap(), &legacy).unwrap();
    let info = migrate_wallet("pw".into()).unwrap();
    assert_eq!(info.address, "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
    assert!(!legacy_path().unwrap().exists(), "확인 뒤에만 지운다");
    assert_eq!(
        decrypt_wallet(&read_encrypted().unwrap(), "pw")
            .unwrap()
            .as_str(),
        HARDHAT
    );
}

// 같은 입력이라도 솔트·논스가 매번 달라 암호문이 달라진다.
#[test]
fn ciphertext_is_randomized() {
    let phrase = "test test test test test test test test test test test junk";
    let a = encrypt_wallet(phrase, ROOT, "pw").unwrap();
    let b = encrypt_wallet(phrase, ROOT, "pw").unwrap();
    assert_ne!(a.ciphertext, b.ciphertext);
    assert_ne!(a.salt, b.salt);
}

// 상한을 초과하는 KDF 파라미터는 메모리 할당 전에 거부한다.
#[test]
fn absurd_kdf_cost_is_refused_before_allocating() {
    assert!(derive_key("pw", &[0u8; 16], u32::MAX, 3, 1).is_err());
    assert!(derive_key("pw", &[0u8; 16], KDF_M_V3, u32::MAX, 1).is_err());
    assert!(derive_key("pw", &[0u8; 16], KDF_M_V3, 3, 64).is_err());
    assert!(derive_key("pw", &[0u8; 16], KDF_M_V2, KDF_T_V2, KDF_P_V2).is_ok());
}

pub(crate) fn fixture_wallet() -> EncryptedWallet {
    let address = derive_address(HARDHAT).unwrap();
    let w = encrypt_with(HARDHAT, &address, "pw", 4, 32, 1, 1).unwrap();
    write_encrypted(&w).unwrap();
    let _guard = crate::seal::write_guard();
    crate::seal::bootstrap(&w, HARDHAT).unwrap();
    w
}

pub(crate) fn fixture_legacy_wallet() -> EncryptedWallet {
    let address = derive_address(HARDHAT).unwrap();
    let w = encrypt_with(HARDHAT, &address, "pw", 3, 32, 1, 1).unwrap();
    write_encrypted(&w).unwrap();
    w
}

#[tokio::test]
async fn committed_wallet_survives_settings_write_failure() {
    use crate::{session, settings, store};
    use serde_json::json;

    let _serial = crate::finance::TEST_GATE.lock().await;
    for command in ["create", "import", "migrate"] {
        let dir = store::test_dir::use_temp(command);
        let stale = settings::Settings {
            wallet_owner: (command != "migrate")
                .then(|| "0x1111111111111111111111111111111111111111".into()),
            auto_approve_usdc: "2".into(),
            auto_trusted_only: false,
            ..Default::default()
        };
        settings::save_settings(&stale).unwrap();
        let path = dir.0.join("settings.json");
        let before = fs::read(&path).unwrap();
        if command == "migrate" {
            let legacy = json!({"mnemonic": HARDHAT, "address": derive_address(HARDHAT).unwrap()});
            store::write_json(legacy_path().unwrap(), &legacy).unwrap();
        }

        store::fault::fail_next_atomic();
        let result = match command {
            "create" => create_wallet("pw".into()),
            "import" => import_wallet("pw".into(), HARDHAT.into()),
            "migrate" => migrate_wallet("pw".into()),
            _ => unreachable!(),
        };
        assert!(!legacy_path().unwrap().exists());
        let (owner, _) = unlock_signer("pw").unwrap();
        let address = result.unwrap().address;
        assert_eq!(owner, policy::WalletOwner::parse(&address).unwrap());
        assert_eq!(
            crate::seal::commands::seal_check().state,
            crate::seal::diff::SealState::WriteFailed
        );
        assert_eq!(fs::read(path).unwrap(), before);
        let saved = settings::read_settings();
        assert!(!saved.wallet_owner_matches(&owner));
        assert_eq!(saved.limits_for(saved.chain_id).auto_approve_usdc, "2");
        assert!(!saved.auto_trusted_only);
        let form = settings::get_settings();
        assert_eq!(form.auto_approve_usdc, "0");
        assert!(form.auto_trusted_only);
        assert!(form
            .limits_by_chain
            .values()
            .all(|l| l.auto_approve_usdc == "0"));

        let req = json!({
            "id":"1234", "token":"USDC", "amount":"1", "kind":"x402", "memo":"",
            "to":"0x2222222222222222222222222222222222222222", "from":address,
            "created":store::now_secs(), "chain_id":saved.chain_id
        });
        store::write_json(dir.0.join("payment_request.json"), &req).unwrap();
        assert_eq!(
            session::auto_approve_payment("1234".into())
                .await
                .err()
                .as_deref(),
            Some(crate::seal::gate::BLOCKED)
        );
        assert!(policy::read_attempt_at(&dir.0, "1234").unwrap().is_none());
        assert!(!dir.0.join("payment_result.json").exists());
    }
}

#[test]
fn same_seed_reimport_blocks_autopay_until_reset_is_saved() {
    use crate::{settings, store};

    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = store::test_dir::use_temp("same-seed");
    let owner = policy::WalletOwner::parse(&derive_address(HARDHAT).unwrap()).unwrap();
    let stale = settings::Settings {
        wallet_owner: Some(owner.to_string()),
        auto_approve_usdc: "5".into(),
        auto_trusted_only: false,
        ..Default::default()
    };
    settings::save_settings(&stale).unwrap();
    assert!(settings::read_settings().wallet_owner_matches(&owner));

    store::fault::fail_next_atomic();
    let info = import_wallet("pw".into(), HARDHAT.into()).unwrap();
    assert_eq!(policy::WalletOwner::parse(&info.address).unwrap(), owner);
    let saved = settings::read_settings();
    assert_eq!(saved.auto_approve_usdc, "5");
    assert!(!saved.auto_trusted_only);
    assert!(!saved.wallet_owner_matches(&owner));
    let form = settings::get_settings();
    assert_eq!(form.auto_approve_usdc, "0");
    assert!(form.auto_trusted_only);
    assert!(form
        .limits_by_chain
        .values()
        .all(|l| l.auto_approve_usdc == "0"));

    assert!(settings::set_auto_check_update(true).is_err());
    assert!(!settings::read_settings().wallet_owner_matches(&owner));
    let edit = settings::SettingsEdit {
        form,
        changed: vec![],
        base_chain_id: saved.chain_id,
    };
    assert_eq!(
        settings::save_settings_edit(edit, Some("pw".into())).unwrap_err(),
        "SEAL_BLOCKED"
    );
    let check = crate::seal::commands::seal_check();
    crate::seal::commands::seal_reset("pw".into(), check.digest.unwrap()).unwrap();
    let reset = settings::read_settings();
    assert!(reset.wallet_owner_matches(&owner));
    assert_eq!(reset.auto_approve_usdc, "0");
    assert!(reset.auto_trusted_only);

    settings::save_settings(&stale).unwrap();
    store::fault::fail_next_atomic();
    assert!(settings::bind_wallet_owner_and_reset_auto(&owner).is_err());
    assert!(settings::set_auto_check_update(true).is_err());
    let check = crate::seal::commands::seal_check();
    crate::seal::commands::seal_reset("pw".into(), check.digest.unwrap()).unwrap();
    settings::set_auto_check_update(true).unwrap();
    let managed = settings::read_settings();
    assert!(managed.wallet_owner_matches(&owner));
    assert!(managed.auto_check_update);
    assert_eq!(managed.auto_approve_usdc, "0");
    assert!(managed.auto_trusted_only);
}

#[test]
fn seal_aes_v4_golden_and_downgrade() {
    let mut w:EncryptedWallet=serde_json::from_value(serde_json::json!({
        "version":4,"address":format!("  {ROOT} "),
        "wallet_id":"0x000102030405060708090a0b0c0d0e0f",
        "kdf_m":65536,"kdf_t":3,"kdf_p":1,
        "salt":"EBESExQVFhcYGRobHB0eHw==","nonce":"ICEiIyQlJicoKSor",
        "ciphertext":"LjuFBaCaWKdc3ChQd2Y8cUASM0g/rrT5xyA+8mKJyX8ovgS4BKiYpGjduOmEkuqM21/9LJDeoKCETA9VpJUk5GprotSK9/zPM1py"
    })).unwrap();
    let password = "Kura-Vector-01";
    let aad = w.protection().unwrap().aad(&w.address).unwrap();
    assert_eq!(aad.len(), 65);
    assert_eq!(
        alloy::primitives::keccak256(aad).to_string(),
        "0x5a56f923f604da10dcf5881f8e748491e44de2dd75c1bdb86e1275d22cbe0d32"
    );
    assert_eq!(decrypt_wallet(&w, password).unwrap().as_str(), HARDHAT);
    w.address = "0x1111111111111111111111111111111111111111".into();
    assert!(decrypt_wallet(&w, password).is_err());
    w.address = ROOT.into();
    w.wallet_id = Some("0x100102030405060708090a0b0c0d0e0f".into());
    assert!(decrypt_wallet(&w, password).is_err());
    w.version = 3;
    assert!(decrypt_wallet(&w, password).is_err());
    w.wallet_id = None;
    assert!(decrypt_wallet(&w, password).is_err());
    w.version = 4;
    assert!(decrypt_wallet(&w, password).is_err());
}

#[test]
fn seal_legacy_initialize_reviews_rights_and_uses_root_while_account_one_is_active() {
    use crate::seal::{
        commands::{seal_check, seal_initialize},
        diff::SealState,
    };
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("wallet-seal-init");
    let mut w = encrypt_with(HARDHAT, ROOT, "pw", 3, 32, 1, 1).unwrap();
    w.active = 1;
    w.accounts.push(Account {
        index: 1,
        address: signer_for_account(HARDHAT, 1)
            .unwrap()
            .address()
            .to_string(),
        label: "account".into(),
    });
    write_encrypted(&w).unwrap();
    let s = crate::settings::Settings {
        auto_approve_usdc: "1".into(),
        ..Default::default()
    };
    crate::settings::save_settings(&s).unwrap();
    fs::write(dir.0.join("trusted.json"), r#"["legacy"]"#).unwrap();
    let check = seal_check();
    assert_eq!(check.state, SealState::Uninitialized);
    assert!(check.can_accept && check.blocked);
    assert!(check
        .items
        .iter()
        .any(|item| item.field == "auto_approve_usdc" && item.after.as_deref() == Some("1")));
    let check = seal_initialize("pw".into(), check.digest.unwrap()).unwrap();
    assert_eq!(check.state, SealState::Ok);
    assert!(dir.0.join("trusted.legacy.json").exists());
    let after = read_encrypted().unwrap();
    assert_eq!(after.active, 1);
    assert_eq!(after.accounts, w.accounts);
    let keys = storage::unlock_verified("pw").unwrap();
    assert_eq!(keys.seal.address().to_string(), ROOT);
    assert_ne!(keys.seal.address(), keys.payment.address());
    let pinned = crate::seal::gate::VerifiedPolicy::verify(&keys).unwrap();
    assert_eq!(pinned.limits.auto_approve_usdc, "1");
    assert!(pinned.trusted.is_empty());
}

#[test]
fn seal_strict_upgrade_carries_latest_metadata_and_propagates_durability_errors() {
    use crate::store::fault;
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = crate::store::test_dir::use_temp("wallet-seal-strict");
    let old = encrypt_with(HARDHAT, ROOT, "pw", 2, 32, 1, 1).unwrap();
    let prepared = encrypt_with(HARDHAT, ROOT, "pw", 4, 32, 1, 1).unwrap();
    let mut latest = old.clone();
    latest.backed_up = true;
    latest.active = 1;
    latest.accounts = vec![Account {
        index: 1,
        address: signer_for_account(HARDHAT, 1)
            .unwrap()
            .address()
            .to_string(),
        label: "new".into(),
    }];
    for failure in [
        fault::Fail::NotWritten,
        fault::Fail::NotDurable,
        fault::Fail::None,
    ] {
        write_encrypted(&latest).unwrap();
        fault::next(failure);
        let result = upgrade_to_v4_strict(&old, prepared.clone(), HARDHAT);
        assert_eq!(result.is_ok(), failure == fault::Fail::None);
        let back = read_encrypted().unwrap();
        assert_eq!(back.accounts, latest.accounts);
        assert_eq!(back.active, latest.active);
        assert!(back.backed_up);
        assert_eq!(
            back.version,
            if failure == fault::Fail::NotWritten {
                2
            } else {
                4
            }
        );
    }
    assert!(upgrade_to_v4_strict(&old, prepared, HARDHAT).is_err());
}

#[test]
fn seal_rejects_invalid_wallet_versions_ids_and_unauthenticated_v4() {
    let mut w = encrypt_with(HARDHAT, ROOT, "pw", 3, 32, 1, 1).unwrap();
    let id = "0x000102030405060708090a0b0c0d0e0f";
    for v in [1, 2, 3, 4, 5] {
        w.version = v;
        w.wallet_id = Some(id.into());
        assert!(decrypt_wallet(&w, "pw").is_err());
    }
    w.version = 4;
    for bad in [
        "0x",
        "000102030405060708090a0b0c0d0e0f",
        "0x000102030405060708090a0b0c0d0e0F",
        "0x00000000000000000000000000000000",
    ] {
        w.wallet_id = Some(bad.into());
        assert!(w.protection().is_err());
    }
    let raw = serde_json::to_string(&w).unwrap();
    for extra in [r#""wallet_id":null,"#, r#""wallet_id":"x","#] {
        assert!(serde_json::from_str::<EncryptedWallet>(&raw.replacen(
            '{',
            &format!("{{{extra}"),
            1
        ))
        .is_err());
    }
}

#[test]
fn first_unlock_upgrades_legacy_before_activating_only_empty_policies() {
    use crate::{
        seal::{commands::*, diff::SealState},
        session, settings, store,
    };
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    for (version, rights) in [(2, "none"), (3, "limit"), (3, "trusted"), (3, "unassigned")] {
        let dir = store::test_dir::use_temp("legacy-session");
        let w = encrypt_with(HARDHAT, ROOT, "pw", version, 32, 1, 1).unwrap();
        write_encrypted(&w).unwrap();
        let mut s = settings::Settings {
            wallet_owner: Some(ROOT.into()),
            ..Default::default()
        }
        .hydrated();
        if rights == "limit" {
            s.limits_by_chain
                .get_mut("84532")
                .unwrap()
                .auto_approve_usdc = "2".into();
        }
        if rights == "unassigned" {
            fs::write(
                dir.0.join("trusted.json"),
                r#"["0x1234567890123456789012345678901234567890"]"#,
            )
            .unwrap();
        }
        if rights == "trusted" {
            crate::trusted::trust_addr_for_owner(
                84532,
                &identity::current_root_owner().unwrap(),
                "0x1234567890123456789012345678901234567890",
            )
            .unwrap();
        }
        settings::save_settings(&s).unwrap();
        assert_eq!(seal_check().state, SealState::Uninitialized);
        let result = session::unlock_for_test();
        assert_eq!(read_encrypted().unwrap().version, 4);
        let status = serde_json::to_value(session::session_status()).unwrap();
        if rights == "none" {
            result.unwrap();
            assert_eq!(seal_check().state, SealState::Ok);
            assert_eq!(status["unlocked"], true);
        } else {
            assert_eq!(result.unwrap_err(), "SEAL_BLOCKED");
            assert_eq!(status["unlocked"], false);
            assert_eq!(status["auto_limit"], "0");
            assert!(!dir.0.join("seal.json").exists());
            let check = seal_check();
            assert_eq!(check.state, SealState::Uninitialized);
            assert!(check.can_accept);
            let accepted = seal_initialize("pw".into(), check.digest.unwrap()).unwrap();
            assert_eq!(accepted.state, SealState::Ok);
        }
        session::clear();
    }
}

#[test]
fn authenticated_accounts_repair_tampering_without_signing_foreign_addresses() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = crate::store::test_dir::use_temp("wallet-auth");
    let root = fixture_wallet();
    assert!(root.accounts_sig.is_some());
    let status = add_account("pw".into()).unwrap();
    assert!(status.accounts_verified);
    let genuine = status.address.unwrap();
    let mut wallet = read_encrypted().unwrap();
    let sig = wallet.accounts_sig.clone().unwrap();
    assert_eq!(sig.len(), 132);
    assert_eq!(sig, sig.to_ascii_lowercase());
    rename_account(1, "Savings".into()).unwrap();
    switch_account(0).unwrap();
    assert_eq!(read_encrypted().unwrap().accounts_sig.as_ref(), Some(&sig));
    wallet.accounts[1].address = "0x1111111111111111111111111111111111111111".into();
    write_encrypted(&wallet).unwrap();
    assert!(!get_wallet_status().unwrap().accounts_verified);
    assert!(verify_wallet_accounts("wrong".into()).is_err());
    let fixed = verify_wallet_accounts("pw".into()).unwrap();
    assert_eq!(fixed.address.as_ref(), Some(&genuine));
    assert!(fixed.accounts_verified);
    wallet.accounts_sig = None;
    write_encrypted(&wallet).unwrap();
    assert!(!get_wallet_status().unwrap().accounts_verified);
    let added = add_account("pw".into()).unwrap();
    assert!(added.accounts_verified);
    assert_eq!(added.accounts[1].address, genuine);
}

#[test]
fn migration_resumes_only_when_both_mnemonics_match_and_preserves_existing_seal() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("wallet-resume");
    fixture_wallet();
    let path = legacy_path().unwrap();
    let seal = || fs::read(dir.0.join("seal.json")).unwrap();
    let before = seal();
    let legacy = |phrase: &str| {
        fs::write(
            &path,
            serde_json::json!({"mnemonic":phrase, "address":derive_address(phrase).unwrap()})
                .to_string(),
        )
        .unwrap();
        assert!(get_wallet_status().unwrap().migration_pending);
    };
    legacy("abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about");
    assert!(migrate_wallet("pw".into()).is_err());
    assert!(path.exists());
    legacy(HARDHAT);
    assert!(migrate_wallet("other".into()).is_err());
    assert!(path.exists());
    migrate_wallet("pw".into()).unwrap();
    assert!(!path.exists());
    assert!(!get_wallet_status().unwrap().migration_pending);
    assert_eq!(seal(), before);
}

#[test]
fn wallet_status_clears_accounts_verified_when_seal_is_blocked_or_mismatched() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("wallet-seal-status");
    fixture_wallet();
    assert!(get_wallet_status().unwrap().accounts_verified);

    // 다른 시드의 v4 지갑과 자체 accounts_sig로 교체해도 기존 봉인과 어긋나면 미검증으로 본다.
    let attacker_phrase =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    let attacker_addr = derive_address(attacker_phrase).unwrap();
    let attacker_wallet = encrypt_wallet(attacker_phrase, &attacker_addr, "pw").unwrap();
    write_encrypted(&attacker_wallet).unwrap();
    assert!(!get_wallet_status().unwrap().accounts_verified);
    assert!(crate::seal::commands::seal_check().blocked);
    assert!(crate::finance::FINANCE_GATE.seal_blocked());

    // 봉인 파일이 삭제된 상태에서도 accounts_verified는 false여야 한다.
    crate::finance::FINANCE_GATE.set_seal_blocked(false);
    fs::remove_file(dir.0.join("seal.json")).unwrap();
    assert!(!get_wallet_status().unwrap().accounts_verified);
}

#[test]
fn verify_wallet_accounts_normalizes_invalid_active_and_repairs_from_account_zero() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let _dir = crate::store::test_dir::use_temp("wallet-active-repair");
    fixture_wallet();
    let added = add_account("pw".into()).unwrap();
    let genuine_secondary = added.address.unwrap();
    switch_account(0).unwrap();

    // 0번 계정이 활성인 상태에서 보조 계정이 변조돼도 verify_wallet_accounts로 복구할 수 있다.
    let mut w = read_encrypted().unwrap();
    assert_eq!(w.active, 0);
    w.accounts[1].address = "0x1111111111111111111111111111111111111111".into();
    write_encrypted(&w).unwrap();
    let status = get_wallet_status().unwrap();
    assert_eq!(status.active, 0);
    assert!(!status.accounts_verified);
    let repaired = verify_wallet_accounts("pw".into()).unwrap();
    assert_eq!(repaired.active, 0);
    assert!(repaired.accounts_verified);
    assert_eq!(repaired.accounts[1].address, genuine_secondary);

    // 존재하지 않는 active 인덱스도 미검증으로 감지하고 0으로 정규화·저장한다.
    let mut bad_active = read_encrypted().unwrap();
    bad_active.active = 99;
    write_encrypted(&bad_active).unwrap();
    assert!(!get_wallet_status().unwrap().accounts_verified);
    let fixed = verify_wallet_accounts("pw".into()).unwrap();
    assert_eq!(fixed.active, 0);
    assert!(fixed.accounts_verified);
    assert_eq!(read_encrypted().unwrap().active, 0);
}

#[cfg(unix)]
#[test]
fn broken_wallet_symlink_is_treated_as_present_not_none() {
    use std::os::unix::fs::symlink;

    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let dir = crate::store::test_dir::use_temp("wallet-dangling");
    let enc = dir.0.join("wallet.enc");
    symlink(dir.0.join("missing.enc"), &enc).unwrap();
    assert!(get_wallet_status().is_err());
    assert!(create_wallet("pw".into()).is_err());
    assert!(import_wallet("pw".into(), HARDHAT.into()).is_err());
    fs::remove_file(&enc).unwrap();

    let legacy = dir.0.join("wallet.json");
    symlink(dir.0.join("missing.json"), &legacy).unwrap();
    assert!(get_wallet_status().is_err());
}
