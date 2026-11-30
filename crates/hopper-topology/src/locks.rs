//! Compare the resolved account keys reported by two jsonParsed messages.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use solana_pubkey::Pubkey;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize)]
pub struct ParsedAccount {
    #[serde(deserialize_with = "read_pubkey")]
    pub pubkey: Pubkey,
    pub signer: bool,
    pub writable: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LockOverlap {
    #[serde(serialize_with = "write_pubkey")]
    pub pubkey: Pubkey,
    pub left_writable: bool,
    pub right_writable: bool,
    pub left_fee_payer: bool,
    pub right_fee_payer: bool,
}

fn read_pubkey<'de, D: Deserializer<'de>>(d: D) -> Result<Pubkey, D::Error> {
    String::deserialize(d)?
        .parse()
        .map_err(serde::de::Error::custom)
}

pub(crate) fn write_pubkey<S: Serializer>(key: &Pubkey, s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(key)
}

fn indexed(accounts: &[ParsedAccount]) -> Result<BTreeMap<Pubkey, bool>, &'static str> {
    if !accounts
        .first()
        .is_some_and(|payer| payer.signer && payer.writable)
    {
        return Err("expected a writable signer at fee-payer index zero");
    }
    let mut keys = BTreeMap::new();
    for account in accounts {
        if keys.insert(account.pubkey, account.writable).is_some() {
            return Err("resolved message contains a duplicate account key");
        }
    }
    Ok(keys)
}

/// Shared keys with at least one declared writer, in public-key byte order.
/// Account lists must be complete and retain message order, including loaded keys.
pub fn conflicting_accounts(
    left: &[ParsedAccount],
    right: &[ParsedAccount],
) -> Result<Vec<LockOverlap>, &'static str> {
    let left_keys = indexed(left)?;
    let right_keys = indexed(right)?;
    let mut conflicts = Vec::new();
    for (pubkey, left_writable) in left_keys {
        if let Some(&right_writable) = right_keys.get(&pubkey) {
            if left_writable || right_writable {
                conflicts.push(LockOverlap {
                    pubkey,
                    left_writable,
                    right_writable,
                    left_fee_payer: pubkey == left[0].pubkey,
                    right_fee_payer: pubkey == right[0].pubkey,
                });
            }
        }
    }
    Ok(conflicts)
}
