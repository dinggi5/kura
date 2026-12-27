// 거래 내역 항목에서 무서버 결제 검증 페이지(docs/verify/) 링크를 조립한다.
// 위임장은 계정 0(서명자) 결제이고 사슬 검증을 통과한 판일 때만 첨부한다.

use super::export::full_history;
use super::HistoryEntry;
use crate::i18n::ts;
use crate::policy::{build_verify_link, SignedNote, WalletOwner};

fn entry_tx(e: &HistoryEntry) -> &str {
    match e.status.as_str() {
        "settled" => e.settle_tx.trim(),
        "sent" | "received" => e.detail.trim(),
        _ => "",
    }
}

fn find_entry<'a>(
    list: &'a [HistoryEntry],
    tx: &str,
    entry_id: Option<&str>,
) -> Option<&'a HistoryEntry> {
    if let Some(id) = entry_id.map(str::trim).filter(|s| !s.is_empty()) {
        return list
            .iter()
            .find(|e| e.id == id && entry_tx(e).eq_ignore_ascii_case(tx));
    }
    list.iter()
        .find(|e| entry_tx(e).eq_ignore_ascii_case(tx))
}

fn build_for_entry(
    chain_id: u64,
    tx: &str,
    entry: &HistoryEntry,
    root_owner: Option<&WalletOwner>,
    load_mandate: impl FnOnce(&WalletOwner, &str, u64, &str) -> Option<SignedNote>,
) -> Result<String, String> {
    let receipt = entry.receipt.clone();
    let mandate = match root_owner {
        Some(owner)
            if !entry.mandate.is_empty()
                && !entry.agent.is_empty()
                && entry.from.eq_ignore_ascii_case(owner.as_str()) =>
        {
            load_mandate(owner, &entry.agent, chain_id, &entry.mandate)
        }
        _ => None,
    };
    build_verify_link(chain_id, tx, mandate.as_ref(), receipt.as_ref()).ok_or_else(|| {
        ts!(
            "검증 링크를 만들 수 없는 거래입니다.",
            "Can't build a verification link for this transaction."
        )
        .into()
    })
}

/// 지정 거래(`tx`, 선택 `entry_id`)의 무서버 결제 검증 링크(`#v=1&...`)를 만든다.
/// 활성 네트워크·계정 내역에 실제로 있는 거래만 허용해 네트워크 전환 직후 오생성을 막는다.
#[tauri::command]
pub(crate) fn get_verify_link(tx: String, entry_id: Option<String>) -> Result<String, String> {
    let tx = tx.trim();
    let chain_id = crate::chain::active_chain().chain_id;
    let (_, list) = full_history()?;
    let entry = find_entry(&list, tx, entry_id.as_deref()).ok_or_else(|| {
        ts!(
            "현재 네트워크 내역에서 이 거래를 찾지 못했습니다.",
            "Couldn't find this transaction in the active network's history."
        )
    })?;
    let owner = crate::wallet::identity::current_root_owner().ok();
    build_for_entry(
        chain_id,
        tx,
        entry,
        owner.as_ref(),
        crate::agents::mandate_note_by_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{
        mandate_signing_bytes, receipt_signing_bytes, MandateBody, ReceiptBody, BASE_MAINNET_ID,
        BASE_SEPOLIA_ID, MANDATE_KIND, RECEIPT_KIND,
    };
    use alloy::primitives::hex;
    use alloy::signers::{local::PrivateKeySigner, SignerSync};

    const OWNER_KEY: &str = "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
    const AGENT_KEY: &str = "0x59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";

    fn signed_mandate(owner_signer: &PrivateKeySigner, agent_addr: &str) -> SignedNote {
        let owner = owner_signer.address().to_string().to_ascii_lowercase();
        let body = MandateBody {
            v: 1,
            kind: MANDATE_KIND.into(),
            id: "m-1700000000-01020304".into(),
            chain_id: BASE_MAINNET_ID,
            owner: owner.clone(),
            agent: "claude-code".into(),
            agent_address: agent_addr.into(),
            budget: "10000000".into(),
            daily: "5000000".into(),
            sellers: vec!["https://api.example.com".into()],
            expires_at: 1_700_086_400,
            issued_at: 1_700_000_000,
            prev: String::new(),
            revoked: false,
            auto_per_tx: None,
        };
        let message = serde_json::to_string(&body).unwrap();
        let sig = owner_signer
            .sign_message_sync(&mandate_signing_bytes(&message))
            .unwrap();
        SignedNote {
            message,
            signer: owner,
            sig: hex::encode_prefixed(sig.as_bytes()),
        }
    }

    fn signed_receipt(agent_signer: &PrivateKeySigner, tx: &str, nonce: &str) -> SignedNote {
        let agent_addr = agent_signer.address().to_string().to_ascii_lowercase();
        let body = ReceiptBody {
            v: 1,
            kind: RECEIPT_KIND.into(),
            chain_id: BASE_MAINNET_ID,
            nonce: nonce.into(),
            settle_tx: tx.into(),
            pay_to: "0x1111111111111111111111111111111111111111".into(),
            amount: "0.25".into(),
            method: "GET".into(),
            url: "https://api.example.com/v1/search".into(),
            received_at: 1_700_000_120,
            sha256: "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9".into(),
            bytes: 11,
            content_type: "text/plain".into(),
            project: "research".into(),
            agent: "claude-code".into(),
        };
        let message = serde_json::to_string(&body).unwrap();
        let sig = agent_signer
            .sign_message_sync(&receipt_signing_bytes(&message))
            .unwrap();
        SignedNote {
            message,
            signer: agent_addr,
            sig: hex::encode_prefixed(sig.as_bytes()),
        }
    }

    #[test]
    fn mandate_only_attached_for_root_owner_account() {
        let owner_s: PrivateKeySigner = OWNER_KEY.parse().unwrap();
        let agent_s: PrivateKeySigner = AGENT_KEY.parse().unwrap();
        let owner = WalletOwner::parse(&owner_s.address().to_string()).unwrap();
        let agent_addr = agent_s.address().to_string().to_ascii_lowercase();
        let tx = format!("0x{}", "aa".repeat(32));
        let nonce = format!("0x{}", "bb".repeat(32));
        let mandate = signed_mandate(&owner_s, &agent_addr);
        let receipt = signed_receipt(&agent_s, &tx, &nonce);

        let root_entry = HistoryEntry {
            id: "e-1".into(),
            from: owner.as_str().into(),
            status: "settled".into(),
            settle_tx: tx.clone(),
            agent: "claude-code".into(),
            mandate: "m-1700000000-01020304".into(),
            receipt: Some(receipt.clone()),
            ..Default::default()
        };
        let url = build_for_entry(
            BASE_MAINNET_ID,
            &tx,
            &root_entry,
            Some(&owner),
            |_, _, _, _| Some(mandate.clone()),
        )
        .unwrap();
        assert!(url.contains("&m=") && url.contains("&r="));

        // 보조 계정(계정 1 등) 결제에는 계정 0 위임장을 붙이지 않는다.
        let mut sub_entry = root_entry;
        sub_entry.from = "0x3c44cdddb6a900fa2b585dd299e03d12fa4293bc".into();
        let sub_url = build_for_entry(
            BASE_MAINNET_ID,
            &tx,
            &sub_entry,
            Some(&owner),
            |_, _, _, _| Some(mandate.clone()),
        )
        .unwrap();
        assert!(!sub_url.contains("&m=") && sub_url.contains("&r="));
    }

    #[test]
    fn find_entry_requires_exact_id_when_given_and_rejects_bad_tx() {
        let tx = format!("0x{}", "cc".repeat(32));
        let a = HistoryEntry {
            id: "id-a".into(),
            status: "settled".into(),
            settle_tx: tx.clone(),
            project: "p1".into(),
            ..Default::default()
        };
        let b = HistoryEntry {
            id: "id-b".into(),
            status: "settled".into(),
            settle_tx: tx.clone(),
            project: "p2".into(),
            ..Default::default()
        };
        let list = [a.clone(), b];
        assert_eq!(find_entry(&list, &tx, Some("id-b")).unwrap().project, "p2");
        assert!(find_entry(&list, &tx, Some("id-missing")).is_none());
        assert!(build_for_entry(BASE_SEPOLIA_ID, "not-a-tx", &a, None, |_, _, _, _| None).is_err());
    }

    #[test]
    fn rust_and_js_golden_vector_file_stays_in_sync() {
        let owner_s: PrivateKeySigner = OWNER_KEY.parse().unwrap();
        let agent_s: PrivateKeySigner = AGENT_KEY.parse().unwrap();
        let other_s: PrivateKeySigner =
            "0x5de4111afa1a4b94908f83103eb1f1706367c2e68ca870fc3fb9a804cdab365a"
                .parse()
                .unwrap();
        let agent_addr = agent_s.address().to_string().to_ascii_lowercase();
        let tx = format!("0x{}", "aa".repeat(32));
        let nonce = format!("0x{}", "bb".repeat(32));
        let mandate = signed_mandate(&owner_s, &agent_addr);
        let receipt = signed_receipt(&agent_s, &tx, &nonce);
        let unlinked_receipt = signed_receipt(&other_s, &tx, &nonce);
        let link = build_verify_link(BASE_MAINNET_ID, &tx, Some(&mandate), Some(&receipt)).unwrap();

        let expected = serde_json::json!({
            "chainId": BASE_MAINNET_ID,
            "tx": tx,
            "nonce": nonce,
            "owner": owner_s.address().to_string().to_ascii_lowercase(),
            "agentAddress": agent_addr,
            "payTo": "0x1111111111111111111111111111111111111111",
            "amountUnits": "250000",
            "erc8021Suffix": alloy::hex::encode_prefixed(kura_shared::erc8021::kura_data_suffix()),
            "mandate": mandate,
            "receipt": receipt,
            "unlinkedReceipt": unlinked_receipt,
            "verifyLink": link,
        });

        let vector_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../docs/verify/test/vectors.json");
        let actual: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&vector_path).expect("docs/verify/test/vectors.json"))
                .expect("valid vectors.json");
        assert_eq!(
            actual,
            expected,
            "docs/verify/test/vectors.json must match Rust signatures:\n{}",
            serde_json::to_string_pretty(&expected).unwrap()
        );
    }
}
