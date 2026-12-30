use super::abi::{decode_revert_error, encode_with_suffix, verify_calldata_matches, VAULT_ERRORS};
use super::calldata::encode_owner_calldata;
use super::intent::{NormalizedVaultIntent, Withdraw};
use super::prepare::verify_envelope;
use super::storage::{self, VaultRecord, MAX_VAULT_FILE_BYTES};
use super::*;
use crate::chain::{BASE_MAINNET, BASE_SEPOLIA};
use crate::policy::WalletOwner;
use alloy::network::{eip2718::Encodable2718, EthereumWallet, NetworkTransactionBuilder};
use alloy::primitives::{keccak256, Address, U256};
use alloy::rpc::types::{AccessList, AccessListItem, TransactionRequest};
use alloy::signers::local::PrivateKeySigner;
use kura_shared::erc8021::{decode_schema0_suffix, KURA_BUILDER_CODE, KURA_DATA_SUFFIX_LEN};

const VAULT: &str = "0x5555555555555555555555555555555555555555";
const SPENDER: &str = "0x6666666666666666666666666666666666666666";
const DEST: &str = "0x7777777777777777777777777777777777777777";
const TOKEN: &str = "0x8888888888888888888888888888888888888888";
const SALT: &str = "0x0000000000000000000000000000000000000000000000000000000000000001";

pub(super) fn policy_input() -> VaultPolicyInput {
    VaultPolicyInput {
        spender: SPENDER.into(),
        destination: DEST.into(),
        per_tx_limit_usdc: "1".into(),
        period_limit_usdc: "5".into(),
        period_duration_secs: 86_400,
        valid_until: None,
    }
}

fn actions() -> Vec<(VaultAction, &'static str)> {
    let v = || VAULT.to_string();
    vec![
        (
            VaultAction::CreateVault {
                owner: SPENDER.into(),
                policy: policy_input(),
                salt: SALT.into(),
            },
            "createVault(address,(address,uint64,address,uint64,uint128,uint128),bytes32)",
        ),
        (
            VaultAction::Deposit {
                vault: v(),
                amount_usdc: "1.5".into(),
            },
            "transfer(address,uint256)",
        ),
        (
            VaultAction::Pull {
                vault: v(),
                amount_usdc: "0.25".into(),
            },
            "pull(uint256)",
        ),
        (
            VaultAction::SetPolicy {
                vault: v(),
                policy: policy_input(),
            },
            "setPolicy((address,uint64,address,uint64,uint128,uint128))",
        ),
        (VaultAction::Pause { vault: v() }, "pause()"),
        (VaultAction::Unpause { vault: v() }, "unpause()"),
        (
            VaultAction::EmergencyWithdraw {
                vault: v(),
                asset: WithdrawAsset::Eth,
                to: DEST.into(),
                amount: "0.5".into(),
            },
            "emergencyWithdraw(address,address,uint256)",
        ),
    ]
}

fn parse(action: &VaultAction) -> Result<NormalizedVaultIntent, &'static str> {
    NormalizedVaultIntent::parse(action, BASE_SEPOLIA).map_err(|e| e.code)
}

// 7종 작업의 선택자·인자 인코딩과 끝 29바이트 Kura 접미사를 검증한다.
#[test]
fn seven_actions_encode_with_selector_and_erc8021_suffix() {
    for (action, signature) in actions() {
        let intent = parse(&action).unwrap();
        let raw = intent.raw_abi(BASE_SEPOLIA);
        assert_eq!(raw[..4], keccak256(signature)[..4], "{signature}");
        let data = encode_with_suffix(raw.clone());
        assert_eq!(data.len(), raw.len() + KURA_DATA_SUFFIX_LEN);
        assert_eq!(KURA_DATA_SUFFIX_LEN, 29);
        let decoded = decode_schema0_suffix(&data).unwrap();
        assert_eq!(decoded.payload, &raw[..]);
        assert_eq!(decoded.codes, vec![KURA_BUILDER_CODE]);
        assert_eq!(KURA_BUILDER_CODE, "bc_gdvtjrbf");
        assert!(verify_calldata_matches(&data, &raw));
        assert!(!verify_calldata_matches(&raw, &raw));
        assert_eq!(intent.kind(), action.kind());
    }
    let deposit = parse(&actions()[1].0).unwrap();
    assert_eq!(deposit.target(BASE_SEPOLIA, Address::ZERO), BASE_SEPOLIA.usdc_address);
    let raw = deposit.raw_abi(BASE_SEPOLIA);
    assert_eq!(raw[4 + 12..36], VAULT.parse::<Address>().unwrap()[..]);
    assert_eq!(U256::from_be_slice(&raw[36..68]), U256::from(1_500_000));
}

fn screaming(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

// 19종 커스텀 오류 선택자를 고정 코드와 문구로 해석하고, 그 밖의 데이터는 해석하지 않는다.
#[test]
fn nineteen_custom_errors_map_to_fixed_codes() {
    let names = [
        "AlreadyInitialized", "NotOwner", "NotPendingOwner", "NotSpender", "ZeroAddress",
        "ZeroAmount", "InvalidToken", "InvalidDestination", "InvalidPeriodDuration",
        "InvalidLimits", "VaultPaused", "AlreadyPaused", "NotPaused", "SessionExpired",
        "ExceedsPerTxLimit", "ExceedsPeriodLimit", "Reentrancy", "EthTransferFailed",
        "NoPendingOwner",
    ];
    assert_eq!(VAULT_ERRORS.len(), names.len());
    for (name, (selector, code)) in names.iter().zip(VAULT_ERRORS) {
        let expected = &keccak256(format!("{name}()"))[..4];
        assert_eq!(selector, expected, "{name}");
        assert_eq!(code, screaming(name));
        let (decoded, detail) = decode_revert_error(expected).unwrap();
        assert_eq!(decoded, code);
        assert!(!detail.is_empty() && !detail.contains("0x"));
        let mut padded = expected.to_vec();
        padded.push(0);
        assert!(decode_revert_error(&padded).is_none());
    }
    assert!(decode_revert_error(&[0xde, 0xad, 0xbe, 0xef]).is_none());
    assert!(decode_revert_error(&[]).is_none());
}

fn with_policy(edit: impl FnOnce(&mut VaultPolicyInput)) -> VaultAction {
    let mut policy = policy_input();
    edit(&mut policy);
    VaultAction::SetPolicy {
        vault: VAULT.into(),
        policy,
    }
}

// 컨트랙트 정책 규칙과 금액·주소·식별값 경계를 서명 전에 거부한다.
#[test]
fn domain_invariants_reject_boundaries_before_signing() {
    let cases: Vec<(VaultAction, &str)> = vec![
        (with_policy(|p| p.per_tx_limit_usdc = "6".into()), "INVALID_LIMITS"),
        (with_policy(|p| p.period_limit_usdc = "-1".into()), "INVALID_LIMITS"),
        (with_policy(|p| p.per_tx_limit_usdc = "0.0000001".into()), "INVALID_LIMITS"),
        (with_policy(|p| p.period_duration_secs = 0), "INVALID_PERIOD_DURATION"),
        (with_policy(|p| p.period_duration_secs = 365 * 86_400 + 1), "INVALID_PERIOD_DURATION"),
        (with_policy(|p| p.valid_until = Some(0)), "INVALID_EXPIRY"),
        (with_policy(|p| p.destination = VAULT.into()), "INVALID_DESTINATION"),
        (with_policy(|p| p.spender = format!("0x{}", "0".repeat(40))), "INVALID_ADDRESS"),
        (with_policy(|p| p.destination = "0x1234".into()), "INVALID_ADDRESS"),
        (
            VaultAction::Deposit { vault: VAULT.into(), amount_usdc: "0".into() },
            "ZERO_AMOUNT",
        ),
        (
            VaultAction::Pull { vault: VAULT.into(), amount_usdc: "abc".into() },
            "INVALID_AMOUNT",
        ),
        (
            VaultAction::Pause { vault: format!("0x{}", "0".repeat(40)) },
            "INVALID_ADDRESS",
        ),
        (
            VaultAction::CreateVault { owner: SPENDER.into(), policy: policy_input(), salt: "0x01".into() },
            "INVALID_SALT",
        ),
        (
            VaultAction::EmergencyWithdraw {
                vault: VAULT.into(), asset: WithdrawAsset::Usdc, to: VAULT.into(), amount: "1".into(),
            },
            "INVALID_DESTINATION",
        ),
        (
            VaultAction::EmergencyWithdraw {
                vault: VAULT.into(),
                asset: WithdrawAsset::Erc20 { token_address: format!("{:#x}", BASE_SEPOLIA.usdc_address) },
                to: DEST.into(),
                amount: "1".into(),
            },
            "INVALID_TOKEN",
        ),
    ];
    for (action, code) in cases {
        assert_eq!(parse(&action).unwrap_err(), code, "{action:?}");
    }
    for amount in ["1.5", "", " 1", "-1", "0", "1e3"] {
        let action = VaultAction::EmergencyWithdraw {
            vault: VAULT.into(),
            asset: WithdrawAsset::Erc20 { token_address: TOKEN.into() },
            to: DEST.into(),
            amount: amount.into(),
        };
        assert!(parse(&action).is_err(), "{amount}");
    }
    let erc20 = VaultAction::EmergencyWithdraw {
        vault: VAULT.into(),
        asset: WithdrawAsset::Erc20 { token_address: TOKEN.into() },
        to: DEST.into(),
        amount: "123456789".into(),
    };
    let NormalizedVaultIntent::EmergencyWithdraw { asset, amount, .. } = parse(&erc20).unwrap() else {
        panic!("withdraw");
    };
    assert_eq!(asset, Withdraw::Erc20(TOKEN.parse().unwrap()));
    assert_eq!(amount, U256::from(123_456_789u64));
    let NormalizedVaultIntent::SetPolicy { policy, .. } = parse(&with_policy(|_| {})).unwrap() else {
        panic!("policy");
    };
    assert_eq!(policy.validUntil, u64::MAX);
    assert_eq!((policy.perTxLimit, policy.periodLimit), (1_000_000, 5_000_000));
    let edge = with_policy(|p| {
        p.period_duration_secs = 365 * 86_400;
        p.valid_until = Some(1);
        p.per_tx_limit_usdc = "5".into();
    });
    let NormalizedVaultIntent::SetPolicy { policy, .. } = parse(&edge).unwrap() else {
        panic!("policy");
    };
    assert_eq!((policy.validUntil, policy.periodDuration), (1, 365 * 86_400));
    // 컨트랙트와 동일하게 0 한도(인출 동결) 정책을 허용한다.
    let zero_cap = with_policy(|p| {
        p.per_tx_limit_usdc = "0".into();
        p.period_limit_usdc = "0".into();
    });
    let NormalizedVaultIntent::SetPolicy { policy, .. } = parse(&zero_cap).unwrap() else {
        panic!("zero_cap");
    };
    assert_eq!((policy.perTxLimit, policy.periodLimit), (0, 0));
}

// 입력 JSON 은 알 수 없는 필드와 종류를 받지 않으며, 필드는 일관된 camelCase 를 쓴다.
#[test]
fn action_json_is_strict() {
    let ok: VaultAction = serde_json::from_str(
        r#"{"kind":"emergency_withdraw","vault":"0x5555555555555555555555555555555555555555",
            "asset":{"kind":"erc20","tokenAddress":"0x8888888888888888888888888888888888888888"},
            "to":"0x7777777777777777777777777777777777777777","amount":"1"}"#,
    )
    .unwrap();
    assert!(matches!(ok, VaultAction::EmergencyWithdraw { .. }));
    let dep: VaultAction = serde_json::from_str(
        r#"{"kind":"deposit","vault":"0x5555555555555555555555555555555555555555","amountUsdc":"1.25"}"#,
    )
    .unwrap();
    assert!(matches!(dep, VaultAction::Deposit { .. }));
    for bad in [
        r#"{"kind":"pause","vault":"0x5555555555555555555555555555555555555555","extra":1}"#,
        r#"{"kind":"transfer_ownership","vault":"0x5555555555555555555555555555555555555555"}"#,
        r#"{"kind":"deposit","vault":"0x55","amountUsdc":"1","to":"x"}"#,
        r#"{"kind":"deposit","vault":"0x55","amount_usdc":"1"}"#,
    ] {
        assert!(serde_json::from_str::<VaultAction>(bad).is_err(), "{bad}");
    }
    let policy = r#"{"spender":"a","destination":"b","perTxLimitUsdc":"1","periodLimitUsdc":"1",
        "periodDurationSecs":1,"validUntil":null,"owner":"c"}"#;
    assert!(serde_json::from_str::<VaultPolicyInput>(policy).is_err());
}

fn owner(byte: u8) -> WalletOwner {
    WalletOwner::parse(&format!("0x{}", format!("{byte:02x}").repeat(20))).unwrap()
}

fn record(byte: u8) -> VaultRecord {
    VaultRecord::new(Address::repeat_byte(byte), BASE_SEPOLIA.vault_factory.unwrap(), 7)
}

// 소유자·체인별로 분리 저장하고, 기존 연결은 자동 저장으로 덮어쓰지 않는다.
#[test]
fn vault_file_isolates_owners_and_chains_atomically() {
    let dir = crate::store::test_dir::use_temp("vault-file");
    let (a, b) = (owner(0x11), owner(0x22));
    let sepolia = BASE_SEPOLIA.chain_id;
    assert_eq!(storage::load_record(&a, sepolia).unwrap(), None);
    storage::save_record(&a, sepolia, record(0x55)).unwrap();
    storage::save_record(&a, BASE_MAINNET.chain_id, record(0x56)).unwrap();
    assert!(storage::save_if_empty(&b, sepolia, record(0x57)).unwrap());
    assert!(!storage::save_if_empty(&a, sepolia, record(0x58)).unwrap());
    assert_eq!(storage::load_record(&a, sepolia).unwrap(), Some(record(0x55)));
    assert_eq!(storage::load_record(&a, BASE_MAINNET.chain_id).unwrap(), Some(record(0x56)));
    assert_eq!(storage::load_record(&b, sepolia).unwrap(), Some(record(0x57)));
    assert_eq!(storage::load_record(&b, BASE_MAINNET.chain_id).unwrap(), None);
    assert!(storage::remove_record(&a, sepolia).unwrap());
    assert!(!storage::remove_record(&a, sepolia).unwrap());
    assert_eq!(storage::load_record(&a, sepolia).unwrap(), None);
    assert_eq!(storage::load_record(&b, sepolia).unwrap(), Some(record(0x57)));
    // pending deploy_tx 저장 후 clear_deploy_tx 로 확정 승격된다.
    let pending = VaultRecord::new_pending(
        Address::repeat_byte(0x59),
        BASE_SEPOLIA.vault_factory.unwrap(),
        9,
        alloy::primitives::B256::repeat_byte(0xab),
    );
    storage::save_record(&a, sepolia, pending).unwrap();
    assert!(storage::load_record(&a, sepolia).unwrap().unwrap().deploy_tx.is_some());
    assert!(storage::clear_deploy_tx(&a, sepolia, Address::repeat_byte(0x59)).unwrap());
    assert!(storage::load_record(&a, sepolia).unwrap().unwrap().deploy_tx.is_none());
    assert!(!storage::clear_deploy_tx(&a, sepolia, Address::repeat_byte(0x59)).unwrap());
    assert!(storage::remove_record(&a, sepolia).unwrap());
    let names: Vec<_> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec!["vault.json".to_string()]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(storage::file_path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

// 손상·변조된 파일은 빈 상태로 바꾸지 않고 오류로 멈추며, 쓰기도 덮어쓰지 않는다.
#[test]
fn vault_file_fails_closed_on_damage() {
    let _dir = crate::store::test_dir::use_temp("vault-damage");
    let a = owner(0xab);
    let path = storage::file_path();
    let factory = format!("{:#x}", BASE_SEPOLIA.vault_factory.unwrap());
    let vault = "0x5aaeb6053f3e94c9b9a09f33669435e7ef1beaed".to_string();
    let body = |v: u8, owner: &str, chain: &str, address: &str, extra: &str| {
        format!(
            r#"{{"v":{v},"by_owner":{{"{owner}":{{"{chain}":{{"address":"{address}","factory":"{factory}","connected_at":1{extra}}}}}}}}}"#
        )
    };
    let good = body(1, a.as_str(), "84532", &vault, "");
    std::fs::write(&path, &good).unwrap();
    assert!(storage::load_record(&a, 84_532).unwrap().is_some());
    let upper_owner = a.as_str().replace("0x", "0X").to_ascii_uppercase().replacen("0X", "0x", 1);
    let checksum = vault.parse::<Address>().unwrap().to_string();
    assert!(checksum != vault && upper_owner != a.as_str());
    let duplicate = format!(
        r#"{{"v":1,"by_owner":{{"{o}":{{}},"{o}":{{}}}}}}"#,
        o = a.as_str()
    );
    let broken = [
        body(2, a.as_str(), "84532", &vault, ""),
        body(1, a.as_str(), "84532", &vault, r#","note":"x""#),
        body(1, a.as_str(), "1", &vault, ""),
        body(1, a.as_str(), "084532", &vault, ""),
        body(1, &upper_owner, "84532", &vault, ""),
        body(1, a.as_str(), "84532", &checksum, ""),
        body(1, a.as_str(), "84532", &format!("0x{}", "0".repeat(40)), ""),
        body(1, a.as_str(), "84532", &vault, r#","deploy_tx":"0x1234""#),
        body(1, a.as_str(), "84532", &vault, &format!(r#","deploy_tx":"0x{}""#, "0".repeat(64))),
        body(1, a.as_str(), "84532", &vault, &format!(r#","deploy_tx":"0x{}""#, "AB".repeat(32))),
        duplicate,
        r#"{"v":1,"by_owner":{}, "extra":true}"#.into(),
        "{not json".into(),
        format!("{}{}", good, " ".repeat(MAX_VAULT_FILE_BYTES)),
    ];
    for raw in broken {
        std::fs::write(&path, &raw).unwrap();
        assert!(storage::load_record(&a, 84_532).is_err(), "{}", &raw[..raw.len().min(120)]);
        assert!(storage::save_record(&a, 84_532, record(0x55)).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(storage::load_record(&a, 84_532).is_err());
    std::fs::remove_dir(&path).unwrap();
    #[cfg(unix)]
    {
        let target = path.with_file_name("elsewhere.json");
        std::fs::write(&target, &good).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(storage::load_record(&a, 84_532).is_err());
        assert!(storage::save_record(&a, 84_532, record(0x56)).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), good);
    }
}

fn unsigned(intent: &NormalizedVaultIntent, from: Address) -> (TransactionRequest, Address, Vec<u8>) {
    let factory = BASE_SEPOLIA.vault_factory.unwrap();
    let raw = intent.raw_abi(BASE_SEPOLIA);
    let target = intent.target(BASE_SEPOLIA, factory);
    let mut tx = TransactionRequest::default()
        .from(from)
        .to(target)
        .value(U256::ZERO)
        .input(encode_with_suffix(raw.clone()).into())
        .nonce(3)
        .gas_limit(90_000)
        .max_fee_per_gas(30)
        .max_priority_fee_per_gas(2);
    tx.chain_id = Some(BASE_SEPOLIA.chain_id);
    (tx, target, raw)
}

async fn sign(signer: &PrivateKeySigner, tx: TransactionRequest) -> Vec<u8> {
    let wallet = EthereumWallet::from(signer.clone());
    tx.build(&wallet).await.unwrap().encoded_2718()
}

// 7종 정상 서명은 통과하고 접미사·체인·대상·금액·accessList·꼬리 바이트·서명 키 변조는 모두 거부한다.
#[tokio::test]
async fn verify_envelope_accepts_exact_signatures_and_rejects_tampering() {
    let signer = PrivateKeySigner::random();
    let other = PrivateKeySigner::random();
    let from = signer.address();
    for (action, _) in actions() {
        let intent = parse(&action).unwrap();
        let (tx, target, raw) = unsigned(&intent, from);
        let good = sign(&signer, tx.clone()).await;
        let envelope = verify_envelope(&good, &tx, target, &raw).unwrap();
        assert_eq!(envelope.encoded_2718(), good);
        let rejected = |raw_tx: Vec<u8>, request: TransactionRequest| {
            let (target, raw) = (target, raw.clone());
            async move {
                assert_eq!(
                    verify_envelope(&raw_tx, &request, target, &raw).unwrap_err(),
                    crate::simulate::SimError::INVALID_TX
                );
            }
        };
        let mut no_suffix = tx.clone();
        no_suffix.input = raw.clone().into();
        rejected(sign(&signer, no_suffix.clone()).await, no_suffix).await;
        let mut bad_suffix = encode_with_suffix(raw.clone());
        *bad_suffix.last_mut().unwrap() ^= 1;
        let mut tampered = tx.clone();
        tampered.input = bad_suffix.into();
        rejected(sign(&signer, tampered.clone()).await, tampered).await;
        let mut doubled = tx.clone();
        doubled.input = encode_with_suffix(encode_with_suffix(raw.clone())).into();
        rejected(sign(&signer, doubled.clone()).await, doubled).await;
        let mut chain = tx.clone();
        chain.chain_id = Some(1);
        rejected(sign(&signer, chain.clone()).await, chain.clone()).await;
        rejected(sign(&signer, chain).await, tx.clone()).await;
        let mut mainnet = tx.clone();
        mainnet.chain_id = Some(BASE_MAINNET.chain_id);
        rejected(sign(&signer, mainnet.clone()).await, mainnet).await;
        let elsewhere = tx.clone().to(Address::repeat_byte(0x99));
        rejected(sign(&signer, elsewhere.clone()).await, elsewhere).await;
        let valued = tx.clone().value(U256::ONE);
        rejected(sign(&signer, valued.clone()).await, valued).await;
        let mut listed = tx.clone();
        listed.access_list = Some(AccessList(vec![AccessListItem {
            address: target,
            storage_keys: vec![],
        }]));
        rejected(sign(&signer, listed.clone()).await, listed).await;
        let mut trailing = good.clone();
        trailing.push(0);
        rejected(trailing, tx.clone()).await;
        let foreign = tx.clone().from(other.address());
        rejected(sign(&other, foreign).await, tx.clone()).await;
        let bumped = tx.clone().nonce(4);
        rejected(sign(&signer, bumped).await, tx.clone()).await;
    }
}

// 소유자 콜데이터는 순수 ABI 와 접미사 부착본을 함께 내고 관리 작업만 만든다.
#[test]
fn owner_calldata_is_pure_abi_plus_suffix() {
    let owner_addr = Address::repeat_byte(0x44);
    let owner_actions = [
        (VaultOwnerAction::Pause, "pause()"),
        (VaultOwnerAction::Unpause, "unpause()"),
        (
            VaultOwnerAction::SetPolicy { policy: policy_input() },
            "setPolicy((address,uint64,address,uint64,uint128,uint128))",
        ),
        (
            VaultOwnerAction::EmergencyWithdraw {
                asset: WithdrawAsset::Usdc,
                to: DEST.into(),
                amount: "2".into(),
            },
            "emergencyWithdraw(address,address,uint256)",
        ),
    ];
    for (action, signature) in owner_actions {
        let intent = parse(&action.with_vault(VAULT.into())).unwrap();
        let out = encode_owner_calldata(&intent, BASE_SEPOLIA, owner_addr).unwrap();
        let raw = alloy::hex::decode(&out.raw_calldata).unwrap();
        let data = alloy::hex::decode(&out.data).unwrap();
        assert_eq!(out.function_signature, signature);
        assert_eq!(raw[..4], keccak256(signature)[..4]);
        assert!(verify_calldata_matches(&data, &raw));
        assert_eq!(out.to.to_ascii_lowercase(), VAULT);
        assert_eq!((out.value.as_str(), out.chain_id), ("0", BASE_SEPOLIA.chain_id));
        assert_eq!(out.onchain_owner, owner_addr.to_string());
        assert!(!out.summary.is_empty());
    }
    let invalid = VaultOwnerAction::SetPolicy {
        policy: VaultPolicyInput {
            destination: VAULT.into(),
            ..policy_input()
        },
    };
    assert_eq!(parse(&invalid.with_vault(VAULT.into())).unwrap_err(), "INVALID_DESTINATION");
    let out = encode_owner_calldata(
        &parse(&VaultOwnerAction::SetPolicy { policy: policy_input() }.with_vault(VAULT.into())).unwrap(),
        BASE_SEPOLIA,
        owner_addr,
    )
    .unwrap();
    assert!(out.summary.contains("무기한") || out.summary.contains("no expiry"));
    let timed = VaultPolicyInput {
        valid_until: Some(1_800_000_000),
        ..policy_input()
    };
    let out = encode_owner_calldata(
        &parse(&VaultOwnerAction::SetPolicy { policy: timed }.with_vault(VAULT.into())).unwrap(),
        BASE_SEPOLIA,
        owner_addr,
    )
    .unwrap();
    assert!(out.summary.contains("1800000000"));
    let deposit = parse(&actions()[1].0).unwrap();
    assert!(encode_owner_calldata(&deposit, BASE_SEPOLIA, owner_addr).is_err());
}

// 금액 표기는 끝의 0 을 지우고 역할은 4조합으로 나뉜다.
#[test]
fn display_helpers_are_stable() {
    assert_eq!(units_text(U256::from(1_500_000), 6), "1.5");
    assert_eq!(units_text(U256::from(2_000_000), 6), "2");
    assert_eq!(units_text(U256::ZERO, 6), "0");
    assert_eq!(VaultRole::of(true, true), VaultRole::OwnerAndSpender);
    assert_eq!(VaultRole::of(true, false), VaultRole::OwnerOnly);
    assert_eq!(VaultRole::of(false, true), VaultRole::SpenderOnly);
    assert_eq!(VaultRole::of(false, false), VaultRole::WatchOnly);
    assert_eq!(
        serde_json::to_value(VaultRole::OwnerAndSpender).unwrap(),
        "owner_and_spender"
    );
}
