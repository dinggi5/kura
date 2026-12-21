// 실제 FiatToken v2.2 바이트코드로 USDC 상태를 만들어 모의 RPC 가 저장소·코드를 그대로 돌려주게 한다.
use crate::chain::{ChainConfig, BASE_MAINNET, BASE_SEPOLIA};
use alloy::primitives::{address, b256, keccak256, Address, Bytes, B256, U256};
use alloy::sol_types::SolCall;
use revm::{
    bytecode::Bytecode, database::CacheDB, database_interface::EmptyDB, state::AccountInfo,
    ExecuteCommitEvm, MainBuilder, MainContext,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

const PROXY: &str = include_str!("fixtures/fiat_token_proxy.hex");
const IMPL: &str = include_str!("fixtures/fiat_token_v2_2.hex");
const CHECKER: &str = include_str!("fixtures/signature_checker.hex");
const SIGNATURE_CHECKER: Address = address!("0x00000000000000000000000000000000000051c7");
pub(crate) const IMPLEMENTATION: Address = address!("0x00000000000000000000000000000000000f1a70");
const IMPLEMENTATION_SLOT: B256 =
    b256!("0x7050c9e0f4ca769c69bd3a8ef740bc37934f8e2c036e5a723fd8ee048ed3f8c3");
const ADMIN_SLOT: B256 =
    b256!("0x10d6a54a4754c8869d6886b5f5d7fbfa5b4522237ea5c60d11bc4e7a1ff9390b");
const OWNER: Address = Address::repeat_byte(0xa1);
const PROBE: Address = Address::repeat_byte(0xa2);
pub(crate) const HOLDING: u64 = 1_000_000;

alloy::sol! {
    function initialize(string tokenName, string tokenSymbol, string tokenCurrency, uint8 tokenDecimals,
        address newMasterMinter, address newPauser, address newBlacklister, address newOwner) external;
    function initializeV2(string newName) external;
    function initializeV2_1(address lostAndFound) external;
    function initializeV2_2(address[] accountsToBlacklist, string newSymbol) external;
    function configureMinter(address minter, uint256 minterAllowedAmount) external returns (bool);
    function mint(address to, uint256 amount) external returns (bool);
}

pub(crate) struct Usdc {
    storage: HashMap<U256, U256>,
    balance_index: U256,
}

fn code(hex: &str) -> Bytes {
    alloy::hex::decode(hex.trim()).unwrap().into()
}

fn build(chain: ChainConfig) -> Usdc {
    let usdc = chain.usdc_address;
    let mut db = CacheDB::new(EmptyDB::new());
    db.insert_account_info(
        usdc,
        AccountInfo::default().with_code(Bytecode::new_raw(code(PROXY))),
    );
    db.insert_account_info(
        IMPLEMENTATION,
        AccountInfo::default().with_code(Bytecode::new_raw(code(IMPL))),
    );
    db.insert_account_info(
        SIGNATURE_CHECKER,
        AccountInfo::default().with_code(Bytecode::new_raw(code(CHECKER))),
    );
    db.insert_account_storage(
        usdc,
        IMPLEMENTATION_SLOT.into(),
        U256::from_be_slice(IMPLEMENTATION.into_word().as_slice()),
    )
    .unwrap();
    db.insert_account_storage(usdc, ADMIN_SLOT.into(), U256::from(0xad))
        .unwrap();
    let mut evm = revm::Context::mainnet()
        .with_db(db)
        .modify_cfg_chained(|c| {
            c.chain_id = chain.chain_id;
            c.disable_nonce_check = true;
        })
        .build_mainnet();
    let name = chain.usdc_eip712_name.to_string();
    let calls = [
        initializeCall {
            tokenName: name.clone(),
            tokenSymbol: "USDC".into(),
            tokenCurrency: "USD".into(),
            tokenDecimals: 6,
            newMasterMinter: OWNER,
            newPauser: OWNER,
            newBlacklister: OWNER,
            newOwner: OWNER,
        }
        .abi_encode(),
        initializeV2Call { newName: name }.abi_encode(),
        initializeV2_1Call {
            lostAndFound: OWNER,
        }
        .abi_encode(),
        initializeV2_2Call {
            accountsToBlacklist: vec![],
            newSymbol: "USDC".into(),
        }
        .abi_encode(),
        configureMinterCall {
            minter: OWNER,
            minterAllowedAmount: U256::MAX,
        }
        .abi_encode(),
        mintCall {
            to: PROBE,
            amount: U256::from(HOLDING),
        }
        .abi_encode(),
    ];
    for data in calls {
        let tx = revm::context::TxEnv {
            caller: OWNER,
            kind: usdc.into(),
            data: data.into(),
            gas_limit: 5_000_000,
            chain_id: Some(chain.chain_id),
            gas_price: 0,
            ..Default::default()
        };
        assert!(evm.transact_commit(tx).unwrap().is_success());
    }
    let storage: HashMap<U256, U256> = evm.ctx.journaled_state.database.cache.accounts[&usdc]
        .storage
        .iter()
        .map(|(k, v)| (*k, *v))
        .collect();
    let balance_index = (0..32u64)
        .map(U256::from)
        .find(|i| storage.get(&balance_slot(PROBE, *i)) == Some(&U256::from(HOLDING)))
        .unwrap();
    Usdc {
        storage,
        balance_index,
    }
}

fn balance_slot(owner: Address, index: U256) -> U256 {
    let mut key = [0u8; 64];
    key[12..32].copy_from_slice(owner.as_slice());
    key[32..].copy_from_slice(&index.to_be_bytes::<32>());
    keccak256(key).into()
}

static FIXTURES: LazyLock<HashMap<u64, Usdc>> = LazyLock::new(|| {
    [BASE_SEPOLIA, BASE_MAINNET]
        .into_iter()
        .map(|c| (c.chain_id, build(c)))
        .collect()
});
// 모의 RPC 에서 balanceOf 로 물어본 주소는 모두 같은 USDC 잔액을 가진 것으로 본다.
static HOLDERS: LazyLock<Mutex<HashSet<Address>>> = LazyLock::new(Default::default);

pub(crate) fn hold(owner: Address) {
    HOLDERS.lock().unwrap().insert(owner);
}

pub(crate) fn chain_code(chain: ChainConfig, address: Address) -> Option<&'static str> {
    if address == chain.usdc_address {
        Some(PROXY)
    } else if address == IMPLEMENTATION {
        Some(IMPL)
    } else if address == SIGNATURE_CHECKER {
        Some(CHECKER)
    } else {
        None
    }
}

pub(crate) fn chain_storage(chain: ChainConfig, address: Address, slot: U256) -> U256 {
    if address != chain.usdc_address {
        return U256::ZERO;
    }
    let usdc = &FIXTURES[&chain.chain_id];
    if let Some(v) = usdc.storage.get(&slot) {
        return *v;
    }
    let holders = HOLDERS.lock().unwrap();
    if holders
        .iter()
        .any(|h| balance_slot(*h, usdc.balance_index) == slot)
    {
        U256::from(HOLDING)
    } else {
        U256::ZERO
    }
}

mod scenarios {
    use super::super::super::{
        authorization::{
            simulate_x402_presign, simulate_x402_preview, verify_local_x402_execution,
            AuthorizationPrecheck,
        },
        tests::{data, fixture, Reply, BLOCK_TIME},
        transfer::simulate_usdc_transfer,
    };
    use super::super::{LocalState, LOCAL_DIFF, LOCAL_EXECUTION, LOCAL_STATE};
    use crate::chain::{TransferWithAuthorization, BASE_SEPOLIA};
    use alloy::primitives::{Address, B256, U256};
    use alloy::signers::{local::PrivateKeySigner, SignerSync};
    use alloy::sol_types::{eip712_domain, SolStruct};
    use serde_json::json;

    const TO: Address = Address::repeat_byte(0x22);

    fn draft(from: Address, value: u64) -> AuthorizationPrecheck {
        AuthorizationPrecheck {
            from,
            to: TO,
            value: U256::from(value),
            valid_after: U256::ZERO,
            valid_before: U256::from(*BLOCK_TIME + 600),
            nonce: B256::repeat_byte(0x42),
        }
    }

    fn sign(signer: &PrivateKeySigner, d: &AuthorizationPrecheck) -> [u8; 65] {
        let chain = BASE_SEPOLIA;
        let domain = eip712_domain! {
            name: chain.usdc_eip712_name,
            version: chain.usdc_eip712_version,
            chain_id: chain.chain_id,
            verifying_contract: chain.usdc_address,
        };
        let auth = TransferWithAuthorization {
            from: d.from,
            to: d.to,
            value: d.value,
            validAfter: d.valid_after,
            validBefore: d.valid_before,
            nonce: d.nonce,
        };
        signer
            .sign_hash_sync(&auth.eip712_signing_hash(&domain))
            .unwrap()
            .as_bytes()
    }

    async fn presign(d: &AuthorizationPrecheck) -> LocalState {
        let f = fixture(|_| None).await;
        // 서버를 이 함수 안에서 내려, 서명 뒤 실행이 네트워크 없이 끝나는지 함께 확인한다.
        simulate_x402_presign(&f.url, BASE_SEPOLIA, d, *BLOCK_TIME)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn signed_authorization_runs_offline_on_real_usdc_code() {
        let _serial = crate::finance::TEST_GATE.lock().await;
        let signer = PrivateKeySigner::random();
        let d = draft(signer.address(), 250_000);
        let state = presign(&d).await;
        let sig = sign(&signer, &d);
        verify_local_x402_execution(&state, BASE_SEPOLIA, &d, &sig).unwrap();
        // 같은 상태를 다시 써도 앞선 실행이 남지 않는다.
        verify_local_x402_execution(&state, BASE_SEPOLIA, &d, &sig).unwrap();
    }

    #[tokio::test]
    async fn wrong_key_altered_terms_or_other_chain_are_rejected_locally() {
        let _serial = crate::finance::TEST_GATE.lock().await;
        let signer = PrivateKeySigner::random();
        let d = draft(signer.address(), 250_000);
        let state = presign(&d).await;
        let failed = LOCAL_EXECUTION.to_string();
        let other = sign(&PrivateKeySigner::random(), &d);
        assert_eq!(
            verify_local_x402_execution(&state, BASE_SEPOLIA, &d, &other).unwrap_err(),
            failed
        );
        let sig = sign(&signer, &d);
        let more = AuthorizationPrecheck {
            value: U256::from(250_001),
            ..d
        };
        assert_eq!(
            verify_local_x402_execution(&state, BASE_SEPOLIA, &more, &sig).unwrap_err(),
            failed
        );
        let mut high_s = sig;
        high_s[64] ^= 1;
        assert!(verify_local_x402_execution(&state, BASE_SEPOLIA, &d, &high_s).is_err());
        assert_eq!(
            verify_local_x402_execution(&state, crate::chain::BASE_MAINNET, &d, &sig).unwrap_err(),
            LOCAL_DIFF.to_string()
        );
    }

    #[tokio::test]
    async fn state_not_read_before_signing_blocks_instead_of_going_online() {
        let _serial = crate::finance::TEST_GATE.lock().await;
        let signer = PrivateKeySigner::random();
        let d = draft(signer.address(), 1);
        let state = presign(&d).await;
        // 다른 받는 주소는 서명 전에 읽지 않은 잔액 슬롯을 건드린다.
        let elsewhere = AuthorizationPrecheck {
            to: Address::repeat_byte(0x33),
            ..d
        };
        let sig = sign(&signer, &elsewhere);
        assert_eq!(
            verify_local_x402_execution(&state, BASE_SEPOLIA, &elsewhere, &sig).unwrap_err(),
            LOCAL_STATE.to_string()
        );
    }

    #[tokio::test]
    async fn rpc_balances_that_disagree_with_storage_are_blocked() {
        let _serial = crate::finance::TEST_GATE.lock().await;
        let from = Address::repeat_byte(0x11);
        let f = fixture(|r| {
            data(r)
                .starts_with("0x70a08231")
                .then(|| Reply::Ok(json!(format!("{:#066x}", 2_000_000))))
        })
        .await;
        for result in [
            simulate_usdc_transfer(&f.url, BASE_SEPOLIA, from, TO, U256::ONE, None).await,
            simulate_x402_preview(&f.url, BASE_SEPOLIA, from, TO, U256::ONE).await,
        ] {
            assert_eq!(result.unwrap_err(), LOCAL_DIFF);
        }
    }

    #[tokio::test]
    async fn token_that_reports_success_without_moving_funds_is_blocked() {
        let _serial = crate::finance::TEST_GATE.lock().await;
        let from = Address::repeat_byte(0x11);
        // 어떤 호출에도 32바이트 1을 돌려주는 구현. RPC 조회값도 그에 맞춘다.
        let f = fixture(move |r| match r["method"].as_str().unwrap() {
            "eth_getCode" if r["params"][0] == json!(super::IMPLEMENTATION) => {
                Some(Reply::Ok(json!("0x600160005260206000f3")))
            }
            "eth_call" if data(r).starts_with("0x70a08231") => {
                Some(Reply::Ok(json!(format!("{:#066x}", 1))))
            }
            _ => None,
        })
        .await;
        assert_eq!(
            simulate_usdc_transfer(&f.url, BASE_SEPOLIA, from, TO, U256::ONE, None)
                .await
                .unwrap_err(),
            LOCAL_DIFF
        );
    }

    #[tokio::test]
    async fn reverting_token_code_is_a_local_execution_failure() {
        let _serial = crate::finance::TEST_GATE.lock().await;
        let from = Address::repeat_byte(0x11);
        let f = fixture(move |r| {
            (r["method"] == "eth_getCode" && r["params"][0] == json!(super::IMPLEMENTATION))
                .then(|| Reply::Ok(json!("0x60006000fd")))
        })
        .await;
        assert_eq!(
            simulate_x402_preview(&f.url, BASE_SEPOLIA, from, TO, U256::ONE)
                .await
                .unwrap_err(),
            LOCAL_EXECUTION
        );
    }
}
