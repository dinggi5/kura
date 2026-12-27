// 설정 읽기·복구·병합·유효성 검증 단위 테스트.

use super::commands::{merge_edit, preserve_managed};
use super::validate::{
    preserved_legacy_auto_for, preserved_legacy_auto_unchanged, preserved_unknown_for,
    validate_chain_limits, validate_for_save,
};
use std::collections::BTreeSet;
use super::storage::{settings_for_read, settings_for_update};
use super::*;
use crate::policy::SettingsFile;

// 변경된 필드만 반영하고 미수정 필드와 알 수 없는 키를 안전하게 처리한다.
#[test]
fn edit_merge_keeps_untouched_fields() {
    let cur = Settings {
        auto_approve_usdc: "0".into(),
        ..Default::default()
    };
    let form = Settings {
        auto_approve_usdc: "3".into(),
        daily_usdc: "7".into(),
        ..Default::default()
    };
    let out = merge_edit(&cur, &form, &["daily_usdc".into()], cur.chain_id).unwrap();
    assert_eq!(out.daily_usdc, "7");
    assert_eq!(
        out.auto_approve_usdc, "0",
        "손대지 않은 칸이 옛 값으로 되돌아가면 안 된다"
    );
    assert!(merge_edit(&cur, &form, &["nope".into()], cur.chain_id).is_ok());
}

// 체인을 바꾸지 않은 상태에서 체인 드리프트가 발생하면 거절한다.
#[test]
fn edit_merge_rejects_chain_drift() {
    let cur = Settings::default();
    let form = Settings::default();
    let other = cur.chain_id + 1;
    assert!(merge_edit(&cur, &form, &["daily_usdc".into()], other).is_err());
    let pick = Settings {
        chain_id: 84532,
        ..Default::default()
    };
    let out = merge_edit(&cur, &pick, &["chain_id".into()], other).unwrap();
    assert_eq!(out.chain_id, 84532);
}

// 지원 종료 체인(Arc) 설정의 마이그레이션과 다중 창 체인·RPC 병합 규칙을 검증한다.
#[test]
fn edit_merge_migrates_legacy_arc_safely() {
    let cur = Settings {
        chain_id: 5042,
        rpc_url: "https://arc-rpc.example".into(),
        daily_usdc: "20".into(),
        ..Default::default()
    };
    // 한도만 수정: Base Sepolia 폴백 및 구 RPC 제거.
    let form_limit = Settings {
        chain_id: BASE_SEPOLIA.chain_id,
        rpc_url: String::new(),
        daily_usdc: "10".into(),
        ..Default::default()
    };
    let out = merge_edit(&cur, &form_limit, &["daily_usdc".into()], 5042).unwrap();
    assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
    assert!(out.rpc_url.is_empty(), "옛 Arc RPC 가 살아남으면 안 된다");
    assert_eq!(out.daily_usdc, "10");

    // Base 메인넷만 선택(RPC 미편집): 구 RPC 제거.
    let form_mainnet = Settings {
        chain_id: BASE_MAINNET.chain_id,
        rpc_url: String::new(),
        ..Default::default()
    };
    let out = merge_edit(&cur, &form_mainnet, &["chain_id".into()], 5042).unwrap();
    assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
    assert!(
        out.rpc_url.is_empty(),
        "Base 메인넷에 옛 Arc RPC 가 남으면 안 된다"
    );

    // Base 메인넷 + 새 RPC 명시: 새 RPC 유지.
    let form_custom = Settings {
        chain_id: BASE_MAINNET.chain_id,
        rpc_url: "https://base-rpc.example".into(),
        ..Default::default()
    };
    let out = merge_edit(
        &cur,
        &form_custom,
        &["chain_id".into(), "rpc_url".into()],
        5042,
    )
    .unwrap();
    assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
    assert_eq!(out.rpc_url, "https://base-rpc.example");

    // 무변경 저장: Base Sepolia 폴백 및 구 RPC 제거.
    let out = merge_edit(&cur, &form_limit, &[], 5042).unwrap();
    assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
    assert!(out.rpc_url.is_empty());

    // 다른 창이 먼저 체인을 변경한 상태에서 한도만 저장: 드리프트 거절.
    let moved = Settings {
        chain_id: BASE_MAINNET.chain_id,
        rpc_url: String::new(),
        ..Default::default()
    };
    assert!(merge_edit(&moved, &form_limit, &["daily_usdc".into()], 5042).is_err());

    // 다른 창이 Sepolia+RPC 저장 후 이 창이 메인넷+공식 RPC 로 체인 전환: Sepolia RPC 제거.
    let moved_sepolia = Settings {
        chain_id: BASE_SEPOLIA.chain_id,
        rpc_url: "https://base-sepolia-rpc.publicnode.com".into(),
        ..Default::default()
    };
    let out = merge_edit(&moved_sepolia, &form_mainnet, &["chain_id".into()], 5042).unwrap();
    assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
    assert!(
        out.rpc_url.is_empty(),
        "다른 창의 Sepolia RPC 가 메인넷에 남으면 안 된다"
    );

    // 다른 창이 메인넷+RPC 저장 후 이 창이 Sepolia+공식 RPC 로 체인 전환: 메인넷 RPC 제거.
    let moved_mainnet = Settings {
        chain_id: BASE_MAINNET.chain_id,
        rpc_url: "https://base-rpc.publicnode.com".into(),
        ..Default::default()
    };
    let out = merge_edit(
        &moved_mainnet,
        &form_limit,
        &["chain_id".into()],
        BASE_MAINNET.chain_id,
    )
    .unwrap();
    assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
    assert!(
        out.rpc_url.is_empty(),
        "다른 창의 메인넷 RPC 가 Sepolia 에 남으면 안 된다"
    );

    // 이미 같은 체인(Sepolia)인 경우 RPC 미편집 저장은 기존 같은 체인 RPC 유지.
    let out = merge_edit(&moved_sepolia, &form_limit, &["chain_id".into()], 5042).unwrap();
    assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
    assert_eq!(out.rpc_url, "https://base-sepolia-rpc.publicnode.com");

    // 두 창이 같은 체인으로 전환할 때 먼저 저장된 같은 체인의 커스텀 RPC 유지.
    let form_sepolia_pn = Settings {
        chain_id: BASE_SEPOLIA.chain_id,
        rpc_url: "https://base-sepolia-rpc.publicnode.com".into(),
        ..Default::default()
    };
    let moved_sepolia_custom = Settings {
        chain_id: BASE_SEPOLIA.chain_id,
        rpc_url: "https://my-sepolia.example".into(),
        ..Default::default()
    };
    let out = merge_edit(
        &moved_sepolia_custom,
        &form_sepolia_pn,
        &["chain_id".into()],
        BASE_MAINNET.chain_id,
    )
    .unwrap();
    assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
    assert_eq!(out.rpc_url, "https://my-sepolia.example");

    // 실제 체인이 바뀔 때는 폼에 매핑된 새 체인의 RPC 를 적용한다.
    let out = merge_edit(
        &moved_mainnet,
        &form_sepolia_pn,
        &["chain_id".into()],
        BASE_MAINNET.chain_id,
    )
    .unwrap();
    assert_eq!(out.chain_id, BASE_SEPOLIA.chain_id);
    assert_eq!(out.rpc_url, "https://base-sepolia-rpc.publicnode.com");
}

// ERC-8004 조회는 신규·구버전 파일 모두 기본 켜짐이며 명시적 false 는 보존한다.
#[test]
fn agent_lookup_defaults_on_for_new_and_old_files() {
    assert!(Settings::default().agent_lookup);
    assert!(Settings::conservative().agent_lookup);
    let old = r#"{"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05"}"#;
    let s: Settings = serde_json::from_str(old).unwrap();
    assert!(s.agent_lookup);
    let off = r#"{"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05",
      "agent_lookup":false}"#;
    let s: Settings = serde_json::from_str(off).unwrap();
    assert!(!s.agent_lookup);
}

// 신규 기본 설정값(메인넷, 기본 한도, 자율 결제·업데이트 확인 꺼짐)을 검증한다.
#[test]
fn default_settings_values() {
    let s = Settings::default();
    assert_eq!(s.single_usdc, "5");
    assert_eq!(s.daily_usdc, "20");
    assert_eq!(s.single_eth, "0.01");
    assert_eq!(s.daily_eth, "0.05");
    assert_eq!(s.auto_approve_usdc, "0");
    assert_eq!(s.auto_lock_mins, "30");
    assert!(s.rpc_url.is_empty());
    assert!(!s.lock_on_blur);
    assert_eq!(s.chain_id, BASE_MAINNET.chain_id);
    assert!(!s.auto_check_update);
}

// 부분 손상 파일에서 유효한 한도는 복구하고, 복구 불가 한도는 LIMIT_UNKNOWN 으로 둔다.
#[test]
fn broken_field_keeps_user_limits() {
    let f = SettingsFile::Text(
        r#"{"single_usdc":"0.5","daily_usdc":"1","single_eth":"0.001","daily_eth":"0.002",
           "auto_approve_usdc":"3","auto_lock_mins":42}"#
            .into(),
    );
    let s = settings_for_read(&f, true);
    assert_eq!(
        (s.single_usdc.as_str(), s.daily_usdc.as_str()),
        ("0.5", "1")
    );
    assert_eq!(
        (s.single_eth.as_str(), s.daily_eth.as_str()),
        ("0.001", "0.002")
    );
    assert_eq!(s.auto_approve_usdc, "0");
    // 파싱 불가·누락·읽기 실패 한도는 LIMIT_UNKNOWN, 설정 파일이 없는 기존 지갑은 유지.
    let junk = settings_for_read(&SettingsFile::Text("{ 깨짐".into()), true);
    assert_eq!(junk.daily_usdc, crate::limits::LIMIT_UNKNOWN);
    for broken in [
        r#"{"single_usdc":"0.5","daily_usdc":1,"single_eth":"0.001","daily_eth":"0.002"}"#,
        r#"{"single_usdc":"0.5","daily_usdc":null,"single_eth":"0.001","daily_eth":"0.002"}"#,
        r#"{"single_usdc":"0.5","single_eth":"0.001","daily_eth":"0.002"}"#,
    ] {
        let s = settings_for_read(&SettingsFile::Text(broken.into()), true);
        assert_eq!(s.daily_usdc, crate::limits::LIMIT_UNKNOWN, "{broken}");
        assert_eq!(s.single_usdc, "0.5", "{broken}");
    }
    let unreadable = settings_for_read(&SettingsFile::Unreadable, true);
    assert_eq!(unreadable.single_eth, crate::limits::LIMIT_UNKNOWN);
    assert_ne!(
        settings_for_read(&SettingsFile::Missing, true).daily_usdc,
        crate::limits::LIMIT_UNKNOWN
    );
}

// 신규 설치(메인넷)와 기존 지갑·손상 파일(테스트넷 보수 폴백)의 분기를 검증한다.
#[test]
fn read_fallbacks_split_new_vs_corrupt() {
    let text = |s: &str| SettingsFile::Text(s.to_string());
    // 파일 없음 + 지갑 없음 -> 메인넷 기본값.
    assert_eq!(
        settings_for_read(&SettingsFile::Missing, false).chain_id,
        BASE_MAINNET.chain_id
    );
    // 파일 없음 + 지갑 있음 -> 기존 사용자 테스트넷 및 구 ETH 한도 유지.
    let legacy = settings_for_read(&SettingsFile::Missing, true);
    assert_eq!(legacy.chain_id, BASE_SEPOLIA.chain_id);
    assert_eq!(legacy.single_eth, "0.05");
    assert_eq!(legacy.daily_eth, "0.2");
    // 읽기 실패 -> 테스트넷 폴백.
    assert_eq!(
        settings_for_read(&SettingsFile::Unreadable, false).chain_id,
        BASE_SEPOLIA.chain_id
    );
    // 깨진 JSON -> 테스트넷 폴백 + 한도 미확인.
    let c = settings_for_read(&text("{ 이건 JSON 이 아니다"), true);
    assert_eq!(c.chain_id, BASE_SEPOLIA.chain_id);
    assert_eq!(c.single_usdc, crate::limits::LIMIT_UNKNOWN);
    assert!(!c.auto_check_update);
    // 정상 JSON.
    let ok = settings_for_read(
        &text(
            r#"{"single_usdc":"7","daily_usdc":"30",
        "single_eth":"0.1","daily_eth":"0.5","chain_id":8453}"#,
        ),
        true,
    );
    assert_eq!(ok.chain_id, 8453);
    assert_eq!(ok.single_usdc, "7");
}

// 화면 표시 체인(`settings_for_read`)과 백엔드 체인(`policy::chain_id_for`)이 항상 일치한다.
#[test]
fn read_chain_matches_backend_selection() {
    let cases = [
        "{ 이건 JSON 이 아니다",
        "",
        r#"{"chain_id":8453}"#,
        r#"{"single_usdc":5,"chain_id":8453}"#,
        r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":5042002}"#,
        r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#,
        r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5","chain_id":1}"#,
    ];
    for text in cases {
        let file = SettingsFile::Text(text.to_string());
        let backend = policy::chain_id_for(&file, || unreachable!());
        let front = settings_for_read(&file, true).chain_id;
        assert_eq!(front, backend, "갈렸다: {text}");
    }
    let f = settings_for_read(&SettingsFile::Text(r#"{"chain_id":8453}"#.into()), true);
    assert_eq!(f.chain_id, BASE_MAINNET.chain_id);
    assert_eq!(f.single_usdc, crate::limits::LIMIT_UNKNOWN);
    for wallet in [false, true] {
        assert_eq!(
            settings_for_read(&SettingsFile::Missing, wallet).chain_id,
            policy::chain_id_for(&SettingsFile::Missing, || wallet)
        );
    }
}

// 화면 표시 RPC(`settings_for_read`)와 백엔드 RPC(`policy::rpc_url_for`)가 항상 일치한다.
#[test]
fn read_rpc_matches_backend_selection() {
    let cases = [
        "{ 이건 JSON 이 아니다",
        "",
        r#"{"rpc_url":"https://x.invalid"}"#,
        r#"{"single_usdc":5,"rpc_url":"https://x.invalid"}"#,
        r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#,
        r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#,
        r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5","rpc_url":" https://y.invalid "}"#,
        r#"{"chain_id":84532,"chain_id":8453,"rpc_url":"https://x.invalid"}"#,
    ];
    for text in cases {
        let file = SettingsFile::Text(text.to_string());
        let backend = policy::rpc_url_for(&file);
        let front = settings_for_read(&file, true).rpc_url;
        assert_eq!(front, backend, "갈렸다: {text}");
    }
    let f = settings_for_read(
        &SettingsFile::Text(
            r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"http://127.0.0.1:8545"}"#.into(),
        ),
        true,
    );
    assert_eq!(f.rpc_url, "http://127.0.0.1:8545");
    assert_eq!(f.chain_id, BASE_MAINNET.chain_id);
    assert_eq!(f.single_usdc, crate::limits::LIMIT_UNKNOWN);
    assert_eq!(f.daily_usdc, "20");
    assert!(settings_for_read(&SettingsFile::Missing, true)
        .rpc_url
        .is_empty());
    assert!(settings_for_read(&SettingsFile::Unreadable, true)
        .rpc_url
        .is_empty());
}

// 구버전 settings.json 이 누락된 필드의 serde 기본값으로 무손실 로드된다.
#[test]
fn old_settings_without_auto_fields_loads() {
    let old = r#"{"single_usdc":"7","daily_usdc":"30","single_eth":"0.1","daily_eth":"0.5"}"#;
    let s: Settings = serde_json::from_str(old).unwrap();
    assert_eq!(s.single_usdc, "7");
    assert_eq!(s.daily_usdc, "30");
    assert_eq!(s.auto_approve_usdc, "0");
    assert_eq!(s.auto_lock_mins, "30");
    assert!(s.rpc_url.is_empty());
    assert!(!s.lock_on_blur);
    assert!(s.notify_auto);
    assert!(!s.notify_hide_amount);
    assert!(s.auto_trusted_only);
    assert_eq!(s.chain_id, BASE_SEPOLIA.chain_id);
    assert_eq!(s.autostart, None);
    assert!(s.auto_check_update);
}

// 손상되거나 읽기 불가한 설정 파일은 `settings_for_update` 가 None 을 반환해 덮어쓰기를 막는다.
#[test]
fn corrupt_settings_are_never_overwritten() {
    let text = |s: &str| SettingsFile::Text(s.to_string());
    assert_eq!(
        settings_for_update(&SettingsFile::Missing, false)
            .expect("신규인데 None")
            .chain_id,
        BASE_MAINNET.chain_id
    );
    assert_eq!(
        settings_for_update(&SettingsFile::Missing, true)
            .expect("레거시인데 None")
            .chain_id,
        BASE_SEPOLIA.chain_id
    );
    assert!(settings_for_update(&SettingsFile::Unreadable, false).is_none());

    let ok = settings_for_update(
        &text(
            r#"{"single_usdc":"7","daily_usdc":"30",
        "single_eth":"0.1","daily_eth":"0.5","chain_id":8453}"#,
        ),
        true,
    );
    assert_eq!(ok.expect("정상 JSON 인데 None").chain_id, 8453);

    assert!(settings_for_update(&text("{ 이건 JSON 이 아니다"), true).is_none());
    assert!(settings_for_update(&text(r#"{"single_usdc": 5}"#), true).is_none());
    assert!(settings_for_update(&text(""), true).is_none());
    assert!(settings_for_update(
        &text(r#"{"daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","chain_id":8453,"rpc_url":"https://example.invalid"}"#),
        true
    )
    .is_none());
}

// 폼 저장 시 앱 관리 필드(`autostart`, `auto_check_update`, `fiat`)가 기본값으로 덮이지 않는다.
#[test]
fn form_save_does_not_wipe_app_managed_fields() {
    let on_disk = Settings {
        autostart: Some(true),
        auto_check_update: false,
        fiat: Some("KRW".into()),
        ..Default::default()
    };
    let mut from_form = Settings {
        single_usdc: "9".into(),
        ..Default::default()
    };
    assert_eq!(from_form.autostart, None);

    preserve_managed(&mut from_form, &on_disk);

    assert_eq!(from_form.autostart, Some(true));
    assert!(!from_form.auto_check_update);
    assert_eq!(from_form.fiat.as_deref(), Some("KRW"));
    assert_eq!(from_form.single_usdc, "9");
}

// 음수 한도는 저장을 거부한다.
#[test]
fn set_settings_rejects_negative_limits() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    let neg_single = Settings {
        single_usdc: "-1".into(),
        ..Default::default()
    };
    assert!(set_settings(neg_single, None).is_err());

    let neg_auto = Settings {
        auto_approve_usdc: "-0.01".into(),
        ..Default::default()
    };
    assert!(set_settings(neg_auto, None).is_err());

    let neg_eth = Settings {
        daily_eth: "-0.2".into(),
        ..Default::default()
    };
    assert!(set_settings(neg_eth, None).is_err());
}

// 미지원 체인 ID 저장을 거부한다(실제 설정 파일을 건드리지 않도록 거부 경로만 검증).
#[test]
fn set_settings_rejects_unknown_chain() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    for unsupported in [1, 5042, 5_042_002] {
        let bad = Settings {
            chain_id: unsupported,
            ..Default::default()
        };
        let err = set_settings(bad, None).unwrap_err();
        assert!(
            err.contains("지원하지 않는 체인")
                || err.contains("not supported")
                || err.contains("isn't supported"),
            "체인 {unsupported} 검증 메시지가 아님: {err}"
        );
    }
}

// 구버전 평면 설정의 테스트넷 무제한(0)·자율 한도가 메인넷으로 전파되지 않는다.
#[test]
fn legacy_testnet_unlimited_does_not_leak_to_mainnet() {
    let legacy_sepolia = SettingsFile::Text(
        r#"{"single_usdc":"0","daily_usdc":"0","single_eth":"0","daily_eth":"0","auto_approve_usdc":"3","chain_id":84532}"#
            .into(),
    );
    let s = settings_for_read(&legacy_sepolia, true);
    let sep = s.limits_for(BASE_SEPOLIA.chain_id);
    let main = s.limits_for(BASE_MAINNET.chain_id);
    assert_eq!(sep.single_usdc, "0");
    assert_eq!(sep.daily_eth, "0");
    assert_eq!(sep.auto_approve_usdc, "3");
    assert_eq!(main, ChainLimits::default());
    assert_ne!(main.single_usdc, "0");
    assert_eq!(main.auto_approve_usdc, "0");

    // 구 Arc 체인 파일의 무제한도 Base Sepolia 로만 귀속되고 메인넷은 기본 한도를 유지한다.
    let legacy_arc = SettingsFile::Text(
        r#"{"single_usdc":"0","daily_usdc":"0","single_eth":"0","daily_eth":"0","chain_id":5042002}"#
            .into(),
    );
    let s_arc = settings_for_read(&legacy_arc, true);
    assert_eq!(s_arc.limits_for(BASE_SEPOLIA.chain_id).single_usdc, "0");
    assert_eq!(
        s_arc.limits_for(BASE_MAINNET.chain_id),
        ChainLimits::default()
    );
}

// Base 메인넷에서는 4개 결제 한도의 0(무제한) 저장을 거부하고 자율 한도 0(비활성)과 테스트넷 0은 허용한다.
#[test]
fn mainnet_rejects_zero_spend_caps_but_allows_zero_autopay_and_testnet_zero() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    // 메인넷 기본값(자율 한도 0 포함)은 유효하다.
    assert!(validate_chain_limits(BASE_MAINNET.chain_id, &ChainLimits::default()).is_ok());

    for mut bad in [
        ChainLimits {
            single_usdc: "0".into(),
            ..Default::default()
        },
        ChainLimits {
            single_usdc: "0.00".into(),
            ..Default::default()
        },
        ChainLimits {
            daily_usdc: "0".into(),
            ..Default::default()
        },
        ChainLimits {
            single_eth: "0".into(),
            ..Default::default()
        },
        ChainLimits {
            daily_eth: "0.0".into(),
            ..Default::default()
        },
    ] {
        assert!(validate_chain_limits(BASE_MAINNET.chain_id, &bad).is_err());
        let s = Settings {
            chain_id: BASE_MAINNET.chain_id,
            single_usdc: bad.single_usdc.clone(),
            daily_usdc: bad.daily_usdc.clone(),
            single_eth: bad.single_eth.clone(),
            daily_eth: bad.daily_eth.clone(),
            ..Default::default()
        };
        assert!(set_settings(s, None).is_err());
        // 테스트넷에서는 0(무제한)을 허용한다.
        assert!(validate_chain_limits(BASE_SEPOLIA.chain_id, &bad).is_ok());
        // 활성 체인이 테스트넷이어도 메인넷 맵에 0을 몰래 넣으면 거부한다.
        let mut smuggled = Settings {
            chain_id: BASE_SEPOLIA.chain_id,
            ..Default::default()
        };
        smuggled
            .limits_by_chain
            .insert(BASE_MAINNET.chain_id.to_string(), std::mem::take(&mut bad));
        assert!(set_settings(smuggled, None).is_err());
    }

    // 미지원 체인 키가 체인별 맵에 들어가도 거부한다.
    let mut bad_key = Settings {
        chain_id: BASE_MAINNET.chain_id,
        ..Default::default()
    };
    bad_key
        .limits_by_chain
        .insert("1".into(), ChainLimits::default());
    assert!(set_settings(bad_key, None).is_err());
}

// 자율 결제를 켜면 자율 하루 한도가 필요하고, 건당 자율 한도보다 작을 수 없다.
#[test]
fn autopay_requires_daily_autopay_limit_at_least_per_payment() {
    let lim = |auto: &str, daily: &str| ChainLimits {
        auto_approve_usdc: auto.into(),
        auto_daily_usdc: daily.into(),
        ..Default::default()
    };
    for chain in [BASE_MAINNET.chain_id, BASE_SEPOLIA.chain_id] {
        assert!(validate_chain_limits(chain, &lim("0", "0")).is_ok());
        assert!(validate_chain_limits(chain, &lim("0", "3")).is_ok());
        assert!(validate_chain_limits(chain, &lim("1", "0")).is_err());
        assert!(validate_chain_limits(chain, &lim("2", "1.5")).is_err());
        assert!(validate_chain_limits(chain, &lim("1", "1")).is_ok());
        assert!(validate_chain_limits(chain, &lim("1", "-1")).is_err());
        assert!(validate_chain_limits(chain, &lim("1", "x")).is_err());
    }
    let legacy: ChainLimits = serde_json::from_str(
        r#"{"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","auto_approve_usdc":"1"}"#,
    )
    .unwrap();
    assert_eq!(legacy.auto_daily_usdc, "0");
    let mut s = Settings {
        auto_approve_usdc: "1".into(),
        auto_daily_usdc: "4".into(),
        ..Default::default()
    };
    s.reset_auto();
    assert_eq!((s.auto_approve_usdc.as_str(), s.auto_daily_usdc.as_str()), ("0", "0"));
    let cur = Settings::default().hydrated();
    let form = Settings {
        auto_daily_usdc: "6".into(),
        ..cur.clone()
    };
    let out = merge_edit(&cur, &form, &["auto_daily_usdc".into()], cur.chain_id).unwrap();
    assert_eq!(out.auto_daily_usdc, "6");
    assert_eq!(out.limits_for(cur.chain_id).auto_daily_usdc, "6");
}

// 체인 전환·다중 창 병합 시 타 체인 한도 보존 및 교차 전파 차단을 검증한다.
#[test]
fn edit_merge_isolates_per_chain_limits_across_switches() {
    let mut cur = Settings {
        chain_id: BASE_SEPOLIA.chain_id,
        ..Default::default()
    };
    cur.limits_by_chain.insert(
        BASE_SEPOLIA.chain_id.to_string(),
        ChainLimits {
            single_usdc: "0".into(),
            daily_usdc: "0".into(),
            single_eth: "0".into(),
            daily_eth: "0".into(),
            auto_approve_usdc: "4".into(),
            auto_daily_usdc: "8".into(),
        },
    );
    cur.limits_by_chain.insert(
        BASE_MAINNET.chain_id.to_string(),
        ChainLimits {
            single_usdc: "8".into(),
            daily_usdc: "40".into(),
            single_eth: "0.02".into(),
            daily_eth: "0.1".into(),
            auto_approve_usdc: "0".into(),
            auto_daily_usdc: "0".into(),
        },
    );
    let cur = cur.hydrated();

    // 한도 수정 없이 메인넷으로 전환: 디스크의 메인넷 한도("8"/"40")를 그대로 유지하고 테스트넷 "0" 이 전파되지 않는다.
    let form_switch = Settings {
        chain_id: BASE_MAINNET.chain_id,
        ..cur.clone()
    };
    let out = merge_edit(
        &cur,
        &form_switch,
        &["chain_id".into()],
        BASE_SEPOLIA.chain_id,
    )
    .unwrap();
    assert_eq!(out.chain_id, BASE_MAINNET.chain_id);
    assert_eq!(out.single_usdc, "8");
    assert_eq!(out.daily_usdc, "40");
    assert_eq!(out.auto_approve_usdc, "0");
    assert_eq!(out.limits_for(BASE_SEPOLIA.chain_id).single_usdc, "0");

    // 한 세션에서 두 체인 한도를 각각 한 칸씩 수정해도 나머지 칸은 디스크 값을 보존한다.
    let mut form_both = cur.clone();
    form_both.chain_id = BASE_MAINNET.chain_id;
    form_both
        .limits_by_chain
        .get_mut(&BASE_SEPOLIA.chain_id.to_string())
        .unwrap()
        .daily_usdc = "100".into();
    form_both
        .limits_by_chain
        .get_mut(&BASE_MAINNET.chain_id.to_string())
        .unwrap()
        .single_usdc = "12".into();
    let out = merge_edit(
        &cur,
        &form_both,
        &[
            "chain_id".into(),
            format!("limits:{}:daily_usdc", BASE_SEPOLIA.chain_id),
            format!("limits:{}:single_usdc", BASE_MAINNET.chain_id),
        ],
        BASE_SEPOLIA.chain_id,
    )
    .unwrap();
    assert_eq!(out.limits_for(BASE_SEPOLIA.chain_id).single_usdc, "0");
    assert_eq!(out.limits_for(BASE_SEPOLIA.chain_id).daily_usdc, "100");
    assert_eq!(out.limits_for(BASE_MAINNET.chain_id).single_usdc, "12");
    assert_eq!(out.limits_for(BASE_MAINNET.chain_id).daily_usdc, "40");
    assert_eq!(out.single_usdc, "12");
    assert_eq!(out.daily_usdc, "40");
}

// 손상·읽기 불가 파일에서 미복구 체인 한도는 기본값으로 완화되지 않고 LIMIT_UNKNOWN 으로 차단된다.
#[test]
fn unreadable_and_partial_corrupt_files_keep_other_chains_unknown() {
    let unreadable = settings_for_read(&SettingsFile::Unreadable, true);
    assert_eq!(
        unreadable.limits_for(BASE_MAINNET.chain_id).single_usdc,
        crate::limits::LIMIT_UNKNOWN
    );
    assert_eq!(
        unreadable.limits_for(BASE_SEPOLIA.chain_id).single_usdc,
        crate::limits::LIMIT_UNKNOWN
    );

    // 부분 손상 구버전 파일: 파일 활성 체인(Sepolia)만 복구하고 메인넷은 미확인(차단) 유지.
    let partial_legacy = SettingsFile::Text(
        r#"{"single_usdc":"0.5","daily_usdc":"1","single_eth":"0.001","daily_eth":"0.002","auto_lock_mins":42}"#
            .into(),
    );
    let s = settings_for_read(&partial_legacy, true);
    assert_eq!(s.limits_for(BASE_SEPOLIA.chain_id).single_usdc, "0.5");
    assert_eq!(
        s.limits_for(BASE_MAINNET.chain_id).single_usdc,
        crate::limits::LIMIT_UNKNOWN
    );

    // 체인별 맵 일부가 깨진 파일: 유효 항목만 체인별 복구하고 깨진 칸·자율 한도는 안전 차단.
    let partial_map = SettingsFile::Text(
        r#"{"chain_id":8453,"single_usdc":"9","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05",
            "limits_by_chain":{
              "8453":{"single_usdc":"3","daily_usdc":10,"single_eth":"0.01","daily_eth":"0.05","auto_approve_usdc":"2"}
            }}"#
            .into(),
    );
    let s = settings_for_read(&partial_map, true);
    let main = s.limits_for(BASE_MAINNET.chain_id);
    assert_eq!(main.single_usdc, "3");
    assert_eq!(main.daily_usdc, crate::limits::LIMIT_UNKNOWN);
    assert_eq!(main.auto_approve_usdc, "0");
    assert_eq!(s.daily_usdc, crate::limits::LIMIT_UNKNOWN);
    assert_eq!(
        s.limits_for(BASE_SEPOLIA.chain_id).single_usdc,
        crate::limits::LIMIT_UNKNOWN
    );

    // limits_by_chain 타입 자체가 손상되면 모든 체인을 미확인으로 차단한다.
    let bad_map = SettingsFile::Text(
        r#"{"chain_id":8453,"single_usdc":"5","daily_usdc":"20","single_eth":"0.01","daily_eth":"0.05","limits_by_chain":"bad"}"#
            .into(),
    );
    let s = settings_for_read(&bad_map, true);
    assert_eq!(
        s.limits_for(BASE_MAINNET.chain_id).single_usdc,
        crate::limits::LIMIT_UNKNOWN
    );
    assert_eq!(
        s.limits_for(BASE_SEPOLIA.chain_id).single_usdc,
        crate::limits::LIMIT_UNKNOWN
    );
}

// 비활성 체인의 미확인 한도는 다른 체인을 저장해도 기본값으로 완화되지 않고 차단 상태를 유지한다.
#[test]
fn saving_one_chain_never_relaxes_other_chain_unknown_limits_to_defaults() {
    let _serial = crate::finance::TEST_GATE.blocking_lock();
    // 1) 손상 파일에서 메인넷 한도를 복구하지 못한 상태에서 Sepolia 만 복구 저장.
    let salvaged = settings_for_read(
        &SettingsFile::Text(
            r#"{"single_usdc":"0.5","daily_usdc":"1","single_eth":"0.001","daily_eth":"0.002","auto_lock_mins":42}"#
                .into(),
        ),
        true,
    );
    assert!(salvaged.limits_for(BASE_MAINNET.chain_id).has_unknown());
    let mut form = salvaged.clone();
    form.chain_id = BASE_SEPOLIA.chain_id;
    form.auto_lock_mins = "30".into();
    let changed = vec!["auto_lock_mins".to_string()];
    let preserved = preserved_unknown_for(&salvaged, form.chain_id, &changed);
    let saved = validate_for_save(form, &preserved, &BTreeSet::new()).unwrap();
    // 메인넷 한도는 5/20 기본값으로 완화되지 않고 LIMIT_UNKNOWN 으로 유지돼 결제가 차단된다.
    let main = saved.limits_for(BASE_MAINNET.chain_id);
    assert_eq!(main.single_usdc, crate::limits::LIMIT_UNKNOWN);
    assert_eq!(main.daily_usdc, crate::limits::LIMIT_UNKNOWN);
    assert!(crate::limits::parse_limit_usdc(&main.single_usdc, 6, false).is_err());

    // 2) 정상 파일에서 메인넷 4칸을 모두 지운 뒤 Sepolia 로 전환해 저장하면 완화하지 않고 거절한다.
    let cur = Settings {
        chain_id: BASE_MAINNET.chain_id,
        single_usdc: "1".into(),
        daily_usdc: "2".into(),
        ..Default::default()
    }
    .hydrated();
    let mut cleared = cur.clone();
    cleared.chain_id = BASE_SEPOLIA.chain_id;
    cleared
        .limits_by_chain
        .insert(BASE_MAINNET.chain_id.to_string(), ChainLimits::unknown());
    let blank_changed = vec![
        "chain_id".into(),
        format!("limits:{}:single_usdc", BASE_MAINNET.chain_id),
        format!("limits:{}:daily_usdc", BASE_MAINNET.chain_id),
        format!("limits:{}:single_eth", BASE_MAINNET.chain_id),
        format!("limits:{}:daily_eth", BASE_MAINNET.chain_id),
    ];
    let merged = merge_edit(&cur, &cleared, &blank_changed, BASE_MAINNET.chain_id).unwrap();
    let preserved_normal = preserved_unknown_for(&cur, merged.chain_id, &blank_changed);
    assert!(validate_for_save(merged, &preserved_normal, &BTreeSet::new()).is_err());

    // 3) 직접 set_settings 호출에서도 빈 비활성 체인을 기본값으로 완화하지 않고 거절한다.
    let mut direct = Settings {
        chain_id: BASE_SEPOLIA.chain_id,
        ..Default::default()
    };
    direct
        .limits_by_chain
        .insert(BASE_MAINNET.chain_id.to_string(), ChainLimits::unknown());
    assert!(set_settings(direct, None).is_err());

    // 4) 이후 사용자가 메인넷을 열어 명시적으로 한도를 저장하면 정상 해제된다.
    let new_main = ChainLimits {
        single_usdc: "2".into(),
        daily_usdc: "10".into(),
        single_eth: "0.01".into(),
        daily_eth: "0.05".into(),
        auto_approve_usdc: "0".into(),
        auto_daily_usdc: "0".into(),
    };
    let mut confirm_main = saved.clone();
    confirm_main.chain_id = BASE_MAINNET.chain_id;
    confirm_main.apply_top_limits(&new_main);
    confirm_main
        .limits_by_chain
        .insert(BASE_MAINNET.chain_id.to_string(), new_main);
    let confirm_changed = vec![
        "chain_id".into(),
        format!("limits:{}:single_usdc", BASE_MAINNET.chain_id),
        format!("limits:{}:daily_usdc", BASE_MAINNET.chain_id),
        format!("limits:{}:single_eth", BASE_MAINNET.chain_id),
        format!("limits:{}:daily_eth", BASE_MAINNET.chain_id),
    ];
    let merged2 = merge_edit(
        &saved,
        &confirm_main,
        &confirm_changed,
        BASE_SEPOLIA.chain_id,
    )
    .unwrap();
    let preserved2 = preserved_unknown_for(&saved, merged2.chain_id, &confirm_changed);
    let saved2 = validate_for_save(merged2, &preserved2, &BTreeSet::new()).unwrap();
    assert_eq!(saved2.limits_for(BASE_MAINNET.chain_id).single_usdc, "2");
    assert_eq!(saved2.limits_for(BASE_SEPOLIA.chain_id).single_usdc, "0.5");
}

// 업그레이드 직후 비활성 체인의 구버전 자율 한도(건당>0, 하루=0)는 미수정 시 보존되고,
// 해당 체인을 편집하거나 활성 체인으로 전환해 저장하면 하루 한도를 요구한다.
#[test]
fn inactive_chain_legacy_autopay_is_preserved_until_edited() {
    let legacy_main = ChainLimits {
        auto_approve_usdc: "1".into(),
        auto_daily_usdc: "0".into(),
        ..Default::default()
    };
    let mut cur = Settings {
        chain_id: BASE_SEPOLIA.chain_id,
        auto_lock_mins: "30".into(),
        ..Default::default()
    }
    .hydrated();
    cur.limits_by_chain
        .insert(BASE_MAINNET.chain_id.to_string(), legacy_main.clone());

    // 1) Sepolia에서 auto_lock_mins만 변경: 비활성 메인넷의 구버전 자율 설정이 저장을 막지 않는다.
    let mut form = cur.clone();
    form.auto_lock_mins = "15".into();
    let changed = vec!["auto_lock_mins".to_string()];
    let merged = merge_edit(&cur, &form, &changed, BASE_SEPOLIA.chain_id).unwrap();
    let legacy = preserved_legacy_auto_for(&cur, merged.chain_id, &changed);
    assert!(legacy.contains(&BASE_MAINNET.chain_id.to_string()));
    let saved = validate_for_save(merged, &BTreeMap::new(), &legacy).unwrap();
    assert_eq!(saved.auto_lock_mins, "15");
    assert_eq!(saved.limits_for(BASE_MAINNET.chain_id).auto_approve_usdc, "1");
    assert_eq!(saved.limits_for(BASE_MAINNET.chain_id).auto_daily_usdc, "0");

    // 2) 비활성 메인넷의 자율 한도를 직접 편집하면 하루 한도 0을 거부한다.
    let mut edited_main = cur.clone();
    edited_main.limits_by_chain.insert(
        BASE_MAINNET.chain_id.to_string(),
        ChainLimits {
            auto_approve_usdc: "2".into(),
            auto_daily_usdc: "0".into(),
            ..Default::default()
        },
    );
    let edit_changed = vec![format!("limits:{}:auto_approve_usdc", BASE_MAINNET.chain_id)];
    let merged_edit = merge_edit(&cur, &edited_main, &edit_changed, BASE_SEPOLIA.chain_id).unwrap();
    let legacy_edit = preserved_legacy_auto_for(&cur, merged_edit.chain_id, &edit_changed);
    assert!(legacy_edit.is_empty());
    assert!(validate_for_save(merged_edit, &BTreeMap::new(), &legacy_edit).is_err());

    // 3) 메인넷을 활성 체인으로 전환해 하루 한도 없이 저장하면 거부한다.
    let mut switch_main = cur.clone();
    switch_main.chain_id = BASE_MAINNET.chain_id;
    switch_main.apply_top_limits(&legacy_main);
    let switch_changed = vec!["chain_id".to_string()];
    let merged_switch =
        merge_edit(&cur, &switch_main, &switch_changed, BASE_SEPOLIA.chain_id).unwrap();
    let legacy_switch = preserved_legacy_auto_for(&cur, merged_switch.chain_id, &switch_changed);
    assert!(validate_for_save(merged_switch, &BTreeMap::new(), &legacy_switch).is_err());

    // 4) set_settings 직접 호출에서도 변경 없는 비활성 레거시 체인만 보존된다.
    assert!(preserved_legacy_auto_unchanged(&cur, &form).contains(&BASE_MAINNET.chain_id.to_string()));
    assert!(preserved_legacy_auto_unchanged(&cur, &edited_main).is_empty());
}

// 테스트넷 전역 한도 0(무제한) 상태에서는 자율 결제 활성화를 차단하고,
// 별도 자율 상한은 전역 USDC 한도를 넘길 수 없다.
#[test]
fn testnet_unlimited_blocks_autopay_and_autopay_cannot_exceed_global() {
    let lim = |single: &str, daily: &str, auto: &str, auto_daily: &str| ChainLimits {
        single_usdc: single.into(),
        daily_usdc: daily.into(),
        auto_approve_usdc: auto.into(),
        auto_daily_usdc: auto_daily.into(),
        ..Default::default()
    };

    // 테스트넷 무제한(0) + 자율 꺼짐(0/0 및 구버전 auto_approve=0·auto_daily>0 잔여)은 저장을 막지 않는다.
    assert!(validate_chain_limits(BASE_SEPOLIA.chain_id, &lim("0", "0", "0", "0")).is_ok());
    assert!(validate_chain_limits(BASE_SEPOLIA.chain_id, &lim("0", "20", "0", "0")).is_ok());
    assert!(validate_chain_limits(BASE_SEPOLIA.chain_id, &lim("5", "0", "0", "0")).is_ok());
    assert!(validate_chain_limits(BASE_SEPOLIA.chain_id, &lim("0", "0", "0", "5")).is_ok());

    // 테스트넷 전역 한도가 0(무제한)일 때 자율 결제를 켜려 하면 차단한다.
    for bad in [
        lim("0", "0", "5", "20"),
        lim("0", "20", "1", "5"),
        lim("5", "0", "1", "5"),
    ] {
        assert!(
            validate_chain_limits(BASE_SEPOLIA.chain_id, &bad).is_err(),
            "무제한 전역 한도에 자율 결제가 통과하면 안 된다: {bad:?}"
        );
    }

    // 메인넷·테스트넷 공통: 전역 동일 및 별도 소액 상한은 허용하고, 활성 자율 한도의 전역 초과는 차단한다.
    for chain in [BASE_MAINNET.chain_id, BASE_SEPOLIA.chain_id] {
        assert!(validate_chain_limits(chain, &lim("5", "20", "5", "20")).is_ok());
        assert!(validate_chain_limits(chain, &lim("5", "20", "1", "4")).is_ok());
        assert!(validate_chain_limits(chain, &lim("5", "20", "0", "25")).is_ok());
        assert!(validate_chain_limits(chain, &lim("5", "20", "6", "20")).is_err());
        assert!(validate_chain_limits(chain, &lim("5", "20", "5", "25")).is_err());
    }

    // 기존 v0.9.2 테스트넷 무제한+자율 설정이 비활성 체인에 남아 있어도 미수정 시 메인넷 저장을 막지 않는다.
    let legacy_testnet = lim("0", "0", "1", "5");
    let mut cur = Settings {
        chain_id: BASE_MAINNET.chain_id,
        ..Default::default()
    }
    .hydrated();
    cur.limits_by_chain
        .insert(BASE_SEPOLIA.chain_id.to_string(), legacy_testnet.clone());

    let mut main_edit = cur.clone();
    main_edit.auto_lock_mins = "15".into();
    let changed = vec!["auto_lock_mins".to_string()];
    let merged = merge_edit(&cur, &main_edit, &changed, BASE_MAINNET.chain_id).unwrap();
    let legacy = preserved_legacy_auto_for(&cur, merged.chain_id, &changed);
    assert!(legacy.contains(&BASE_SEPOLIA.chain_id.to_string()));
    assert!(validate_for_save(merged, &BTreeMap::new(), &legacy).is_ok());

    // 해당 비활성 테스트넷의 전역/자율 한도를 직접 수정하거나 활성 체인으로 전환하면 차단한다.
    let mut switch_test = cur.clone();
    switch_test.chain_id = BASE_SEPOLIA.chain_id;
    switch_test.apply_top_limits(&legacy_testnet);
    let switch_changed = vec!["chain_id".to_string()];
    let merged_switch =
        merge_edit(&cur, &switch_test, &switch_changed, BASE_MAINNET.chain_id).unwrap();
    let legacy_switch = preserved_legacy_auto_for(&cur, merged_switch.chain_id, &switch_changed);
    assert!(validate_for_save(merged_switch, &BTreeMap::new(), &legacy_switch).is_err());
}
