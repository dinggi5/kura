use super::{
    diff::{Review, SealState},
    invalid,
    model::{addresses, seller_chains, sellers, SealSnapshot, SealV1, SealedSettings},
    recovery,
    registry::{self, Registry},
    snapshot::Disk,
    storage, NEEDS_UNLOCK, STALE,
};
use crate::{
    finance::FinancePermit,
    policy::{TrustedSeller, WalletOwner},
    settings::Settings,
    wallet::protection::VerifiedSigners,
};

pub(crate) struct SealChange {
    before: SealSnapshot,
    source: Settings,
    candidate: SealSnapshot,
    expected_seq: u64,
    owner: WalletOwner,
    wallet_id: [u8; 16],
    fingerprint: [u8; 32],
    session_epoch: Option<u64>,
    /// 위임장 발급·확대처럼 등록부 변경이 결제 범위를 넓히는지(호출자가 본문을 비교해 정한다).
    agents_relax: bool,
}

// 변경 후보는 검증한 원본에서만 만든다. 이 안에서 설정·신뢰 잠금을 새로 획득한다.
impl SealChange {
    pub(crate) fn begin(_permit: &FinancePermit<'_>) -> Result<Self, String> {
        let _guard = storage::guard();
        let view = Review::read()?;
        if crate::finance::FINANCE_GATE.seal_blocked()
            || !matches!(view.check.state, SealState::Ok | SealState::Unverified)
        {
            return Err(invalid());
        }
        let record = view.record.ok_or_else(invalid)?;
        Ok(Self {
            source: view.current.ok_or_else(invalid)?.settings,
            candidate: record.snapshot.clone(),
            before: record.snapshot,
            expected_seq: record.seq,
            owner: view.owner,
            wallet_id: record.wallet_id.0,
            fingerprint: view.wallet.fingerprint(),
            session_epoch: None,
            agents_relax: false,
        })
    }

    /// merge_edit는 이 값에만 적용한다. 디스크를 다시 읽으면 외부 변경이 섞일 수 있다.
    pub(crate) fn source(&self) -> &Settings {
        &self.source
    }

    pub(crate) fn relaxes_policy(&self) -> bool {
        let old = &self.before.settings;
        let new = &self.candidate.settings;
        // 봉인에는 소수점과 선행 0이 없는 최소 단위 정수만 들어간다.
        let raised = |a: &str, b: &str| (a.len(), a) < (b.len(), b);
        let extended = |a: &str, b: &str| a != "0" && (b == "0" || raised(a, b));
        self.trust_added()
            || (self.agents_relax && self.before.agents != self.candidate.agents)
            || old.chain_id != new.chain_id
            || old.rpc_hash != new.rpc_hash
            || (old.auto_trusted_only && !new.auto_trusted_only)
            || (old.lock_on_blur && !new.lock_on_blur)
            || (old.agent_lookup && !new.agent_lookup)
            || extended(&old.auto_lock_mins, &new.auto_lock_mins)
            || super::CHAINS.into_iter().any(|id| {
                let (Ok(a), Ok(b)) = (old.limits_by_chain.get(id), new.limits_by_chain.get(id))
                else {
                    return true;
                };
                raised(&a.auto_approve_usdc, &b.auto_approve_usdc)
                    || raised(a.auto_daily(), b.auto_daily())
                    || extended(&a.single_usdc, &b.single_usdc)
                    || extended(&a.daily_usdc, &b.daily_usdc)
                    || extended(&a.single_eth, &b.single_eth)
                    // Sepolia에서 무제한을 해제할 때도 자율 가스비 상한은 높아질 수 있다.
                    || (a.single_eth == "0" && raised(&crate::transfer::prepare::DEFAULT_AUTO_FEE_WEI.to_string(), &b.single_eth))
                    || extended(&a.daily_eth, &b.daily_eth)
            })
    }

    /// 신뢰 주소나 허용 판매자 쌍이 하나라도 새로 생기면 자율 결제 범위가 넓어진다.
    fn trust_added(&self) -> bool {
        super::CHAINS.into_iter().any(|id| {
            let (Ok(old), Ok(new)) = (self.before.trusted.get(id), self.candidate.trusted.get(id))
            else {
                return true;
            };
            let (old_s, new_s) = (self.before.sellers_on(id), self.candidate.sellers_on(id));
            new.iter().any(|a| old.binary_search(a).is_err())
                || new_s.iter().any(|s| old_s.binary_search(s).is_err())
        })
    }

    pub(crate) fn signing_keys(
        &mut self,
        password: Option<String>,
    ) -> Result<Option<VerifiedSigners>, String> {
        let password = password.map(zeroize::Zeroizing::new);
        if self.before == self.candidate {
            return Ok(None);
        }
        if self.relaxes_policy() {
            let password = password.ok_or(NEEDS_UNLOCK)?;
            return crate::wallet::unlock_verified(&password).map(Some);
        }
        let epoch = crate::finance::FINANCE_GATE.session_epoch();
        if let Some(keys) = crate::session::session_signer(
            &self.owner,
            crate::session::auto_lock_secs(&self.source),
        ) {
            self.session_epoch = Some(epoch);
            return Ok(Some(keys));
        }
        password
            .map(|p| crate::wallet::unlock_verified(&p))
            .transpose()
    }

    pub(crate) fn trusted_source(&self) -> Result<&[String], String> {
        Ok(self.before.trusted.get(self.source.chain_id)?)
    }

    pub(crate) fn settings(&mut self, settings: &Settings) -> Result<(), String> {
        self.candidate.settings = SealedSettings::parse(settings, &self.owner)?;
        Ok(())
    }

    pub(crate) fn trusted(
        &mut self,
        chain: u64,
        owner: &WalletOwner,
        list: &[String],
    ) -> Result<(), String> {
        if owner != &self.owner || chain != self.before.settings.chain_id {
            return Err(STALE.into());
        }
        let trusted = &mut self.candidate.trusted;
        if chain == super::CHAINS[0] {
            trusted.main = addresses(list)?;
        } else {
            trusted.test = addresses(list)?;
        }
        Ok(())
    }

    /// 검증된 봉인의 현재 체인 허용 판매자 쌍(없으면 빈 목록).
    pub(crate) fn trusted_sellers_source(&self) -> Result<&[TrustedSeller], String> {
        if !super::CHAINS.contains(&self.source.chain_id) {
            return Err(super::invalid());
        }
        Ok(self.before.sellers_on(self.source.chain_id))
    }

    pub(crate) fn trusted_sellers(
        &mut self,
        chain: u64,
        owner: &WalletOwner,
        list: &[TrustedSeller],
    ) -> Result<(), String> {
        if owner != &self.owner || chain != self.before.settings.chain_id {
            return Err(STALE.into());
        }
        let current = self.candidate.trusted_sellers.take().unwrap_or_default();
        let list = sellers(list)?;
        let (main, test) = if chain == super::CHAINS[0] {
            (list, current.test)
        } else {
            (current.main, list)
        };
        self.candidate.trusted_sellers = seller_chains(main, test);
        Ok(())
    }

    pub(crate) fn owner(&self) -> &WalletOwner {
        &self.owner
    }

    /// 검증된 봉인의 등록부(없으면 None).
    pub(crate) fn agents_source(&self) -> Option<&Registry> {
        self.before.agents.as_ref()
    }

    /// 등록부 후보. `relaxes`가 한 번이라도 참이면 이 변경은 비밀번호로만 서명한다.
    pub(crate) fn agents(&mut self, agents: Option<Registry>, relaxes: bool) -> Result<(), String> {
        if let Some(agents) = &agents {
            registry::validate(agents)?;
        }
        self.candidate.agents = agents;
        self.agents_relax |= relaxes;
        Ok(())
    }

    /// save는 검토한 후보만 기록한다. 서명·디스크 검증이 끝나기 전에 성공을 반환하지 않는다.
    /// 정책을 넓히는 변경이 성공하면 봉인 잠금을 푼 직후 열린 자율 세션을 일괄 폐기한다.
    pub(crate) fn commit<T>(
        self,
        _permit: &FinancePermit<'_>,
        keys: Option<&VerifiedSigners>,
        save: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let relaxes = self.relaxes_policy();
        let result = {
            let _guard = storage::guard();
            let view = Review::read()?;
            let record = view.record.ok_or_else(invalid)?;
            if !matches!(view.check.state, SealState::Ok | SealState::Unverified)
                || view.wallet.fingerprint() != self.fingerprint
                || record.seq != self.expected_seq
                || record.snapshot != self.before
            {
                return Err(STALE.into());
            }
            let signer = if self.before == self.candidate {
                None
            } else {
                if let Some(epoch) = self.session_epoch {
                    if relaxes || !crate::session::is_live(epoch) {
                        return Err(NEEDS_UNLOCK.into());
                    }
                    crate::finance::FINANCE_GATE
                        .validate_session(epoch)
                        .map_err(|_| NEEDS_UNLOCK)?;
                }
                let keys = keys.ok_or(NEEDS_UNLOCK)?;
                if keys.owner != self.owner
                    || keys.protection.id()? != self.wallet_id
                    || keys.fingerprint != self.fingerprint
                {
                    return Err(STALE.into());
                }
                Some(&keys.seal)
            };
            let outcome = (|| {
                let value = save()?;
                if self.candidate.agents != self.before.agents {
                    registry::write(self.candidate.agents.as_ref())?;
                }
                let disk = Disk::read()?;
                if view.disk.seal.bytes()? != disk.seal.bytes()? {
                    return Err(STALE.into());
                }
                if let Some(signer) = signer {
                    if disk.current(&self.owner, false)?.snapshot != self.candidate {
                        return Err(STALE.into());
                    }
                    let next = SealV1::sign(
                        self.candidate,
                        self.wallet_id,
                        self.expected_seq.checked_add(1).ok_or_else(invalid)?,
                        signer,
                    )?;
                    recovery::finish(&view.wallet, &next, false, signer, false)?;
                } else {
                    let check = Review::read()?.check;
                    if !matches!(check.state, SealState::Ok | SealState::Unverified)
                        || crate::wallet::read_encrypted()?.fingerprint() != self.fingerprint
                    {
                        return Err(invalid());
                    }
                }
                Ok(value)
            })();
            if outcome.is_err() {
                storage::block(&self.owner, self.wallet_id, SealState::WriteFailed);
            }
            outcome
        };
        if result.is_ok() && relaxes {
            crate::session::clear();
        }
        result
    }
}
