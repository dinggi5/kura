use super::{
    issue::widens,
    keys::revoke_agent_key,
    view::{end_mandate, get_agents, set_mandate, MandateView},
    *,
};
use crate::{
    finance,
    policy::{chain_file_name, AgentSig, MandateBody, WalletOwner, AGENT_KEY_VERSION},
    seal::{commands::*, diff::SealState, NEEDS_UNLOCK},
    store::{data_dir, test_dir},
    wallet,
};
use alloy::signers::{local::PrivateKeySigner, SignerSync};
use std::fs;

const OWNER: &str = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
const AGENT_KEY: &str = "0x59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";

fn request() -> PaymentRequest {
    serde_json::from_value(serde_json::json!({
        "id": "req-1",
        "token": "USDC",
        "to": "0x1111111111111111111111111111111111111111",
        "amount": "0.25",
        "memo": "search",
        "created": 1_700_000_000u64,
        "kind": "x402",
        "resource": "https://api.example.com/search",
        "chain_id": crate::policy::BASE_SEPOLIA_ID,
        "account": 0,
        "from": OWNER,
        "taint_checked": true,
        "project": "report",
    }))
    .unwrap()
}

fn sign(mut req: PaymentRequest, signer: &PrivateKeySigner, id: &str) -> PaymentRequest {
    req.agent_sig = None;
    let sig = signer
        .sign_message_sync(&request_message(&fields(&req)))
        .unwrap();
    req.agent_sig = Some(AgentSig {
        id: id.into(),
        address: keys::address_of(signer),
        sig: hex::encode_prefixed(sig.as_bytes()),
    });
    req
}

fn owner() -> WalletOwner {
    WalletOwner::parse(OWNER).unwrap()
}

fn chain() -> u64 {
    crate::chain::active_chain().chain_id
}

fn digest() -> String {
    seal_check().digest.unwrap()
}

fn seal_json() -> serde_json::Value {
    serde_json::from_slice(&fs::read(data_dir().unwrap().join("seal.json")).unwrap()).unwrap()
}

#[test]
fn request_signature_golden_vector() {
    let signer: PrivateKeySigner = AGENT_KEY.parse().unwrap();
    let req = sign(request(), &signer, "codex");
    let sig = req.agent_sig.as_ref().unwrap();
    assert_eq!(sig.address, "0x70997970c51812dc3a010c7d01b50e0d17dc79c8");
    assert_eq!(
        hex::encode(alloy::primitives::keccak256(request_message(&fields(&req)))),
        GOLDEN_MESSAGE_HASH
    );
    assert_eq!(sig.sig, GOLDEN_SIG);
    assert!(request_signed(&req));
}

const GOLDEN_MESSAGE_HASH: &str =
    "839908c1aafc4a79524327f19c037d4dad5074ab0bffa69d68bca70e7f329f7e";
const GOLDEN_SIG: &str = "0xd667185e0721d8f33038653830e49a31e58b9512b89b38384141ec57616a421e400a9ead72edb64aceb377095eb8a7cf3a5aa3cb66064c812b991816982c2b4d1c";

type Edit = dyn Fn(&mut PaymentRequest);

#[test]
fn every_signed_field_and_signature_form_is_checked() {
    let signer: PrivateKeySigner = AGENT_KEY.parse().unwrap();
    let base = sign(request(), &signer, "codex");
    assert!(request_signed(&base));
    assert_eq!(verdict(&request()), Verdict::Keyless);
    let edits: Vec<Box<Edit>> = vec![
        Box::new(|r| r.id.push('x')),
        Box::new(|r| r.created += 1),
        Box::new(|r| r.kind = "transfer".into()),
        Box::new(|r| r.token = "ETH".into()),
        Box::new(|r| r.to = "0x2222222222222222222222222222222222222222".into()),
        Box::new(|r| r.amount = "0.26".into()),
        Box::new(|r| r.memo.push('!')),
        Box::new(|r| r.resource.push('2')),
        Box::new(|r| r.chain_id = crate::policy::BASE_MAINNET_ID),
        Box::new(|r| r.account = 1),
        Box::new(|r| r.from = "0x3333333333333333333333333333333333333333".into()),
        Box::new(|r| r.project.clear()),
        Box::new(|r| r.taint.taint_checked = false),
        Box::new(|r| r.taint.tainted_from = Some("https://evil.example".into())),
        Box::new(|r| r.agent_sig.as_mut().unwrap().address = OWNER.into()),
        Box::new(|r| r.agent_sig.as_mut().unwrap().id = "nobody".into()),
        Box::new(|r| {
            let s = &mut r.agent_sig.as_mut().unwrap().sig;
            *s = s.to_uppercase().replacen("0X", "0x", 1);
        }),
        Box::new(|r| {
            let s = &mut r.agent_sig.as_mut().unwrap().sig;
            let v = if s.ends_with("1b") { "00" } else { "01" };
            s.replace_range(s.len() - 2.., v);
        }),
    ];
    for (i, edit) in edits.iter().enumerate() {
        let mut req = base.clone();
        edit(&mut req);
        assert_eq!(verdict(&req), Verdict::BadSig, "edit {i}");
    }
    // 서명에 계정이 없으면 다시 서명해도 위조로 본다.
    let mut empty = request();
    empty.from.clear();
    assert_eq!(verdict(&sign(empty, &signer, "codex")), Verdict::BadSig);
}

#[test]
fn verdict_reads_only_the_verified_sealed_registry() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-verdict");
    wallet::fixture_wallet();
    let other: PrivateKeySigner = AGENT_KEY.parse().unwrap();
    assert_eq!(
        verdict(&sign(request(), &other, "codex")),
        Verdict::Unregistered { id: "codex".into() }
    );
    let address = ensure_key("codex", Some("pw".into())).unwrap();
    let key = keys::read_key("codex").unwrap().unwrap();
    let req = sign(request(), &key, "codex");
    assert_eq!(
        verdict(&req),
        Verdict::Registered {
            id: "codex".into(),
            address: address.clone()
        }
    );
    assert_eq!(
        verdict(&sign(request(), &key, "claude-code")),
        Verdict::Unregistered {
            id: "claude-code".into()
        }
    );
    assert_eq!(
        verdict(&sign(request(), &other, "codex")),
        Verdict::Unregistered { id: "codex".into() }
    );
    // 디스크 등록부를 바꾸면 봉인 검증이 깨져 등록 에이전트로 인정하지 않는다.
    let path = dir.0.join("agents.json");
    let raw = fs::read_to_string(&path).unwrap();
    fs::write(&path, raw.replace(&address, &keys::address_of(&other))).unwrap();
    assert_eq!(verdict(&req), Verdict::Unregistered { id: "codex".into() });
    assert_eq!(
        verdict(&sign(request(), &other, "codex")),
        Verdict::Unregistered { id: "codex".into() }
    );
}

#[test]
fn registry_seal_round_trip_tamper_restore_and_reset() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-seal");
    wallet::fixture_wallet();
    // 등록부가 없는 기존 봉인은 그대로 검증되고 빈 해시 슬롯을 유지한다.
    let legacy = seal_json();
    assert!(legacy.get("snapshot").unwrap().get("agents").is_none());
    assert_eq!(
        legacy["agents_hash"],
        "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
    );
    assert!(matches!(
        seal_check().state,
        SealState::Ok | SealState::Unverified
    ));
    // 잠긴 상태면 키를 만들지 않고 비밀번호를 요구한다.
    assert_eq!(ensure_key("codex", None).unwrap_err(), NEEDS_UNLOCK);
    assert!(!dir.0.join("agents/codex.key").exists());
    let address = ensure_key("codex", Some("pw".into())).unwrap();
    let sealed = seal_json();
    assert_eq!(sealed["snapshot"]["agents"]["codex"]["address"], address);
    assert_ne!(sealed["agents_hash"], legacy["agents_hash"]);
    assert_eq!(seal_check().state, SealState::Ok);
    let seq = sealed["seq"].as_u64().unwrap();
    assert_eq!(ensure_key("codex", None).unwrap(), address);
    assert_eq!(seal_json()["seq"].as_u64().unwrap(), seq);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &str| fs::metadata(dir.0.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode("agents/codex.key"), 0o600);
        assert_eq!(mode("agents"), 0o700);
    }
    let file: crate::policy::AgentKeyFile =
        serde_json::from_slice(&fs::read(dir.0.join("agents/codex.key")).unwrap()).unwrap();
    assert_eq!((file.v, file.id.as_str()), (AGENT_KEY_VERSION, "codex"));
    // 등록부 변경은 정책 완화가 아니라 열린 세션으로 서명한다.
    crate::session::unlock_for_test().unwrap();
    ensure_key("claude-code", None).unwrap();
    let view = get_agents();
    assert_eq!(view.len(), 6);
    assert_eq!(view[0].id, "antigravity");
    assert!(!view[0].registered);
    assert!(view[1].registered && view[1].key_file && view[2].registered);
    assert_eq!(view[2].address.as_deref(), Some(address.as_str()));
    assert_eq!(view[3].id, "claude-desktop");
    assert_eq!(view[4].id, "cursor");
    assert_eq!(view[5].id, "kura-worker");

    let path = dir.0.join("agents.json");
    let good = fs::read(&path).unwrap();
    let forged = String::from_utf8(good.clone())
        .unwrap()
        .replace(&address, "0x2222222222222222222222222222222222222222");
    fs::write(&path, forged).unwrap();
    let check = seal_check();
    assert_eq!(check.state, SealState::Changed);
    assert!(check.items.iter().any(|i| i.field == "agent"));
    assert!(registered_address("codex").is_none());
    assert_eq!(
        seal_restore("pw".into(), digest()).unwrap().state,
        SealState::Ok
    );
    assert_eq!(fs::read(&path).unwrap(), good);
    assert_eq!(
        registered_address("codex").as_deref(),
        Some(address.as_str())
    );

    // 지운 등록부는 «없음»으로 풀리지 않고 변경으로 드러난다.
    fs::remove_file(&path).unwrap();
    let check = seal_check();
    assert_eq!(check.state, SealState::Changed);
    assert!(check.items.iter().any(|i| i.field == "agents"));
    assert!(registered_address("codex").is_none());
    seal_accept("pw".into(), digest()).unwrap();
    assert!(seal_json()["snapshot"].get("agents").is_none());
    assert!(registered_address("codex").is_none());

    ensure_key("codex", Some("pw".into())).unwrap();
    assert!(registered_address("codex").is_some());
    seal_reset("pw".into(), digest()).unwrap();
    assert!(!path.exists());
    assert!(!dir.0.join("agents/codex.key").exists());
    assert!(!dir.0.join("agents/claude-code.key").exists());
    assert!(registered_address("codex").is_none());
}

#[test]
fn revoke_removes_registration_then_key() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-revoke");
    wallet::fixture_wallet();
    ensure_key("antigravity", Some("pw".into())).unwrap();
    assert_eq!(
        revoke_agent_key("antigravity".into(), None).unwrap_err(),
        NEEDS_UNLOCK
    );
    assert!(dir.0.join("agents/antigravity.key").exists());
    revoke_agent_key("antigravity".into(), Some("pw".into())).unwrap();
    assert!(!dir.0.join("agents/antigravity.key").exists());
    assert!(registered_address("antigravity").is_none());
    assert!(ensure_key("unknown", Some("pw".into())).is_err());
}

fn set(
    budget: &str,
    sellers: &[&str],
    pw: Option<&str>,
    preserve: bool,
) -> Result<MandateView, String> {
    set_mandate(
        "codex".into(),
        pw.map(Into::into),
        budget.into(),
        "1".into(),
        sellers.iter().map(|s| s.to_string()).collect(),
        30,
        preserve,
        None,
    )
}

fn active() -> Result<Option<ActiveMandate>, String> {
    mandate_for("codex", chain(), &owner())
}

#[test]
fn mandate_chain_rollback_revocation_and_stale_keys() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-mandate");
    wallet::fixture_wallet();
    assert!(set("5", &[], Some("pw"), false).is_err());
    ensure_key("codex", Some("pw".into())).unwrap();
    assert_eq!(active().unwrap(), None);
    assert_eq!(set("5", &[], None, false).unwrap_err(), NEEDS_UNLOCK);
    crate::session::unlock_for_test().unwrap();
    // 발급은 열린 세션만으로 서명하지 않는다.
    assert_eq!(set("5", &[], None, false).unwrap_err(), NEEDS_UNLOCK);
    assert!(set("0", &[], Some("pw"), false).is_err());
    let seller = "https://API.example.com/";
    let first = set("5", &[seller, "https://api.example.com"], Some("pw"), false).unwrap();
    assert_eq!(first.budget, "5");
    assert_eq!(first.daily, "1");
    assert_eq!(first.sellers, ["https://api.example.com"]);
    assert_eq!(first.stem, first.id);
    assert!(!first.stale && first.expires_at > first.issued_at);
    let m = active().unwrap().unwrap();
    assert_eq!(m.body.budget, "5000000");
    assert_eq!(m.body.prev, "");
    let store = dir.0.join(chain_file_name(chain(), "mandates"));
    let v1 = fs::read(&store).unwrap();
    let sealed_head = &seal_json()["snapshot"]["agents"]["codex"]["mandate_heads"];
    assert_eq!(
        sealed_head[chain().to_string()],
        mandate::head_of(&{
            let raw: serde_json::Value = serde_json::from_slice(&v1).unwrap();
            raw["by_owner"][OWNER]["codex"][0]["message"]
                .as_str()
                .unwrap()
                .to_owned()
        })
    );

    // 좁히기는 열린 세션으로 서명하고 같은 줄기를 잇는다.
    crate::session::unlock_for_test().unwrap();
    let second = set("4", &[seller], None, true).unwrap();
    assert_ne!(second.id, first.id);
    assert_eq!(second.stem, first.id);
    assert_eq!(second.expires_at, first.expires_at);
    assert_eq!(active().unwrap().unwrap().body.prev, first.id);
    assert_eq!(set("6", &[seller], None, true).unwrap_err(), NEEDS_UNLOCK);
    assert_eq!(set("4", &[], None, true).unwrap_err(), NEEDS_UNLOCK);

    // 파일을 되감거나 지우면 닫힌 쪽(Err)이다.
    let v2 = fs::read(&store).unwrap();
    fs::write(&store, &v1).unwrap();
    assert!(active().is_err());
    assert!(get_agents()[2].mandate_error.is_some());
    fs::remove_file(&store).unwrap();
    assert!(active().is_err());
    fs::write(&store, &v2).unwrap();
    assert_eq!(active().unwrap().unwrap().id, second.id);

    assert_eq!(end_mandate("codex".into(), None).unwrap_err(), NEEDS_UNLOCK);
    end_mandate("codex".into(), Some("pw".into())).unwrap();
    assert_eq!(active().unwrap(), None);
    assert!(get_agents()[2].mandate.is_none());
    let third = set("2", &[], Some("pw"), false).unwrap();
    assert_eq!(third.stem, third.id);
    assert_eq!(active().unwrap().unwrap().stem, third.id);

    // 키를 바꾸면 위임장은 «없음»이 아니라 stale로 남는다.
    fs::remove_file(dir.0.join("agents/codex.key")).unwrap();
    ensure_key("codex", Some("pw".into())).unwrap();
    assert!(active().unwrap().unwrap().stale);
    let renewed = set("2", &[], Some("pw"), false).unwrap();
    assert!(!renewed.stale);

    // 살아 있는 AI 예산이 있으면 키 없는 요청도 울타리 안에 둔다.
    assert!(fence_active(chain(), &owner()));
    assert!(!fence_active(chain() + 1, &owner()));

    // 위임장 머리를 지우는 회수는 열린 세션만으로 하지 못한다.
    crate::session::unlock_for_test().unwrap();
    assert_eq!(revoke_agent_key("codex".into(), None).unwrap_err(), NEEDS_UNLOCK);
    assert!(active().unwrap().is_some());

    // 회수하면 판도 함께 지워, 다시 등록해도 «봉인과 맞지 않음»으로 막히지 않는다.
    let before_revoke = fs::read(&store).unwrap();
    revoke_agent_key("codex".into(), Some("pw".into())).unwrap();
    assert!(!fence_active(chain(), &owner()));
    assert_eq!(active().unwrap(), None);
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
    assert!(raw["by_owner"].get(OWNER).is_none());
    // 예전 판이 남아 있어도 새로 등록하는 봉인 변경에서 지운다.
    fs::write(&store, &before_revoke).unwrap();
    ensure_key("codex", Some("pw".into())).unwrap();
    assert_eq!(active().unwrap(), None);
    assert!(!fence_active(chain(), &owner()));
    assert!(get_agents()[2].mandate_error.is_none());
    let fresh = set("1", &[], Some("pw"), false).unwrap();
    assert_eq!(fresh.stem, fresh.id);
    assert_eq!(active().unwrap().unwrap().body.prev, "");
}

fn body(budget: &str, daily: &str, sellers: &[&str], expires_at: u64) -> MandateBody {
    MandateBody {
        v: 1,
        kind: "kura.mandate".into(),
        id: "m-1-00000000".into(),
        chain_id: 84532,
        owner: OWNER.into(),
        agent: "codex".into(),
        agent_address: OWNER.into(),
        budget: budget.into(),
        daily: daily.into(),
        sellers: sellers.iter().map(|s| s.to_string()).collect(),
        expires_at,
        issued_at: 1,
        prev: String::new(),
        revoked: false,
        auto_per_tx: None,
    }
}

#[test]
fn autopay_per_tx_widening_and_validation() {
    let old = body("100", "10", &[], 50);
    let with = |v: Option<&str>| MandateBody {
        auto_per_tx: v.map(Into::into),
        ..old.clone()
    };
    // 자율 건당 한도를 켜거나 올리는 것은 넓힘이고, 내리거나 끄는 것은 좁히기다.
    assert!(widens(Some(&old), &with(Some("1"))));
    assert!(widens(Some(&with(Some("1"))), &with(Some("2"))));
    assert!(!widens(Some(&with(Some("2"))), &with(Some("1"))));
    assert!(!widens(Some(&with(Some("2"))), &with(None)));

    use super::issue::clean_auto_per_tx;
    assert_eq!(clean_auto_per_tx(None, "100", "10").unwrap(), None);
    assert_eq!(clean_auto_per_tx(Some("0".into()), "100", "10").unwrap(), None);
    assert_eq!(clean_auto_per_tx(Some(String::new()), "100", "10").unwrap(), None);
    assert_eq!(
        clean_auto_per_tx(Some("10".into()), "100", "10").unwrap().as_deref(),
        Some("10")
    );
    assert!(clean_auto_per_tx(Some("11".into()), "100", "10").is_err());
    assert!(clean_auto_per_tx(Some("101".into()), "100", "0").is_err());
    assert!(clean_auto_per_tx(Some("50".into()), "100", "0").is_ok());
    assert!(clean_auto_per_tx(Some("01".into()), "100", "10").is_err());

    // 새 필드는 맨 끝에만 붙고 없으면 직렬화에서 빠져 기존 판과 같은 바이트를 유지한다.
    let plain = serde_json::to_string(&old).unwrap();
    assert!(plain.ends_with("\"revoked\":false}"));
    let autopay = serde_json::to_string(&with(Some("5"))).unwrap();
    assert!(autopay.ends_with("\"revoked\":false,\"auto_per_tx\":\"5\"}"));
}

#[test]
fn mandate_auto_per_tx_round_trips_and_rejects_zero_in_notes() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("agents-auto-per-tx");
    wallet::fixture_wallet();
    ensure_key("codex", Some("pw".into())).unwrap();
    let edit = |auto: Option<&str>, pw: Option<&str>| {
        set_mandate(
            "codex".into(),
            pw.map(Into::into),
            "10".into(),
            "5".into(),
            vec![],
            7,
            false,
            auto.map(Into::into),
        )
    };
    assert!(edit(Some("6"), Some("pw")).is_err());
    let view = edit(Some("0.5"), Some("pw")).unwrap();
    assert_eq!(view.auto_per_tx, "0.5");
    assert_eq!(
        active().unwrap().unwrap().body.auto_per_tx.as_deref(),
        Some("500000")
    );
    // 자율 건당 한도를 올리면 열린 세션만으로 서명하지 않는다.
    crate::session::unlock_for_test().unwrap();
    assert_eq!(edit(Some("1"), None).unwrap_err(), NEEDS_UNLOCK);
    let off = set_mandate(
        "codex".into(),
        None,
        "10".into(),
        "5".into(),
        vec![],
        0,
        true,
        Some("0".into()),
    )
    .unwrap();
    assert_eq!(off.auto_per_tx, "0");
    assert_eq!(active().unwrap().unwrap().body.auto_per_tx, None);

    let signer: alloy::signers::local::PrivateKeySigner =
        "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80"
            .parse()
            .unwrap();
    let owner = crate::policy::WalletOwner::parse(&signer.address().to_string()).unwrap();
    let note = |auto: &str| {
        use alloy::signers::SignerSync;
        let mut b = body("100", "10", &[], 0);
        b.owner = owner.to_string();
        b.auto_per_tx = Some(auto.into());
        let message = serde_json::to_string(&b).unwrap();
        let sig = signer
            .sign_message_sync(&crate::policy::mandate_signing_bytes(&message))
            .unwrap();
        crate::policy::SignedNote {
            message,
            signer: owner.to_string(),
            sig: alloy::primitives::hex::encode_prefixed(sig.as_bytes()),
        }
    };
    assert!(mandate::parse_note(&note("5"), &owner, "codex", 84532).is_some());
    assert!(mandate::parse_note(&note("0"), &owner, "codex", 84532).is_none());
    assert!(mandate::parse_note(&note("05"), &owner, "codex", 84532).is_none());
}

#[test]
fn widening_rules() {
    let a = "https://a.example";
    let b = "https://b.example";
    let old = body("100", "10", &[a, b], 50);
    assert!(widens(None, &old));
    assert!(!widens(Some(&old), &old));
    assert!(!widens(Some(&old), &body("90", "5", &[a], 40)));
    assert!(widens(Some(&old), &body("101", "10", &[a, b], 50)));
    assert!(widens(Some(&old), &body("100", "11", &[a, b], 50)));
    assert!(widens(Some(&old), &body("100", "0", &[a, b], 50)));
    assert!(widens(Some(&old), &body("100", "10", &[a, b], 51)));
    assert!(widens(Some(&old), &body("100", "10", &[a, b], 0)));
    assert!(widens(Some(&old), &body("100", "10", &[], 50)));
    assert!(widens(
        Some(&old),
        &body("100", "10", &[a, "https://c.example"], 50)
    ));
    let mut end = old.clone();
    end.revoked = true;
    assert!(widens(Some(&old), &end));
    // 제한 없음에서 제한을 두는 건 좁히기다.
    let open = body("100", "0", &[], 0);
    assert!(!widens(Some(&open), &body("100", "5", &[a], 9)));
}

#[test]
fn usdc_units_display() {
    assert_eq!(usdc_display("0"), "0");
    assert_eq!(usdc_display("1"), "0.000001");
    assert_eq!(usdc_display("1500000"), "1.5");
    assert_eq!(usdc_display("12000000"), "12");
}

#[test]
fn new_wallet_does_not_inherit_the_previous_registry() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-reimport");
    wallet::fixture_wallet();
    let address = ensure_key("codex", Some("pw".into())).unwrap();
    fs::remove_file(dir.0.join("wallet.enc")).unwrap();
    wallet::fixture_wallet();
    assert!(!dir.0.join("agents.json").exists());
    assert!(seal_json()["snapshot"].get("agents").is_none());
    assert!(registered_address("codex").is_none());
    // 남은 키 파일은 다시 연결할 때 같은 주소로 재등록한다.
    assert_eq!(ensure_key("codex", Some("pw".into())).unwrap(), address);
    assert_eq!(
        registered_address("codex").as_deref(),
        Some(address.as_str())
    );
}

#[test]
fn mandate_note_by_id_requires_sealed_head_and_skips_revoked_notes() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-note-by-id");
    wallet::fixture_wallet();
    ensure_key("codex", Some("pw".into())).unwrap();
    let first = set_mandate("codex".into(), Some("pw".into()), "10".into(), "5".into(), vec![], 7, false, None).unwrap();
    let own = crate::wallet::identity::current_root_owner().unwrap();
    let cid = chain();

    // 봉인된 최신 사슬의 활성 판은 반환된다.
    let found = mandate_note_by_id(&own, "codex", cid, &first.id);
    assert!(found.is_some());

    // 해지 판은 반환하지 않지만, 해지 직전 정상 과거 판은 봉인 머리가 맞으므로 계속 조회 가능하다.
    end_mandate("codex".into(), Some("pw".into())).unwrap();
    let path = dir.0.join(chain_file_name(cid, "mandates"));
    let store: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let rev_msg = store["by_owner"][own.as_str()]["codex"].as_array().unwrap().last().unwrap()["message"]
        .as_str()
        .unwrap();
    let rev_id = serde_json::from_str::<MandateBody>(rev_msg).unwrap().id;
    assert!(mandate_note_by_id(&own, "codex", cid, &rev_id).is_none());
    assert!(mandate_note_by_id(&own, "codex", cid, &first.id).is_some());

    // mandates 파일을 이전 판으로 롤백하면 봉인 머리와 달라 None을 반환한다.
    let mut rolled = store;
    rolled["by_owner"][own.as_str()]["codex"].as_array_mut().unwrap().pop();
    fs::write(&path, serde_json::to_vec(&rolled).unwrap()).unwrap();
    assert!(mandate_note_by_id(&own, "codex", cid, &first.id).is_none());
}

#[test]
fn official_and_custom_agents_ordering_cap_and_reset_discard() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-custom-cap");
    wallet::fixture_wallet();
    crate::session::unlock_for_test().unwrap();

    ensure_key("claude-desktop", None).unwrap();
    ensure_key("cursor", None).unwrap();
    ensure_key("custom-zebra", None).unwrap();
    ensure_key("custom-alpha", None).unwrap();
    assert!(ensure_key("custom-", None).is_err());
    assert!(ensure_key("custom-A", None).is_err());

    let ids: Vec<String> = get_agents().into_iter().map(|a| a.id).collect();
    assert_eq!(
        ids,
        vec![
            "antigravity",
            "claude-code",
            "codex",
            "claude-desktop",
            "cursor",
            "kura-worker",
            "custom-alpha",
            "custom-zebra",
        ]
    );

    // 상한(32개)까지 채운 뒤 새 ID는 거부하고, 기존 ID 재등록은 허용한다.
    let cap = crate::policy::MAX_REGISTERED_AGENTS;
    for i in 4..cap {
        ensure_key(&format!("custom-slot-{i}"), None).unwrap();
    }
    assert!(ensure_key("custom-overflow", None).is_err());
    fs::remove_file(dir.0.join("agents/cursor.key")).unwrap();
    assert!(ensure_key("cursor", None).is_ok());

    // 봉인 초기화 시 일반 `.key` 파일은 모두 삭제하되 심볼릭 링크는 건드리지 않는다.
    let outside = dir.0.join("outside.txt");
    fs::write(&outside, b"keep").unwrap();
    #[cfg(unix)]
    let link = {
        let link = dir.0.join("agents/custom-link.key");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        link
    };

    seal_reset("pw".into(), digest()).unwrap();
    assert!(!dir.0.join("agents/claude-desktop.key").exists());
    assert!(!dir.0.join("agents/cursor.key").exists());
    assert!(!dir.0.join("agents/custom-alpha.key").exists());
    assert!(!dir.0.join("agents/custom-zebra.key").exists());
    #[cfg(unix)]
    assert!(fs::symlink_metadata(&link).is_ok(), "심볼릭 링크는 유지");
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
}

#[test]
fn revoking_agent_with_mandate_clears_unlocked_session() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let _dir = test_dir::use_temp("agents-revoke-clears-session");
    wallet::fixture_wallet();
    ensure_key("codex", Some("pw".into())).unwrap();
    ensure_key("cursor", Some("pw".into())).unwrap();
    set_mandate(
        "codex".into(),
        Some("pw".into()),
        "10".into(),
        "5".into(),
        vec![],
        7,
        false,
        Some("1".into()),
    )
    .unwrap();

    // 위임장 없는 에이전트 회수는 정책 완화가 아니므로 열린 세션이 유지된다.
    crate::session::unlock_for_test().unwrap();
    assert!(crate::session::session_status().unlocked);
    revoke_agent_key("cursor".into(), None).unwrap();
    assert!(crate::session::session_status().unlocked);

    // 위임장 머리가 있는 에이전트 회수는 울타리를 없애는 완화이므로 비밀번호가 필요하고 열린 세션을 폐기한다.
    assert_eq!(
        revoke_agent_key("codex".into(), None).unwrap_err(),
        crate::seal::NEEDS_UNLOCK
    );
    assert!(crate::session::session_status().unlocked);
    revoke_agent_key("codex".into(), Some("pw".into())).unwrap();
    assert!(!crate::session::session_status().unlocked);
    crate::session::clear();
}

#[test]
fn legacy_keys_revoke_cleans_seal_registry_and_key_files() {
    let _serial = finance::TEST_GATE.blocking_lock();
    let dir = test_dir::use_temp("agents-legacy-cleanup");
    wallet::fixture_wallet();

    // 신규·미등록 환경에서는 레거시 키가 등록되어 있지 않다.
    let initial = get_agents();
    for id in ["claude-desktop", "cursor"] {
        let row = initial.iter().find(|a| a.id == id).unwrap();
        assert!(!row.registered);
        assert!(!row.key_file);
    }

    // 이전 버전에서 등록된 claude-desktop(위임장 포함)·cursor 키 상태를 재현한다.
    ensure_key("claude-desktop", Some("pw".into())).unwrap();
    ensure_key("cursor", Some("pw".into())).unwrap();
    set_mandate(
        "claude-desktop".into(),
        Some("pw".into()),
        "10".into(),
        "5".into(),
        vec![],
        7,
        false,
        None,
    )
    .unwrap();
    assert!(dir.0.join("agents/claude-desktop.key").exists());
    assert!(dir.0.join("agents/cursor.key").exists());
    let registered: Vec<String> = get_agents()
        .into_iter()
        .filter(|a| matches!(a.id.as_str(), "claude-desktop" | "cursor") && a.registered)
        .map(|a| a.id)
        .collect();
    assert_eq!(registered, vec!["claude-desktop", "cursor"]);

    // 위임장이 있는 레거시 키는 비밀번호 검증 후 봉인·키 파일·위임장 판을 모두 정리한다.
    crate::session::unlock_for_test().unwrap();
    assert_eq!(
        revoke_agent_key("claude-desktop".into(), None).unwrap_err(),
        NEEDS_UNLOCK
    );
    revoke_agent_key("claude-desktop".into(), Some("pw".into())).unwrap();
    revoke_agent_key("cursor".into(), Some("pw".into())).unwrap();

    assert!(!dir.0.join("agents/claude-desktop.key").exists());
    assert!(!dir.0.join("agents/cursor.key").exists());
    assert!(registered_address("claude-desktop").is_none());
    assert!(registered_address("cursor").is_none());
    assert_eq!(mandate_for("claude-desktop", chain(), &owner()).unwrap(), None);
    let check = seal_check();
    assert_eq!(check.state, SealState::Ok);
    assert!(!check.blocked);
    let after = get_agents();
    for id in ["claude-desktop", "cursor"] {
        let row = after.iter().find(|a| a.id == id).unwrap();
        assert!(!row.registered);
        assert!(!row.key_file);
        assert!(row.mandate.is_none());
    }
}
