// 거래 이력은 계정별로 결제와 송금을 각각 최근 200건까지 사용한다.
use super::AddressSource;
use crate::history::corpus::{is_payment, GuardScope, OwnerHistory};
use crate::policy::{self, normalize_evm_address, sanitize_display_label};
use crate::trusted::store::{addrs_for, parse_trusted_file};
use std::collections::BTreeMap;

const RECENT_LIMIT: usize = 200;

#[derive(Default)]
pub(super) struct Corpus {
    pub addresses: BTreeMap<String, (AddressSource, String, String)>,
    pub trusted_error: bool,
    pub corpus_error: bool,
}

fn trusted(scope: &GuardScope) -> Result<Vec<String>, ()> {
    let path = crate::store::jigap_dir()
        .map_err(|_| ())?
        .join(policy::chain_file_name(scope.chain_id, "trusted"));
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let file = parse_trusted_file(&raw).map_err(|_| ())?;
    Ok(addrs_for(&file, &scope.root_owner))
}

impl Corpus {
    pub fn collect(scope: &GuardScope, history: &OwnerHistory) -> Self {
        let mut corpus = Self::default();
        for account in &history.accounts {
            corpus.insert(&account.address, AddressSource::Account, &account.label);
        }
        match trusted(scope) {
            Ok(addresses) => {
                for addr in addresses {
                    corpus.insert(&addr, AddressSource::Trusted, "");
                }
            }
            Err(()) => corpus.trusted_error = true,
        }
        for rows in &history.rows {
            for payment in [true, false] {
                let mut count = 0;
                for e in rows.iter().filter(|e| is_payment(e) == payment) {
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
