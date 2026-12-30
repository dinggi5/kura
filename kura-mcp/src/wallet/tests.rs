// 지갑 상태·메타데이터 파싱·내역 마스킹 단위 테스트.

use super::*;
use alloy::{
    hex,
    signers::{local::PrivateKeySigner, SignerSync},
};
use kura_shared::{
    agents_hash_preimage, wallet_accounts_sign_message, RegisteredAgent, TrustedSeller,
    WalletOwner, AGENT_IDS, MAX_REGISTERED_AGENTS,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) const SUB: &str = "0x2222222222222222222222222222222222222222";

pub(crate) fn seal_for(root: &PrivateKeySigner, id: [u8; 16], seq: u64) -> Value {
    seal_for_with_agents(root, id, seq, None)
}

pub(crate) fn seal_for_with_agents(
    root: &PrivateKeySigner,
    id: [u8; 16],
    seq: u64,
    agents: Option<&BTreeMap<String, RegisteredAgent>>,
) -> Value {
    use alloy::primitives::keccak256;
    let owner = WalletOwner::parse(&root.address().to_string()).unwrap();
    let rpc_hash = keccak256("");
    let units = (
        "5000000",
        "20000000",
        "10000000000000000",
        "50000000000000000",
        "0",
    );
    let settings_hash = keccak256(
        serde_json::to_vec(&(
            &owner,
            8453u64,
            rpc_hash,
            "30",
            false,
            true,
            true,
            true,
            false,
            [
                (8453u64, units.0, units.1, units.2, units.3, units.4),
                (84_532u64, units.0, units.1, units.2, units.3, units.4),
            ],
        ))
        .unwrap(),
    );
    let trusted_hash = keccak256(
        serde_json::to_vec(&[
            (8453u64, Vec::<String>::new()),
            (84_532u64, Vec::<String>::new()),
        ])
        .unwrap(),
    );
    let agents_hash = keccak256(agents_hash_preimage(agents));
    let mut msg = [0u8; 163];
    msg[..22].copy_from_slice(b"Kura/settings-seal/v1\0");
    msg[22] = 1;
    msg[23..43].copy_from_slice(&owner.as_bytes20());
    msg[43..59].copy_from_slice(&id);
    msg[59..67].copy_from_slice(&seq.to_be_bytes());
    msg[67..99].copy_from_slice(settings_hash.as_slice());
    msg[99..131].copy_from_slice(trusted_hash.as_slice());
    msg[131..].copy_from_slice(agents_hash.as_slice());
    let sig = root.sign_message_sync(&msg).unwrap();
    let units_json = json!({
        "single_usdc": units.0,
        "daily_usdc": units.1,
        "single_eth": units.2,
        "daily_eth": units.3,
        "auto_approve_usdc": units.4,
    });
    let mut snapshot = json!({
        "settings": {
            "wallet_owner": owner,
            "chain_id": 8453,
            "rpc_hash": hex::encode_prefixed(rpc_hash),
            "auto_lock_mins": "30",
            "lock_on_blur": false,
            "auto_trusted_only": true,
            "agent_lookup": true,
            "notify_auto": true,
            "notify_hide_amount": false,
            "limits_by_chain": {
                "8453": units_json,
                "84532": units_json,
            }
        },
        "trusted": {
            "8453": [],
            "84532": []
        }
    });
    if let Some(agents) = agents {
        snapshot["agents"] = serde_json::to_value(agents).unwrap();
    }
    json!({
        "v": 1,
        "owner": owner,
        "wallet_id": hex::encode_prefixed(id),
        "seq": seq,
        "settings_hash": hex::encode_prefixed(settings_hash),
        "trusted_hash": hex::encode_prefixed(trusted_hash),
        "agents_hash": hex::encode_prefixed(agents_hash),
        "snapshot": snapshot,
        "sig": hex::encode_prefixed(sig.as_bytes())
    })
}

pub(crate) fn signed_wallet_with_seal() -> (Value, Value) {
    let root = PrivateKeySigner::random();
    let owner = WalletOwner::parse(&root.address().to_string()).unwrap();
    let id = [7u8; 16];
    let accounts = [
        (0, owner.as_bytes20()),
        (2, WalletOwner::parse(SUB).unwrap().as_bytes20()),
    ];
    let msg = wallet_accounts_sign_message(&owner, &id, &accounts);
    let sig = root.sign_message_sync(&msg).unwrap();
    let wallet = json!({
        "version": 4, "address": owner, "wallet_id": hex::encode_prefixed(id),
        "active": 2, "accounts": [{"index": 2, "address": SUB}],
        "accounts_sig": hex::encode_prefixed(sig.as_bytes())
    });
    (wallet, seal_for(&root, id, 1))
}

fn signed_wallet() -> Value {
    signed_wallet_with_seal().0
}

#[test]
fn signed_accounts_bind_wallet_and_addresses_but_allow_switch_and_rename() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    fs::create_dir(&dir).unwrap();
    let path = dir.join("wallet.enc");
    let seal_path = dir.join("seal.json");
    let read = |value: &Value| {
        fs::write(&path, value.to_string()).unwrap();
        read_enc_meta(&path)
    };
    let (mut wallet, seal) = signed_wallet_with_seal();
    fs::write(&seal_path, seal.to_string()).unwrap();
    assert_eq!(read(&wallet).unwrap().active.address, SUB);
    wallet["accounts"][0]["label"] = json!("Renamed");
    wallet["active"] = json!(0);
    assert_eq!(read(&wallet).unwrap().accounts[1].label, "Renamed");
    for active in [0, 2] {
        wallet["active"] = json!(active);
        let mut bad = wallet.clone();
        bad["accounts"][0]["address"] = json!(hex::encode_prefixed([3u8; 20]));
        assert!(read(&bad).is_err());
        assert!(active_history_account_in(&dir).is_err());
        for (key, value) in [
            ("accounts_sig", Value::Null),
            ("wallet_id", json!(hex::encode_prefixed([8u8; 16]))),
            ("address", json!(SUB)),
        ] {
            let mut bad = wallet.clone();
            bad[key] = value;
            assert!(read(&bad).is_err());
        }
    }
    // seal.json 이 남아 있으면 v3·최소 fixture로 다운그레이드해도 차단된다.
    wallet["version"] = json!(3);
    wallet["accounts_sig"] = Value::Null;
    wallet["wallet_id"] = Value::Null;
    wallet["active"] = json!(0);
    assert!(read(&wallet).is_err());
    assert!(read(&json!({"address": SUB})).is_err());

    fs::remove_file(&seal_path).unwrap();
    wallet["active"] = json!(2);
    assert!(read(&wallet).is_err());
    wallet["active"] = json!(0);
    assert_eq!(read(&wallet).unwrap().accounts.len(), 1);
    assert!(read(&json!({"address": SUB, "active": 2})).is_err());
    assert!(read(&json!({"address": SUB})).is_ok());
    // v4 또는 wallet_id 보유 지갑은 seal.json 이 누락되면 차단된다.
    assert!(read(&json!({"version": 4, "address": SUB})).is_err());
    assert!(read(&json!({"address": SUB, "wallet_id": hex::encode_prefixed([7u8; 16])})).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn seal_mismatch_corruption_missing_and_invalid_active_block_deposit_address() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    fs::create_dir(&dir).unwrap();
    let enc_path = dir.join("wallet.enc");
    let seal_path = dir.join("seal.json");
    let (wallet, seal) = signed_wallet_with_seal();
    fs::write(&enc_path, wallet.to_string()).unwrap();
    fs::write(&seal_path, seal.to_string()).unwrap();

    // 정상 v4 + seal.json 은 wallet_status 와 active_account 모두 통과한다.
    let st = wallet_status_in(&dir).unwrap();
    assert_eq!(st.address.as_deref(), Some(SUB));
    assert_eq!(st.account, 2);
    assert_eq!(active_account_in(&dir).unwrap().address, SUB);

    // 잘못된 active 는 wallet_status 와 active_account 모두 일관되게 거부한다.
    let mut bad_active = wallet.clone();
    bad_active["active"] = json!(9);
    fs::write(&enc_path, bad_active.to_string()).unwrap();
    assert!(wallet_status_in(&dir).is_err());
    assert!(active_account_in(&dir).is_err());
    fs::write(&enc_path, wallet.to_string()).unwrap();

    // v4 지갑에서 seal.json 이 누락되면 단일 계정(계정 0)이어도 차단한다.
    fs::remove_file(&seal_path).unwrap();
    assert!(wallet_status_in(&dir).is_err());
    assert!(active_account_in(&dir).is_err());
    let mut single_v4 = wallet.clone();
    single_v4["active"] = json!(0);
    single_v4["accounts"] = json!([]);
    single_v4["accounts_sig"] = Value::Null;
    fs::write(&enc_path, single_v4.to_string()).unwrap();
    assert!(wallet_status_in(&dir).is_err());
    assert!(active_account_in(&dir).is_err());

    // seal.json 손상·파싱 불가·서명 무효·owner/wallet_id 불일치·snapshot 변조 모두 차단한다.
    fs::write(&enc_path, wallet.to_string()).unwrap();
    let other_root = PrivateKeySigner::random();
    let other_owner_seal = seal_for(&other_root, [7u8; 16], 1);
    let mut bad_wallet_id_seal = seal.clone();
    bad_wallet_id_seal["wallet_id"] = json!(hex::encode_prefixed([8u8; 16]));
    let mut bad_sig_seal = seal.clone();
    let mut raw_sig =
        hex::decode_to_array::<_, 65>(seal["sig"].as_str().unwrap()).unwrap();
    raw_sig[0] ^= 0xff;
    bad_sig_seal["sig"] = json!(hex::encode_prefixed(raw_sig));
    let mut bad_snapshot_seal = seal.clone();
    bad_snapshot_seal["snapshot"]["settings"]["auto_trusted_only"] = json!(false);
    let mut bad_v_seal = seal.clone();
    bad_v_seal["v"] = json!(2);
    let mut bad_seq_seal = seal.clone();
    bad_seq_seal["seq"] = json!(0);
    for broken in [
        "{broken".to_string(),
        "[]".to_string(),
        other_owner_seal.to_string(),
        bad_wallet_id_seal.to_string(),
        bad_sig_seal.to_string(),
        bad_snapshot_seal.to_string(),
        bad_v_seal.to_string(),
        bad_seq_seal.to_string(),
    ] {
        fs::write(&seal_path, &broken).unwrap();
        assert!(wallet_status_in(&dir).is_err(), "{broken}");
        assert!(active_account_in(&dir).is_err(), "{broken}");
    }

    // seal.json 이 존재하면 wallet.enc 삭제 후 평문 wallet.json 으로의 다운그레이드도 차단한다.
    fs::write(&seal_path, seal.to_string()).unwrap();
    fs::remove_file(&enc_path).unwrap();
    fs::write(dir.join("wallet.json"), json!({"address": SUB}).to_string()).unwrap();
    assert!(wallet_status_in(&dir).is_err());

    // 구형/최소 fixture(version=0, wallet_id=None, seal 없음)는 active=0 만 허용하고 잘못된 active 는 거부한다.
    fs::remove_file(&seal_path).unwrap();
    fs::remove_file(dir.join("wallet.json")).unwrap();
    fs::write(&enc_path, json!({"address": SUB}).to_string()).unwrap();
    assert_eq!(wallet_status_in(&dir).unwrap().address.as_deref(), Some(SUB));
    assert_eq!(active_account_in(&dir).unwrap().address, SUB);
    fs::write(&enc_path, json!({"address": SUB, "active": 3}).to_string()).unwrap();
    assert!(wallet_status_in(&dir).is_err());
    assert!(active_account_in(&dir).is_err());

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn seal_verifies_gui_eip191_golden_vector() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    fs::create_dir(&dir).unwrap();
    let owner = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
    let id: [u8; 16] = std::array::from_fn(|i| i as u8);
    let id_hex = hex::encode_prefixed(id);
    let units = json!({
        "single_usdc": "5000000",
        "daily_usdc": "20000000",
        "single_eth": "10000000000000000",
        "daily_eth": "50000000000000000",
        "auto_approve_usdc": "0",
    });
    let golden = json!({
        "v": 1,
        "owner": owner,
        "wallet_id": id_hex,
        "seq": 1,
        "settings_hash": "0x8bd03ba7875f4685b3a5cc1a073dd10510ec151149ed0b58e9eab113b721fde9",
        "trusted_hash": "0x760a413006c7770c016719a2ec4ca90887ea2f22df4f25256fe568b8fead55a1",
        "agents_hash": "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470",
        "snapshot": {
            "settings": {
                "wallet_owner": owner,
                "chain_id": 8453,
                "rpc_hash": "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470",
                "auto_lock_mins": "30",
                "lock_on_blur": false,
                "auto_trusted_only": true,
                "agent_lookup": true,
                "notify_auto": true,
                "notify_hide_amount": false,
                "limits_by_chain": {
                    "8453": units,
                    "84532": units,
                }
            },
            "trusted": {
                "8453": [],
                "84532": []
            }
        },
        "sig": "0x3867a6ec2bb49fa25ca3d24976fa854c6e998e6d3256baf9065aefccea429f0425fd046aa25a3ba8707e6710817f154706c5f5621fd6df2e17b6d10a0b1ae67c1c"
    });
    fs::write(dir.join("seal.json"), golden.to_string()).unwrap();
    let checksummed = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266";
    fs::write(
        dir.join("wallet.enc"),
        json!({"version": 4, "address": checksummed, "wallet_id": id_hex}).to_string(),
    )
    .unwrap();
    assert_eq!(
        wallet_status_in(&dir).unwrap().address.as_deref(),
        Some(checksummed)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn seal_accepts_agents_registry_and_rejects_invalid_or_tampered_agents() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    fs::create_dir(&dir).unwrap();
    let root = PrivateKeySigner::random();
    let owner = WalletOwner::parse(&root.address().to_string()).unwrap();
    let id = [9u8; 16];
    let id_hex = hex::encode_prefixed(id);
    fs::write(
        dir.join("wallet.enc"),
        json!({"version": 4, "address": owner, "wallet_id": id_hex}).to_string(),
    )
    .unwrap();
    let write_seal = |v: &Value| fs::write(dir.join("seal.json"), v.to_string()).unwrap();

    // 구버전(agents 없음) 통과
    write_seal(&seal_for_with_agents(&root, id, 1, None));
    assert!(wallet_status_in(&dir).is_ok());

    // 공식 5종 + custom-bot + 유효한 mandate_heads 통과
    let mut agents = BTreeMap::new();
    for (i, name) in AGENT_IDS.iter().chain(&["custom-bot"]).enumerate() {
        let mut heads = BTreeMap::new();
        if i == 0 {
            heads.insert(8453, "ab".repeat(32));
            heads.insert(84_532, "01".repeat(32));
        }
        agents.insert(
            (*name).to_string(),
            RegisteredAgent {
                address: format!("0x{:040x}", i + 1),
                registered_at: 1_700_000_000 + i as u64,
                mandate_heads: heads,
            },
        );
    }
    let valid = seal_for_with_agents(&root, id, 2, Some(&agents));
    write_seal(&valid);
    assert!(wallet_status_in(&dir).is_ok());

    // agents 해시·내용 변조 거부
    let mut tampered = valid.clone();
    tampered["snapshot"]["agents"]["cursor"]["registered_at"] = json!(999);
    write_seal(&tampered);
    assert!(wallet_status_in(&dir).is_err());

    let mut bad_hash = valid.clone();
    bad_hash["agents_hash"] =
        json!("0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470");
    write_seal(&bad_hash);
    assert!(wallet_status_in(&dir).is_err());

    // 비객체 agents(null, 배열) 거부
    for bad_shape in [json!(null), json!([])] {
        let mut shaped = valid.clone();
        shaped["snapshot"]["agents"] = bad_shape;
        write_seal(&shaped);
        assert!(wallet_status_in(&dir).is_err());
    }

    // 잘못된 에이전트 ID·상한 초과·비정규 주소·잘못된 mandate_heads는 서명이 맞아도 거부
    let mk_agent = |addr: &str, heads: BTreeMap<u64, String>| RegisteredAgent {
        address: addr.into(),
        registered_at: 1,
        mandate_heads: heads,
    };
    let mut bad_id = BTreeMap::new();
    bad_id.insert("nobody".into(), mk_agent(SUB, BTreeMap::new()));
    let mut bad_custom = BTreeMap::new();
    bad_custom.insert("custom-A".into(), mk_agent(SUB, BTreeMap::new()));
    let mut bad_addr = BTreeMap::new();
    bad_addr.insert(
        "cursor".into(),
        mk_agent("0x222222222222222222222222222222222222222A", BTreeMap::new()),
    );
    let mut bad_chain = BTreeMap::new();
    bad_chain.insert(
        "cursor".into(),
        mk_agent(SUB, BTreeMap::from([(1, "aa".repeat(32))])),
    );
    let mut bad_head = BTreeMap::new();
    bad_head.insert(
        "cursor".into(),
        mk_agent(SUB, BTreeMap::from([(8453, format!("0x{}", "aa".repeat(32)))])),
    );
    let mut too_many = BTreeMap::new();
    for i in 0..=MAX_REGISTERED_AGENTS {
        too_many.insert(
            format!("custom-a{i}"),
            mk_agent(&format!("0x{:040x}", i + 1), BTreeMap::new()),
        );
    }
    for bad_map in [bad_id, bad_custom, bad_addr, bad_chain, bad_head, too_many] {
        write_seal(&seal_for_with_agents(&root, id, 3, Some(&bad_map)));
        assert!(wallet_status_in(&dir).is_err());
    }

    fs::remove_dir_all(dir).unwrap();
}

/// 자율 하루 한도·허용 판매자 쌍을 담은 봉인을 앱과 같은 v2 원상으로 서명한다.
fn seal_v09(
    root: &PrivateKeySigner,
    id: [u8; 16],
    auto_daily: [Option<&str>; 2],
    sellers: Option<[Vec<TrustedSeller>; 2]>,
) -> Value {
    use alloy::primitives::keccak256;
    let mut seal = seal_for(root, id, 1);
    let owner = WalletOwner::parse(&root.address().to_string()).unwrap();
    let u = ("5000000", "20000000", "10000000000000000", "50000000000000000", "0");
    let base = (
        &owner,
        8453u64,
        keccak256(""),
        "30",
        false,
        true,
        true,
        true,
        false,
        [
            (8453u64, u.0, u.1, u.2, u.3, u.4),
            (84_532u64, u.0, u.1, u.2, u.3, u.4),
        ],
    );
    let daily = auto_daily.map(|d| d.map(String::from));
    let settings_hash = if daily.iter().all(Option::is_none) {
        keccak256(serde_json::to_vec(&base).unwrap())
    } else {
        keccak256(serde_json::to_vec(&("settings-v2", base, &daily)).unwrap())
    };
    let empty = Vec::<String>::new();
    let trusted = [(8453u64, &empty), (84_532u64, &empty)];
    let trusted_hash = match &sellers {
        None => keccak256(serde_json::to_vec(&trusted).unwrap()),
        Some([main, test]) => keccak256(
            serde_json::to_vec(&(
                "trusted-v2",
                trusted,
                [(8453u64, main), (84_532u64, test)],
            ))
            .unwrap(),
        ),
    };
    for (key, d) in ["8453", "84532"].iter().zip(&daily) {
        if let Some(d) = d {
            seal["snapshot"]["settings"]["limits_by_chain"][key]["auto_daily_usdc"] = json!(d);
        }
    }
    if let Some([main, test]) = &sellers {
        seal["snapshot"]["trusted_sellers"] = json!({"8453": main, "84532": test});
    }
    let agents_hash = keccak256(agents_hash_preimage(None));
    let mut msg = [0u8; 163];
    msg[..22].copy_from_slice(b"Kura/settings-seal/v1\0");
    msg[22] = 1;
    msg[23..43].copy_from_slice(&owner.as_bytes20());
    msg[43..59].copy_from_slice(&id);
    msg[59..67].copy_from_slice(&1u64.to_be_bytes());
    msg[67..99].copy_from_slice(settings_hash.as_slice());
    msg[99..131].copy_from_slice(trusted_hash.as_slice());
    msg[131..].copy_from_slice(agents_hash.as_slice());
    let sig = root.sign_message_sync(&msg).unwrap();
    seal["settings_hash"] = json!(hex::encode_prefixed(settings_hash));
    seal["trusted_hash"] = json!(hex::encode_prefixed(trusted_hash));
    seal["sig"] = json!(hex::encode_prefixed(sig.as_bytes()));
    seal
}

#[test]
fn seal_accepts_v09_autopay_fields_and_rejects_noncanonical_or_tampered_ones() {
    let dir = std::env::temp_dir().join(crate::payment::new_id());
    fs::create_dir(&dir).unwrap();
    let root = PrivateKeySigner::random();
    let owner = WalletOwner::parse(&root.address().to_string()).unwrap();
    let id = [5u8; 16];
    fs::write(
        dir.join("wallet.enc"),
        json!({"version": 4, "address": owner, "wallet_id": hex::encode_prefixed(id)}).to_string(),
    )
    .unwrap();
    let ok = |v: &Value| {
        fs::write(dir.join("seal.json"), v.to_string()).unwrap();
        wallet_status_in(&dir).is_ok()
    };
    let pair = |origin: &str, pay: &str| TrustedSeller::normalize(origin, pay).unwrap();
    let a = pair("https://a.example", SUB);
    let b = pair("https://b.example:8443", SUB);

    // v0.8 봉인은 새 필드 없이 그대로 통과하고, 빈 v0.9 입력은 v0.8과 같은 바이트를 만든다.
    let legacy = seal_for(&root, id, 1);
    assert!(ok(&legacy));
    assert_eq!(seal_v09(&root, id, [None, None], None), legacy);
    let full = seal_v09(
        &root,
        id,
        [Some("3000000"), None],
        Some([vec![a.clone(), b.clone()], vec![]]),
    );
    assert!(ok(&full));
    assert!(ok(&seal_v09(&root, id, [None, Some("1")], None)));
    assert!(ok(&seal_v09(&root, id, [None, None], Some([vec![], vec![a.clone()]]))));

    // 서명이 맞아도 비정규 형식은 거부한다.
    for bad in [
        seal_v09(&root, id, [Some("0"), None], None),
        seal_v09(&root, id, [Some("03"), None], None),
        seal_v09(&root, id, [None, None], Some([vec![], vec![]])),
        seal_v09(&root, id, [None, None], Some([vec![b.clone(), a.clone()], vec![]])),
        seal_v09(&root, id, [None, None], Some([vec![a.clone(), a.clone()], vec![]])),
        seal_v09(
            &root,
            id,
            [None, None],
            Some([
                vec![TrustedSeller {
                    origin: "https://A.example".into(),
                    pay_to: SUB.into(),
                }],
                vec![],
            ]),
        ),
        seal_v09(
            &root,
            id,
            [None, None],
            Some([
                vec![TrustedSeller {
                    origin: "https://xn--80ak6aa92e.com".into(),
                    pay_to: SUB.into(),
                }],
                vec![],
            ]),
        ),
    ] {
        assert!(!ok(&bad), "{bad}");
    }

    // 내용·해시 변조와 배열 모양 위장은 거부한다.
    let mut moved = full.clone();
    moved["snapshot"]["trusted_sellers"]["8453"][0]["pay_to"] =
        json!("0x3333333333333333333333333333333333333333");
    assert!(!ok(&moved));
    let mut raised = full.clone();
    raised["snapshot"]["settings"]["limits_by_chain"]["8453"]["auto_daily_usdc"] = json!("9000000");
    assert!(!ok(&raised));
    let mut dropped = full.clone();
    dropped["snapshot"]
        .as_object_mut()
        .unwrap()
        .remove("trusted_sellers");
    assert!(!ok(&dropped));
    for shape in [
        json!(null),
        json!([]),
        json!({"8453": {}, "84532": []}),
        json!({"8453": [["https://a.example", SUB]], "84532": []}),
    ] {
        let mut shaped = full.clone();
        shaped["snapshot"]["trusted_sellers"] = shape;
        assert!(!ok(&shaped));
    }
    let mut extra = full.clone();
    extra["snapshot"]["trusted_sellers"]["8453"][0]["note"] = json!("x");
    assert!(!ok(&extra));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn account_signature_requires_legacy_v_and_low_s() {
    let mut wallet = signed_wallet();
    let raw = hex::decode_to_array::<_, 65>(wallet["accounts_sig"].as_str().unwrap()).unwrap();
    let mut parity = raw;
    parity[64] -= 27;
    let mut high = raw;
    let order = U256::from_str_radix(
        "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141",
        16,
    )
    .unwrap();
    let s = U256::from_be_slice(&raw[32..64]);
    high[32..64].copy_from_slice(&(order - s).to_be_bytes::<32>());
    high[64] = 55 - raw[64];
    for invalid in [parity, high] {
        wallet["accounts_sig"] = json!(hex::encode_prefixed(invalid));
        let meta: EncMeta = serde_json::from_value(wallet.clone()).unwrap();
        assert!(meta.verified_accounts().is_err());
    }
}

/// RPC 체인 ID가 대상 체인과 다르면 에러를 반환한다.
#[test]
fn balance_refuses_other_chain_rpc() {
    assert!(rpc_chain_matches(84_532, 84_532).is_ok());
    assert!(rpc_chain_matches(8453, 8453).is_ok());
    assert!(rpc_chain_matches(8453, 84_532).is_err());
    assert!(rpc_chain_matches(1, 8453).is_err());
}

/// `EncMeta`는 `wallet.enc`에서 공개 필드만 역직렬화하고 암호문 필드는 무시한다.
#[test]
fn enc_meta_reads_address_and_ignores_secrets() {
    let json = r#"{
        "version": 2,
        "address": "0x8b7ba5077d261739f5FeBB31B10167671e590161",
        "salt": "c2FsdA==",
        "nonce": "bm9uY2U=",
        "ciphertext": "c2VjcmV0LW1uZW1vbmlj",
        "backed_up": true
    }"#;
    let m: EncMeta = serde_json::from_str(json).unwrap();
    assert_eq!(m.address, "0x8b7ba5077d261739f5FeBB31B10167671e590161");
    assert!(m.backed_up);
}

/// 계정 0은 최상위 주소를 사용하고 목록에 없는 활성 인덱스는 거부한다.
#[test]
fn enc_meta_accounts_normalize_like_gui() {
    let legacy: EncMeta = serde_json::from_str(
        r#"{"version":3,"address":"0xAbc","salt":"x","nonce":"y","ciphertext":"z"}"#,
    )
    .unwrap();
    let (list, active) = legacy.verified_accounts().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].address, "0xAbc");
    assert_eq!(active.index, 0);

    let mut m: EncMeta = serde_json::from_value(signed_wallet()).unwrap();
    m.accounts.push(Account {
        index: 0,
        address: "0xStale".into(),
        label: "Root".into(),
    });
    let (list, active) = m.verified_accounts().unwrap();
    assert_eq!(list.iter().map(|a| a.index).collect::<Vec<_>>(), vec![0, 2]);
    assert_eq!(list[0].address, m.address);
    assert_eq!(list[0].label, "Root");
    assert_eq!(active.index, 2);
    m.active = 9;
    assert!(m.verified_accounts().is_err());
}

/// 지갑 부재·손상·빈 주소에서는 빈 소유자 폴백 없이 오류를 반환하고,
/// 평문/암호화 지갑 모두 활성 계정 주소로만 내역을 필터링한다.
#[test]
fn read_history_requires_verified_owner_and_filters_by_account() {
    let dir = std::env::temp_dir().join(format!("kura-mcp-hist-owner-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let cf = |name: &str| format!("{name}.json");

    // 이전 지갑 내역이 남아 있어도 지갑 파일이 없으면 조회를 거절한다(빈 소유자 누출 방지).
    fs::write(
        dir.join("history.json"),
        r#"[
          {"ts":1,"token":"USDC","to":"0xto","amount":"1","status":"sent","detail":"0x1","from":"0xOLD"},
          {"ts":2,"token":"USDC","to":"0xto","amount":"2","status":"sent","detail":"0x2","from":"0xLEGACY"}
        ]"#,
    )
    .unwrap();
    assert!(read_history_in(&dir, cf, 20).is_err());

    // 구 평문 지갑(wallet.json)은 명시적 주소로만 필터링한다.
    fs::write(dir.join("wallet.json"), r#"{"address":"0xLEGACY"}"#).unwrap();
    let legacy_list = read_history_in(&dir, cf, 20).unwrap();
    assert_eq!(legacy_list.len(), 1);
    assert_eq!(legacy_list[0].amount, "2");

    // 빈 주소 지갑은 거절한다.
    fs::write(dir.join("wallet.json"), r#"{"address":"   "}"#).unwrap();
    assert!(read_history_in(&dir, cf, 20).is_err());

    // 손상된 wallet.enc 는 평문 지갑이나 계정 0으로 폴백하지 않고 거절한다.
    fs::write(dir.join("wallet.enc"), "{broken").unwrap();
    assert!(read_history_in(&dir, cf, 20).is_err());

    // 정상 wallet.enc + seal.json 의 활성 계정(인덱스 2)만 해당 파일과 주소로 조회한다.
    let (wallet, seal) = signed_wallet_with_seal();
    fs::write(dir.join("wallet.enc"), wallet.to_string()).unwrap();
    fs::write(dir.join("seal.json"), seal.to_string()).unwrap();
    let history = json!([
        {"ts":3,"token":"USDC","to":"0xto","amount":"3","status":"sent","detail":"0x3","from":wallet["address"]},
        {"ts":4,"token":"USDC","to":"0xto","amount":"4","status":"sent","detail":"0x4","from":SUB}
    ]);
    fs::write(dir.join("history-a2.json"), history.to_string()).unwrap();
    let enc_list = read_history_in(&dir, cf, 20).unwrap();
    assert_eq!(enc_list.len(), 1);
    assert_eq!(enc_list[0].amount, "4");

    let _ = fs::remove_dir_all(&dir);
}

/// `backed_up`이 없는 구버전 `wallet.enc`는 기본값 `false`로 로드된다.
#[test]
fn enc_meta_defaults_backed_up_false() {
    let json = r#"{"version":2,"address":"0xabc","salt":"x","nonce":"y","ciphertext":"z"}"#;
    let m: EncMeta = serde_json::from_str(json).unwrap();
    assert!(!m.backed_up);
}

/// 평문 지갑 역직렬화 시 니모닉 필드를 무시하고 주소만 읽는다.
#[test]
fn legacy_meta_reads_only_address() {
    let json = r#"{"mnemonic":"word1 word2 ...","address":"0xdef"}"#;
    let m: LegacyMeta = serde_json::from_str(json).unwrap();
    assert_eq!(m.address, "0xdef");
}

/// 내역 `detail`의 URL과 API 키가 `[RPC]`로 마스킹되는지 검증한다.
#[test]
fn read_history_redacts_detail() {
    let e = HistoryEntry {
        ts: 1,
        token: "ETH".into(),
        to: "0xabc".into(),
        amount: "0".into(),
        status: "failed".into(),
        detail: "RPC 연결 실패: https://base.alchemy.com/v2/LEAKEDKEY".into(),
        settle_tx: String::new(),
        ..Default::default()
    };
    let red = redact_urls(&e.detail);
    assert!(!red.contains("LEAKEDKEY"), "{red}");
    assert_eq!(red, "RPC 연결 실패: [RPC]");
}

/// 신규 홈은 `~/.kura`, 기존 `~/.jigap` 지갑이 있는 홈은 `~/.jigap`으로 해석되는지 격리 프로세스에서 검증한다.
#[test]
fn data_dir_resolves_kura_for_new_and_jigap_for_legacy_home() {
    const MARKER: &str = "KURA_WALLET_DIR_TEST_HOME";
    if let Some(home) = std::env::var_os(MARKER) {
        let home = PathBuf::from(home);
        assert_eq!(data_dir().unwrap(), home.join(".kura"));
        fs::create_dir_all(home.join(".jigap")).unwrap();
        fs::write(home.join(".jigap/wallet.enc"), "{}").unwrap();
        assert_eq!(data_dir().unwrap(), home.join(".jigap"));
        fs::create_dir_all(home.join(".kura")).unwrap();
        assert_eq!(data_dir().unwrap(), home.join(".jigap"));
        fs::write(home.join(".kura/wallet.enc"), "{}").unwrap();
        assert_eq!(data_dir().unwrap(), home.join(".kura"));
        return;
    }
    let home = std::env::temp_dir().join(format!(
        "kura-mcp-datadir-{}-{}",
        std::process::id(),
        crate::payment::new_id()
    ));
    fs::create_dir_all(&home).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env("HOME", &home)
        .env("KURA_TEST_HOME", &home)
        .env(MARKER, &home)
        .output()
        .unwrap();
    let ran = home.join(".kura/wallet.enc").exists();
    let _ = fs::remove_dir_all(&home);
    assert!(
        ran && out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
