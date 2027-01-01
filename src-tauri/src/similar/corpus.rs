// 거래 이력은 계정별로 결제와 송금을 각각 최근 200건까지 사용한다.
use super::AddressSource;
use crate::history::corpus::{is_payment, GuardScope, OwnerHistory};
use crate::policy::{self, normalize_evm_address, sanitize_display_label};
use std::collections::BTreeMap;

const RECENT_LIMIT: usize = 200;

#[derive(Default)]
pub(super) struct Corpus {
    pub addresses: BTreeMap<String, (AddressSource, String, String)>,
    pub trusted_error: bool,
    pub corpus_error: bool,
}

impl Corpus {
    pub fn collect(scope: &GuardScope, history: &OwnerHistory) -> Self {
        let mut corpus = Self {
            corpus_error: !history.accounts_verified,
            ..Self::default()
        };
        for account in &history.accounts {
            if !history.accounts_verified && account.index != 0 {
                continue;
            }
            corpus.insert(&account.address, AddressSource::Account, &account.label);
        }
        // 금고는 큰 금액이 오가는 주소라 연결 정보를 읽지 못하면 비교가 불완전하다고 알린다.
        match crate::vault::connected_address(&scope.root_owner, scope.chain_id) {
            Ok(Some(addr)) => {
                corpus.insert(&addr, AddressSource::Vault, "");
            }
            Ok(None) => {}
            Err(_) => corpus.corpus_error = true,
        }
        // 허용 판매자의 수취 주소도 사용자가 고른 주소라 신뢰 주소와 같은 비교 기준에 넣는다.
        match crate::trusted::checked_known_addrs(scope.chain_id, &scope.root_owner) {
            Ok(addresses) => {
                for addr in addresses {
                    corpus.insert(&addr, AddressSource::Trusted, "");
                }
            }
            Err(_) => corpus.trusted_error = true,
        }
        for rows in &history.rows {
            for payment in [true, false] {
                let mut count = 0;
                for e in rows
                    .iter()
                    .filter(|e| e.vault_action.is_empty() && is_payment(e) == payment)
                {
                    let (source, label) = if payment {
                        let host = if e.origin.is_empty() {
                            ""
                        } else if crate::history::guard::is_normalized_origin(&e.origin) {
                            policy::origin_host(&e.origin)
                        } else {
                            corpus.corpus_error = true;
                            ""
                        };
                        (AddressSource::Payment, host)
                    } else {
                        (AddressSource::Send, "")
                    };
                    if corpus.insert_with_id(&e.to, source, label, &e.id) {
                        count += 1;
                        if count == RECENT_LIMIT {
                            break;
                        }
                    }
                }
            }
        }
        corpus
    }

    pub fn insert(&mut self, raw: &str, source: AddressSource, label: &str) -> bool {
        self.insert_with_id(raw, source, label, "")
    }

    fn insert_with_id(&mut self, raw: &str, source: AddressSource, label: &str, id: &str) -> bool {
        let Ok(address) = normalize_evm_address(raw) else {
            if source == AddressSource::Trusted {
                self.trusted_error = true;
            } else {
                self.corpus_error = true;
            }
            return false;
        };
        if self
            .addresses
            .get(&address)
            .is_none_or(|(old, _, _)| source < *old)
        {
            self.addresses.insert(
                address,
                (source, sanitize_display_label(label, 80), id.into()),
            );
        }
        true
    }
}
