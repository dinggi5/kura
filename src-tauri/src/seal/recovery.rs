use super::{
    diff::{Review, SealCheck, SealState},
    gate, invalid,
    model::{Chains, SealSnapshot, SealV1, SealedSettings},
    snapshot::{write_settings, Disk},
    storage, STALE,
};
use crate::{
    finance::{self, FINANCE_GATE},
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
        if before.agents || wallet::read_encrypted()?.fingerprint() != w.fingerprint() {
            return Err(invalid());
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
        };
        let record = SealV1::sign(snapshot, id, 1, &root)?;
        write_settings(&s)?;
        // 같은 시드의 이전 신뢰 목록은 검토용으로만 남긴다. 새 기준에는 포함하지 않는다.
        let prior = disk.current(&owner, true)?.snapshot;
        disk.write_trusted(&owner, &prior.trusted)?;
        if prior.trusted != record.snapshot.trusted {
            persist(w, &record, &prior)?;
            storage::block(&owner, id, SealState::Changed);
            return Ok(());
        }
        finish(w, &record, true).map(|_| ())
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
        || view.disk.has_unassigned_trust()
        || !snapshot.trusted.main.is_empty()
        || !snapshot.trusted.test.is_empty()
        || !matches!(view.disk.seal, storage::FileData::Missing);
    let result = (|| {
        if Disk::read()?.files().map(storage::FileData::evidence)
            != view.disk.files().map(storage::FileData::evidence)
        {
            return Err(STALE.into());
        }
        write_settings(&current.settings)?;
        view.disk.write_trusted(&owner, &snapshot.trusted)?;
        if pending {
            storage::block(&owner, id, SealState::Uninitialized);
            return Err(gate::BLOCKED.into());
        }
        let record = SealV1::sign(snapshot, id, 1, &root)?;
        finish(&upgraded, &record, true)?;
        Ok(upgraded)
    })();
    if result.as_ref().is_err_and(|e| e != gate::BLOCKED) {
        storage::block(&owner, id, SealState::WriteFailed);
    }
    result
}

fn persist(w: &EncryptedWallet, record: &SealV1, expected: &SealSnapshot) -> Result<(), String> {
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
    Ok(())
}

pub(super) fn finish(
    w: &EncryptedWallet,
    record: &SealV1,
    recover: bool,
) -> Result<SealCheck, String> {
    persist(w, record, &record.snapshot)?;
    storage::authenticate(record, w.fingerprint(), recover)?;
    let check = Review::read()?.check;
    if check.state != SealState::Ok {
        return Err(invalid());
    }
    gate::notify(false);
    Ok(check)
}

fn plan(review: &Review, action: Action) -> Result<(Settings, Chains<Vec<String>>), String> {
    if review.disk.agents || (action != Action::Reset && !review.disk.can_write_trusted()) {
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
            Ok((current.settings.clone(), current.snapshot.trusted.clone()))
        }
        Action::Restore => {
            if !review.check.can_restore {
                return Err(invalid());
            }
            let snapshot = &review.record.as_ref().ok_or_else(invalid)?.snapshot;
            // RPC는 해시만 보관한다. 이전 URL이 없으면 공식 RPC로 복귀하고 새로 서명한다.
            Ok((snapshot.settings.restore(raw())?, snapshot.trusted.clone()))
        }
        Action::Reset => {
            if !review.check.can_reset {
                return Err(invalid());
            }
            let old = raw();
            let chain_id = review
                .disk
                .settings
                .bytes()
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
                .and_then(|v| v["chain_id"].as_u64())
                .filter(|id| super::CHAINS.contains(id))
                .or_else(|| review.record.as_ref().map(|r| r.snapshot.settings.chain_id))
                .unwrap_or(crate::policy::BASE_SEPOLIA_ID);
            let s = Settings {
                wallet_owner: Some(review.owner.to_string()),
                chain_id,
                lang: old.lang,
                autostart: old.autostart,
                auto_check_update: old.auto_check_update,
                ..Settings::default()
            };
            Ok((s.hydrated(), Chains::default()))
        }
    }
}

fn next_record(
    view: &Review,
    action: Action,
    id: [u8; 16],
    root: &PrivateKeySigner,
) -> Result<(Settings, SealV1), String> {
    let (settings, trusted) = plan(view, action)?;
    let snapshot = SealSnapshot {
        settings: SealedSettings::parse(&settings, &view.owner)?,
        trusted,
    };
    let seq = match &view.record {
        Some(r) => r.seq.checked_add(1).ok_or_else(invalid)?,
        None => 1,
    };
    Ok((settings, SealV1::sign(snapshot, id, seq, root)?))
}

pub(super) fn run(action: Action, password: &str, expected: &str) -> Result<SealCheck, String> {
    let permit = finance::wallet_mutation()?;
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
        } else {
            latest
                .disk
                .write_trusted(&reviewed.owner, &record.snapshot.trusted)?;
        }
        finish(&target, &record, true)
    })();
    if result.is_err() {
        storage::block(&reviewed.owner, id, SealState::WriteFailed);
        if let Ok(old) = unlocked.protection.id() {
            storage::block(&reviewed.owner, old, SealState::WriteFailed);
        }
    }
    result
}
