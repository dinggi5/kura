// 에이전트 키 읽기·요청/영수증 서명·생존 표시 단위 테스트.

use super::*;
use alloy::primitives::{Address, Signature};
use kura_shared::TaintEvidence;
use std::path::PathBuf;
use std::str::FromStr;

const KEY_A: &str = "0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318";
const KEY_B: &str = "0x8da4ef21b864d2cc526dbdb2a120bd2874c36c9d0a1fb7f8c63d7f7a8b41de8f";

pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "kura-agent-{tag}-{}-{}",
        std::process::id(),
        crate::payment::new_id()
    ));
    fs::create_dir_all(d.join(AGENTS_DIR)).unwrap();
    d
}

pub(crate) fn write_key(dir: &Path, id: &str, secret: &str) -> String {
    let body = serde_json::json!({ "v": AGENT_KEY_VERSION, "id": id, "secret": secret });
    fs::write(agent_key_path(dir, id).unwrap(), body.to_string()).unwrap();
    let signer: PrivateKeySigner = secret.parse().unwrap();
    format!("0x{}", hex::encode(signer.address().as_slice()))
}

/// 홈 폴더와 `KURA_AGENT`를 바꾼 자식 프로세스에서만 본문을 돌린다(병렬 테스트와 실제 지갑 보호).
pub(crate) fn isolated_home(marker: &str, agent: &str) -> Option<PathBuf> {
    if let Some(home) = std::env::var_os(marker) {
        let dir = crate::policy::data_dir_in(Path::new(&home));
        assert_eq!(crate::wallet::data_dir().unwrap(), dir);
        fs::create_dir_all(dir.join(AGENTS_DIR)).unwrap();
        return Some(dir);
    }
    let home = temp_dir("home");
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env(marker, &home)
        .env("HOME", &home)
        .env("KURA_TEST_HOME", &home)
        .env(AGENT_ENV, agent)
        .env("KURA_LANG", "en")
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1")
        .output()
        .unwrap();
    let ran = crate::policy::data_dir_in(&home).exists();
    fs::remove_dir_all(home).unwrap();
    assert!(
        ran && out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    None
}

fn recover(sig: &str, bytes: &[u8]) -> String {
    let sig = Signature::from_str(sig).unwrap();
    let addr: Address = sig.recover_address_from_msg(bytes).unwrap();
    format!("0x{}", hex::encode(addr.as_slice()))
}

fn sample_taint(from: Option<&str>) -> TaintEvidence {
    TaintEvidence {
        taint_checked: true,
        tainted_from: from.map(str::to_owned),
    }
}

fn fields<'a>(amount: &'a str, project: &'a str, taint: &'a TaintEvidence) -> RequestFields<'a> {
    RequestFields {
        id: "req-1",
        created: 1_700_000_000,
        kind: "x402",
        token: "USDC",
        to: "0x1111111111111111111111111111111111111111",
        amount,
        memo: "search",
        resource: "https://seller.example/search",
        chain_id: 84532,
        account: 0,
        from: "0x2222222222222222222222222222222222222222",
        project,
        taint,
        headless_auto_only: false,
    }
}

fn receipt(agent: &str) -> ReceiptBody {
    ReceiptBody {
        v: 1,
        kind: kura_shared::RECEIPT_KIND.into(),
        chain_id: 84532,
        nonce: format!("0x{}", "ab".repeat(32)),
        settle_tx: format!("0x{}", "cd".repeat(32)),
        pay_to: "0x1111111111111111111111111111111111111111".into(),
        amount: "0.01".into(),
        method: "GET".into(),
        url: "https://seller.example/search".into(),
        received_at: 1_700_000_100,
        sha256: "00".repeat(32),
        bytes: 12,
        content_type: "application/json".into(),
        project: "report".into(),
        agent: agent.into(),
    }
}

#[test]
fn request_signature_round_trips_and_covers_every_field() {
    let dir = temp_dir("sign");
    let address = write_key(&dir, "codex", KEY_A);
    let me = load_in(&dir, Some(" codex ")).unwrap().unwrap();
    assert_eq!(me.address(), address);
    let clean = sample_taint(None);
    let sig = sign_request_as(&me, &fields("0.01", "report", &clean)).unwrap();
    assert_eq!(
        (sig.id.as_str(), sig.address.as_str()),
        ("codex", address.as_str())
    );
    assert!(sig.sig.starts_with("0x") && sig.sig.len() == 132);
    assert!(matches!(&sig.sig[130..], "1b" | "1c"), "v는 27 또는 28");
    let signed = request_message(&fields("0.01", "report", &clean));
    assert_eq!(recover(&sig.sig, &signed), address);

    let tainted = sample_taint(Some("https://evil.example"));
    let unchecked = TaintEvidence::default();
    for changed in [
        request_message(&fields("0.02", "report", &clean)),
        request_message(&fields("0.01", "other", &clean)),
        request_message(&fields("0.01", "report", &tainted)),
        request_message(&fields("0.01", "report", &unchecked)),
    ] {
        assert_ne!(recover(&sig.sig, &changed), address);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_env_or_key_is_keyless_but_broken_key_blocks() {
    let dir = temp_dir("broken");
    assert!(load_in(&dir, None).unwrap().is_none());
    assert!(load_in(&dir, Some("  ")).unwrap().is_none());
    assert!(
        load_in(&dir, Some("claude")).is_err(),
        "목록 밖 이름은 막는다"
    );
    // 키 파일이 없으면 회수된 것으로 보고 키 없는 연결이 된다.
    assert!(load_in(&dir, Some("codex")).unwrap().is_none());

    let path = agent_key_path(&dir, "codex").unwrap();
    let upper = KEY_A.to_uppercase().replace("0X", "0x");
    let wrong_id = serde_json::json!({"v": 1, "id": "antigravity", "secret": KEY_A});
    let wrong_v = serde_json::json!({"v": 2, "id": "codex", "secret": KEY_A});
    let extra = serde_json::json!({"v": 1, "id": "codex", "secret": KEY_A, "x": 1});
    let short = serde_json::json!({"v": 1, "id": "codex", "secret": &KEY_A[..64]});
    let caps = serde_json::json!({"v": 1, "id": "codex", "secret": upper});
    let zero =
        serde_json::json!({"v": 1, "id": "codex", "secret": format!("0x{}", "0".repeat(64))});
    for body in [
        "not json".to_string(),
        wrong_id.to_string(),
        wrong_v.to_string(),
        extra.to_string(),
        short.to_string(),
        caps.to_string(),
        zero.to_string(),
        " ".repeat(AGENT_KEY_MAX_BYTES as usize + 1),
    ] {
        fs::write(&path, &body).unwrap();
        assert!(load_in(&dir, Some("codex")).is_err(), "{body:.40}");
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(load_in(&dir, Some("codex")).is_err(), "폴더는 키가 아니다");
    fs::remove_dir(&path).unwrap();

    #[cfg(unix)]
    {
        let real = dir.join("real.key");
        fs::write(
            &real,
            serde_json::json!({"v": 1, "id": "codex", "secret": KEY_A}).to_string(),
        )
        .unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        assert!(
            load_in(&dir, Some("codex")).is_err(),
            "심볼릭 링크는 따라가지 않는다"
        );
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(dir.join("gone.key"), &path).unwrap();
        assert!(
            load_in(&dir, Some("codex")).is_err(),
            "끊긴 링크도 회수가 아니다"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn receipt_is_signed_only_by_the_key_that_signed_the_request() {
    let dir = temp_dir("receipt");
    let first = write_key(&dir, "antigravity", KEY_A);
    let me = load_in(&dir, Some("antigravity")).unwrap().unwrap();
    let body = receipt("antigravity");
    let note = sign_receipt_as(&me, &body, &first.to_uppercase().replace("0X", "0x")).unwrap();
    assert_eq!(note.signer, first);
    assert_eq!(
        serde_json::from_str::<ReceiptBody>(&note.message).unwrap(),
        body
    );
    assert_eq!(
        recover(&note.sig, &receipt_signing_bytes(&note.message)),
        first
    );
    // 영수증과 요청은 접두사가 달라 서로 바꿔 쓸 수 없다.
    assert_ne!(recover(&note.sig, note.message.as_bytes()), first);

    assert!(sign_receipt_as(&me, &receipt("codex"), &first).is_none());
    let rotated = write_key(&dir, "antigravity", KEY_B);
    let now = load_in(&dir, Some("antigravity")).unwrap().unwrap();
    assert_eq!(now.address(), rotated);
    assert!(
        sign_receipt_as(&now, &body, &first).is_none(),
        "도중 키 교체"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn alive_marker_needs_a_known_agent_and_the_app_made_folder() {
    let dir = temp_dir("alive");
    let path = alive_path(&dir, "claude-code");
    assert!(!write_alive_in(&dir, None, 1).unwrap());
    assert!(!write_alive_in(&dir, Some("other"), 1).unwrap());
    assert!(write_alive_in(&dir, Some("claude-code"), 7).unwrap());
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(read(), serde_json::json!({"ts": 7, "keyed": false}));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    write_key(&dir, "claude-code", KEY_A);
    assert!(write_alive_in(&dir, Some("claude-code"), 8).unwrap());
    assert_eq!(read(), serde_json::json!({"ts": 8, "keyed": true}));
    clear_alive_in(&dir, Some("claude-code"));
    assert!(!path.exists());

    // 지갑 앱이 폴더를 만들기 전에는 쓰지 않는다.
    let bare = std::env::temp_dir().join(format!("kura-agent-bare-{}", crate::payment::new_id()));
    fs::create_dir_all(&bare).unwrap();
    assert!(!write_alive_in(&bare, Some("codex"), 1).unwrap());
    assert!(!bare.join(AGENTS_DIR).exists());
    fs::remove_dir_all(bare).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn public_api_rereads_the_key_named_by_the_environment() {
    let Some(dir) = isolated_home("KURA_AGENT_TEST_HOME", "codex") else {
        return;
    };
    let clean = sample_taint(None);
    assert_eq!(current(), None);
    assert_eq!(sign_request(&fields("1", "", &clean)), Ok(None));
    let address = write_key(&dir, "codex", KEY_A);
    assert_eq!(
        current(),
        Some(AgentIdentity {
            id: "codex".into(),
            address: address.clone()
        })
    );
    let sig = sign_request(&fields("1", "", &clean)).unwrap().unwrap();
    assert_eq!(
        recover(&sig.sig, &request_message(&fields("1", "", &clean))),
        address
    );
    assert!(sign_receipt(&receipt("codex"), &address).is_some());

    write_alive();
    let alive = dir.join(AGENTS_DIR).join("codex.alive.json");
    assert!(alive.exists());
    clear_alive();
    assert!(!alive.exists());

    fs::write(agent_key_path(&dir, "codex").unwrap(), "{").unwrap();
    assert!(sign_request(&fields("1", "", &clean)).is_err());
    assert_eq!(current(), None);
    assert!(sign_receipt(&receipt("codex"), &address).is_none());
    // 사람이 키를 회수하면 떠 있는 사이드카도 다음 요청부터 키 없는 연결이 된다.
    fs::remove_file(agent_key_path(&dir, "codex").unwrap()).unwrap();
    assert_eq!(sign_request(&fields("1", "", &clean)), Ok(None));
}

#[test]
fn desktop_cursor_and_custom_agents_load_while_typos_are_rejected() {
    let dir = temp_dir("extended-ids");
    let clean = sample_taint(None);
    for id in ["claude-desktop", "cursor", "custom-my-bot"] {
        let address = write_key(&dir, id, KEY_A);
        let me = load_in(&dir, Some(id)).unwrap().unwrap();
        assert_eq!(me.id, id);
        assert_eq!(me.address(), address);
        let sig = sign_request_as(&me, &fields("0.01", "p", &clean)).unwrap();
        assert_eq!(sig.id, id);
        assert!(sign_receipt_as(&me, &receipt(id), &address).is_some());
        assert!(write_alive_in(&dir, Some(id), 10).unwrap());
        clear_alive_in(&dir, Some(id));
    }
    for bad in ["claude", "nobody", "other", "custom-", "custom-a--b", "custom-A"] {
        assert!(load_in(&dir, Some(bad)).is_err(), "{bad}");
        assert!(!write_alive_in(&dir, Some(bad), 10).unwrap(), "{bad}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn slot_trims_valid_ids_and_fails_closed_on_typo_or_broken_key() {
    let dir = temp_dir("slot");
    assert_eq!(slot_in(&dir, None).unwrap(), AgentSlot::Keyless(String::new()));
    assert_eq!(
        slot_in(&dir, Some("   ")).unwrap(),
        AgentSlot::Keyless(String::new())
    );
    // 키 파일이 없으면 trim된 id로 keyless 슬롯을 만든다.
    assert_eq!(
        slot_in(&dir, Some(" custom-bot ")).unwrap().cache_pair(),
        ("keyless:custom-bot".into(), "custom-bot".into())
    );
    let addr = write_key(&dir, "cursor", KEY_A);
    assert_eq!(
        slot_in(&dir, Some(" cursor ")).unwrap().cache_pair(),
        (addr.to_ascii_lowercase(), "cursor".into())
    );

    // 오타 이름은 keyless로 떨어지지 않고 즉시 Err를 반환한다.
    assert!(slot_in(&dir, Some("custom-Bad")).is_err());
    assert!(slot_in(&dir, Some("claude")).is_err());

    // 손상 키 파일과 심볼릭 링크 키 파일도 Err를 반환한다.
    let key_path = agent_key_path(&dir, "cursor").unwrap();
    fs::write(&key_path, "{broken").unwrap();
    assert!(slot_in(&dir, Some("cursor")).is_err());
    #[cfg(unix)]
    {
        fs::remove_file(&key_path).unwrap();
        let target = dir.join("other.key");
        fs::write(
            &target,
            serde_json::json!({"v": 1, "id": "cursor", "secret": KEY_A}).to_string(),
        )
        .unwrap();
        std::os::unix::fs::symlink(&target, &key_path).unwrap();
        assert!(slot_in(&dir, Some("cursor")).is_err());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn override_requires_its_own_key_and_ignores_env() {
    let dir = temp_dir("override");
    let worker = kura_shared::WORKER_AGENT_ID;
    let clean = sample_taint(Some(""));
    assert!(slot_for_in(&dir, Some(worker)).is_err(), "키가 없으면 키 없는 연결로 내려가지 않는다");
    assert!(sign_request_for_in(&dir, &fields("0.01", "", &clean), Some(worker)).is_err());
    assert!(slot_for_in(&dir, Some("bogus")).is_err());
    assert!(slot_for_in(&dir, Some(" ")).is_err());
    assert!(current_for_in(&dir, Some(worker)).is_none());

    write_key(&dir, "codex", KEY_B);
    let address = write_key(&dir, worker, KEY_A);
    assert_eq!(
        slot_for_in(&dir, Some(worker)).unwrap(),
        AgentSlot::Keyed(AgentIdentity {
            id: worker.into(),
            address: address.clone(),
        })
    );
    let mut f = fields("0.01", "", &clean);
    f.headless_auto_only = true;
    let sig = sign_request_for_in(&dir, &f, Some(worker)).unwrap().unwrap();
    assert_eq!(sig.id, worker);
    assert_eq!(recover(&sig.sig, &request_message(&f)), address);
    f.headless_auto_only = false;
    assert_ne!(recover(&sig.sig, &request_message(&f)), address, "무인 플래그도 서명 범위다");
    assert_eq!(current_for_in(&dir, Some(worker)).unwrap().address, address);
    let _ = fs::remove_dir_all(&dir);
}
