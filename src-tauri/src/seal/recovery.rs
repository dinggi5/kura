use super::{
    anchor,
    diff::{Review, SealCheck, SealState},
    gate, invalid,
    model::{Chains, SealSnapshot, SealV1, SealedSettings},
    registry::{self, Registry},
    snapshot::{write_settings, Current, Disk},
    storage, STALE,
};
use crate::{
    finance::{self, FINANCE_GATE},
    policy::TrustedSeller,
    settings::{self, Settings},
    wallet::{self, protection::WalletProtection, EncryptedWallet},
};
use alloy::signers::local::PrivateKeySigner;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Initialize,
    Restore,
    Accept,
    Reset,
}

/// 새 지갑 전용. 일반 해제·검사 경로에서 누락된 기록을 이 함수로 채우지 않는다.
/// 호출자가 봉인 잠금을 보유한다.
pub(crate) fn bootstrap(w: &EncryptedWallet, phrase: &str) -> Result<(), String> {
    let (owner, root) = wallet::identity::verify_encrypted_and_derive(phrase, w, 0)?;
    let id = w.protection()?.id()?;
    let result = (|| {
        let before = Disk::read()?;
        if wallet::read_encrypted()?.fingerprint() != w.fingerprint() {
            return Err(invalid());
        }
        // 이전 지갑의 등록부는 새 기준으로 옮기지 않는다. 키 파일은 남겨 다시 연결할 때 재등록한다.
        if !matches!(before.agents, storage::FileData::Missing) {
            registry::write(None)?;
        }
        // 바인딩이 미러 불일치를 덮어쓰기 전에 원본을 검증한다.
        let expected = super::snapshot::initial_settings(&before.settings, &owner)?;
        settings::bind_wallet_owner_and_reset_auto(&owner)?;
        let disk = Disk::read()?;
        let s: Settings = serde_json::from_slice(disk.settings.bytes()?).map_err(|_| invalid())?;
        if !s.wallet_owner_matches(&owner) || SealedSettings::parse(&s, &owner)? != expected {
            return Err(invalid());
        }
        let snapshot = SealSnapshot {
            settings: expected,
            trusted: Chains::default(),
            agents: None,
            trusted_sellers: None,
        };
        let record = SealV1::sign(snapshot, id, 1, &root)?;
        write_settings(&s)?;
        // 같은 시드의 이전 신뢰 목록은 검토용으로만 남긴다. 새 기준에는 포함하지 않는다.
        let prior = disk.current(&owner, true)?.snapshot;
        disk.write_trusted(&owner, &prior.trusted, prior.trusted_sellers.as_ref())?;
        if prior.trusted != record.snapshot.trusted
            || prior.trusted_sellers.is_some()
            || prior.agents.is_some()
        {
            persist(w, &record, &prior, &root, false)?;
            storage::block(&owner, id, SealState::Changed);
            return Ok(());
        }
        finish(w, &record, true, &root, false).map(|_| ())
    })();
    if result.is_err() {
        storage::block(&owner, id, SealState::WriteFailed);
    }
    result
}

/// 구형 암호문은 항상 교체한다. 권한이 남아 있으면 서명은 사용자의 검토 뒤로 미룬다.
pub(crate) fn upgrade_legacy(
    w: &EncryptedWallet,
    prepared: EncryptedWallet,
    phrase: &str,
) -> Result<EncryptedWallet, String> {
    let (owner, root) = wallet::identity::verify_encrypted_and_derive(phrase, w, 0)?;
    let _guard = storage::guard();
    let view = Review::read()?;
    if view.wallet.fingerprint() != w.fingerprint() || w.protection()? != WalletProtection::Legacy {
        return Err(STALE.into());
    }
    let upgraded = wallet::upgrade_to_v4_strict(w, prepared, phrase)?;
    let id = upgraded.protection()?.id()?;
    let Some(current) = view.current else {
        storage::block(&owner, id, SealState::Invalid);
        return Err(gate::BLOCKED.into());
    };
    let snapshot = current.snapshot;
    let limits = &snapshot.settings.limits_by_chain;
    let pending = limits.main.auto_approve_usdc != "0"
        || limits.test.auto_approve_usdc != "0"
        || limits.main.auto_daily_usdc.is_some()
        || limits.test.auto_daily_usdc.is_some()
        || view.disk.has_unassigned_trust()
        || !snapshot.trusted.main.is_empty()
        || !snapshot.trusted.test.is_empty()
        || snapshot.trusted_sellers.is_some()
        || snapshot.agents.is_some()
        || !matches!(view.disk.seal, storage::FileData::Missing)
        || anchor::verdict(&owner, WalletProtection::Legacy, None) != anchor::Verdict::Fresh;
    let result = (|| {
        if Disk::read()?.files().map(storage::FileData::evidence)
            != view.disk.files().map(storage::FileData::evidence)
        {
            return Err(STALE.into());
        }
        write_settings(&current.settings)?;
        view.disk
            .write_trusted(&owner, &snapshot.trusted, snapshot.trusted_sellers.as_ref())?;
        if pending {
            storage::block(&owner, id, SealState::Uninitialized);
            return Err(gate::BLOCKED.into());
        }
        let record = SealV1::sign(snapshot, id, 1, &root)?;
        finish(&upgraded, &record, true, &root, true)?;
        Ok(upgraded)
    })();
    if result.as_ref().is_err_and(|e| e != gate::BLOCKED) {
        storage::block(&owner, id, SealState::WriteFailed);
    }
    result
}

fn persist(
    w: &EncryptedWallet,
    record: &SealV1,
    expected: &SealSnapshot,
    root: &PrivateKeySigner,
    from_legacy_wallet: bool,
) -> Result<(), String> {
    let verify_current = || {
        let disk = Disk::read()?;
        if wallet::read_encrypted()?.fingerprint() != w.fingerprint()
            || disk.current(&record.owner, false)?.snapshot != *expected
        {
            return Err(STALE.into());
        }
        Ok::<_, String>(disk)
    };
    verify_current()?;
    storage::save(record)?;
    let disk = verify_current()?;
    let saved = SealV1::decode(disk.seal.bytes()?)?;
    saved.verify(&record.owner, record.wallet_id.0)?;
    if super::model::json_hash(&saved) != super::model::json_hash(record) {
        return Err(STALE.into());
    }
    anchor::record(record, root, from_legacy_wallet)
}

pub(super) fn finish(
    w: &EncryptedWallet,
    record: &SealV1,
    recover: bool,
    root: &PrivateKeySigner,
    from_legacy_wallet: bool,
) -> Result<SealCheck, String> {
    persist(w, record, &record.snapshot, root, from_legacy_wallet)?;
    storage::authenticate(record, w.fingerprint(), recover, root)?;
    let check = Review::read()?.check;
    if check.state != SealState::Ok {
        return Err(invalid());
    }
    gate::notify(false);
    Ok(check)
}

type Sellers = Option<Chains<Vec<TrustedSeller>>>;
type Plan = (Settings, Chains<Vec<String>>, Sellers, Option<Registry>);

/// 체인별 외부 변경 수용 검증에서 레거시 자율 한도를 허용할지 판정한다.
/// 최초 봉인(`Uninitialized`)이거나 기존 서명 봉인(`record`)과 해당 체인 한도가 동일할 때만 보존을 허용한다.
fn chain_allows_legacy_auto(
    state: SealState,
    record: Option<&SealV1>,
    current: &Current,
    chain_id: u64,
) -> bool {
    state == SealState::Uninitialized
        || record.is_some_and(|r| {
            r.snapshot.settings.limits_by_chain.get(chain_id).ok()
                == current.snapshot.settings.limits_by_chain.get(chain_id).ok()
        })
}

/// 외부 변경 수용(`Accept`)은 바뀐 체인에 현행 한도 불변식을 강제하고, 기존 봉인과 같은 체인은 보존된 레거시 조합을 허용한다.
pub(super) fn accept_limits_valid(
    state: SealState,
    record: Option<&SealV1>,
    current: Option<&Current>,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    super::CHAINS.into_iter().all(|id| {
        crate::settings::validate_chain_limits_with(
            id,
            &current.settings.limits_for(id),
            chain_allows_legacy_auto(state, record, current, id),
        )
        .is_ok()
    })
}

fn plan(review: &Review, action: Action) -> Result<Plan, String> {
    if action != Action::Reset && !review.disk.can_write_trusted() {
        return Err(invalid());
    }
    let legacy = review.check.state == SealState::Uninitialized;
    let raw = || {
        review
            .disk
            .settings
            .bytes()
            .ok()
            .and_then(|b| serde_json::from_slice::<Settings>(b).ok())
            .unwrap_or_default()
    };
    match action {
        Action::Initialize | Action::Accept => {
            if (action == Action::Initialize) != legacy || !review.check.can_accept {
                return Err(invalid());
            }
            let current = review.current.as_ref().ok_or_else(invalid)?;
            for id in super::CHAINS {
                let allow_legacy_auto = chain_allows_legacy_auto(
                    review.check.state,
                    review.record.as_ref(),
                    current,
                    id,
                );
                crate::settings::validate_chain_limits_with(
                    id,
                    &current.settings.limits_for(id),
                    allow_legacy_auto,
                )?;
            }
            let s = &current.snapshot;
            Ok((
                current.settings.clone(),
                s.trusted.clone(),
                s.trusted_sellers.clone(),
                s.agents.clone(),
            ))
        }
        Action::Restore => {
            if !review.check.can_restore {
                return Err(invalid());
            }
            let snapshot = &review.record.as_ref().ok_or_else(invalid)?.snapshot;
            // RPC는 해시만 보관한다. 이전 URL이 없으면 공식 RPC로 복귀하고 새로 서명한다.
            Ok((
                snapshot.settings.restore(raw())?,
                snapshot.trusted.clone(),
                snapshot.trusted_sellers.clone(),
                snapshot.agents.clone(),
            ))
        }
        Action::Reset => {
            if !review.check.can_reset {
                return Err(invalid());
            }
            let old = raw();
            let chain_id = review.check.reset_chain_id;
            let s = Settings {
                wallet_owner: Some(review.owner.to_string()),
                chain_id,
                lang: old.lang,
                fiat: old.fiat,
                autostart: old.autostart,
                auto_check_update: old.auto_check_update,
                ..Settings::default()
            };
            // 등록부를 비우고 키도 지워 이전 등록이 새 기준에 남지 않게 한다.
            Ok((s.hydrated(), Chains::default(), None, None))
        }
    }
}

fn next_record(
    view: &Review,
    action: Action,
    id: [u8; 16],
    root: &PrivateKeySigner,
) -> Result<(Settings, SealV1), String> {
    let (settings, trusted, trusted_sellers, agents) = plan(view, action)?;
    let snapshot = SealSnapshot {
        settings: SealedSettings::parse(&settings, &view.owner)?,
        trusted,
        agents,
        trusted_sellers,
    };
    let seq = match &view.record {
        Some(r) => r.seq.checked_add(1).ok_or_else(invalid)?,
        None => 1,
    };
    Ok((settings, SealV1::sign(snapshot, id, seq, root)?))
}

pub(super) fn run(action: Action, password: &str, expected: &str) -> Result<SealCheck, String> {
    let permit = finance::wallet_mutation()?;
    // 명시적 복구 승인에서는 이전 키체인 오류 백오프를 비워 최신 키체인 상태로 검증한다.
    anchor::invalidate_failed_all();
    if let Ok(owner) = wallet::identity::current_root_owner() {
        crate::checkpoint_key::invalidate_failed(&owner);
    }
    let reviewed = {
        let _guard = storage::guard();
        let r = Review::read().map_err(|_| STALE)?;
        r.expect(expected)?;
        r
    };
    let w = &reviewed.wallet;
    let unlocked = wallet::decrypt_protected(w, password)?;
    let (_, root) = wallet::identity::verify_encrypted_and_derive(&unlocked.phrase, w, 0)?;
    {
        let _guard = storage::guard();
        Review::read().map_err(|_| STALE)?.expect(expected)?;
    }
    let rotate = reviewed.record.is_none();
    let prepared = if rotate {
        Some(w.prepare_v4(password, &unlocked)?)
    } else {
        None
    };
    let id = prepared.as_ref().unwrap_or(w).protection()?.id()?;
    let (settings, record) = next_record(&reviewed, action, id, &root)?;
    record.encode()?; // 지갑 교체 전에 봉인 파일 크기를 확인한다.
    let _guard = storage::guard();
    let latest = Review::read().map_err(|_| STALE)?;
    latest.expect(expected)?;
    crate::session::clear();
    let result = (|| {
        let target = if let Some(prepared) = prepared {
            FINANCE_GATE.bump_wallet_epoch(&permit);
            wallet::upgrade_to_v4_strict(w, prepared, &unlocked.phrase)?
        } else {
            latest.wallet
        };
        write_settings(&settings)?;
        if action == Action::Reset {
            latest.disk.reset_trusted(&reviewed.owner)?;
            registry::discard_keys();
        } else {
            latest.disk.write_trusted(
                &reviewed.owner,
                &record.snapshot.trusted,
                record.snapshot.trusted_sellers.as_ref(),
            )?;
        }
        registry::write(record.snapshot.agents.as_ref())?;
        // upgrade_legacy 지연 경로는 이미 v4로 교체된 뒤 Uninitialized에 머물므로 상태 기준으로 판정한다.
        let from_legacy = reviewed.check.state == SealState::Uninitialized;
        finish(&target, &record, true, &root, from_legacy)
    })();
    if result.is_err() {
        storage::block(&reviewed.owner, id, SealState::WriteFailed);
        if let Ok(old) = unlocked.protection.id() {
            storage::block(&reviewed.owner, old, SealState::WriteFailed);
        }
    }
    result
}
