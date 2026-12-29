// x402 허용 판매자(origin·수취 주소 쌍) 조회·철회와 승인 창 허용 선택의 적격성 판정.
use super::{
    read_trusted_checked_for, save_list, store, trusted_guard, verify_trusted_chain,
    TrustedAddrs,
};
use crate::chain::active_chain;
use crate::history::guard::normalize_resource_url;
use crate::i18n::ts;
use crate::ipc::risk::{Risk, RiskReport, UnverifiedField};
use crate::ipc::PaymentRequest;
use crate::policy::{
    normalize_evm_address, TrustedSeller, WalletOwner, KIND_TRANSFER, KIND_X402,
    MAX_TRUSTED_SELLERS,
};
use crate::seal::change::SealChange;
use crate::seal::gate::BLOCKED;
use crate::wallet::identity::current_root_owner;

/// x402 요청의 허용 판매자 쌍(정규화 origin + 수취 주소, 국제화 도메인 거부).
pub(crate) fn request_seller(req: &PaymentRequest) -> Result<TrustedSeller, String> {
    let (origin, _) = normalize_resource_url(&req.resource)?;
    TrustedSeller::normalize(&origin, &req.to)
}

pub(crate) fn is_trusted_seller_for_owner(
    chain_id: u64,
    owner: &WalletOwner,
    seller: &TrustedSeller,
) -> bool {
    let _guard = trusted_guard();
    read_trusted_checked_for(chain_id)
        .is_ok_and(|(file, _)| store::sellers_for(&file, owner).binary_search(seller).is_ok())
}

#[tauri::command]
pub(crate) fn is_trusted_seller(resource: String, to: String) -> bool {
    let Ok(owner) = current_root_owner() else {
        return false;
    };
    let Ok((origin, _)) = normalize_resource_url(&resource) else {
        return false;
    };
    TrustedSeller::normalize(&origin, &to)
        .is_ok_and(|s| is_trusted_seller_for_owner(active_chain().chain_id, &owner, &s))
}

/// 허용 판매자 쌍을 철회한다. 좁히는 변경이라 열린 세션으로도 서명한다.
#[tauri::command]
pub(crate) fn remove_trusted_seller(
    origin: String,
    pay_to: String,
    password: Option<String>,
    expected_chain_id: Option<u64>,
) -> Result<TrustedAddrs, String> {
    let password = password.map(zeroize::Zeroizing::new);
    let permit = crate::finance::wallet_mutation()?;
    let mut change = SealChange::begin(&permit).map_err(|_| BLOCKED)?;
    let owner = current_root_owner()?;
    let chain = change.source().chain_id;
    verify_trusted_chain(active_chain().chain_id, chain)?;
    if expected_chain_id != Some(active_chain().chain_id) || expected_chain_id != Some(chain) {
        return Err(crate::seal::STALE.into());
    }
    let seller = TrustedSeller::normalize(&origin, &pay_to)?;
    let mut list = change.trusted_sellers_source()?.to_vec();
    let index = list
        .binary_search(&seller)
        .map_err(|_| crate::seal::STALE)?;
    list.remove(index);
    change.trusted_sellers(chain, &owner, &list)?;
    let addrs = change.trusted_source()?.to_vec();
    let keys = change.signing_keys(password)?;
    change.commit(&permit, keys.as_ref(), || {
        save_list(chain, &owner, addrs, list)
    })
}

fn not_trustable() -> String {
    ts!(
        "이 결제는 자율 결제 허용 목록에 넣을 수 없습니다. 허용 선택을 끄고 다시 승인해 주십시오.",
        "This payment can't be added to the autopay allow list. Turn off the allow option and approve again."
    )
    .into()
}

/// 허용 판정에 필요한 근거가 흔들리면 허용 목록에 넣지 않는다.
pub(super) fn risk_blocks_trust(kind: &str, risk: &Risk) -> bool {
    use UnverifiedField::*;
    match risk {
        Risk::Tainted { .. } => true,
        Risk::PayToChanged { .. } => kind == KIND_X402,
        Risk::Unverified { what } if kind == KIND_X402 => {
            matches!(what, Resource | Owner | History | Trusted | Taint)
        }
        Risk::Unverified { what } => matches!(what, Owner | Trusted | Taint),
        _ => false,
    }
}

/// 승인 창의 «허용 목록에 추가» 선택이 이 요청에 쓸 수 있는지 결제 전에 확인한다.
pub(crate) fn can_trust_request(req: &PaymentRequest, report: &RiskReport) -> Result<(), String> {
    if report.risks.iter().any(|r| risk_blocks_trust(&req.kind, r)) {
        return Err(not_trustable());
    }
    match req.kind.as_str() {
        KIND_X402 => {
            let seller = request_seller(req).map_err(|_| not_trustable())?;
            let owner = current_root_owner()?;
            let _guard = trusted_guard();
            let (file, _) = read_trusted_checked_for(active_chain().chain_id)
                .map_err(|_| not_trustable())?;
            let list = store::sellers_for(&file, &owner);
            if list.binary_search(&seller).is_err() && list.len() >= MAX_TRUSTED_SELLERS {
                return Err(ts!(
                    "허용 판매자가 너무 많습니다. 설정에서 쓰지 않는 판매자를 지운 뒤 다시 시도해 주십시오.",
                    "There are too many allowed sellers. Remove ones you don't use in Settings and try again."
                )
                .into());
            }
            Ok(())
        }
        KIND_TRANSFER => normalize_evm_address(&req.to)
            .map(|_| ())
            .map_err(|_| not_trustable()),
        _ => Err(not_trustable()),
    }
}
