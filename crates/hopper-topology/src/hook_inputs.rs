use hopper_token_2022::hook::ExtraAccountMetaList;
use serde_json::{json, Value};

pub(super) fn analyze(bytes: &[u8]) -> Result<Value, String> {
    let list =
        ExtraAccountMetaList::unpack(bytes).map_err(|e| format!("invalid Execute list: {e:?}"))?;
    let inputs = list
        .execute_key_requirements()
        .map_err(|e| format!("invalid Execute key recipe: {e:?}"))?;
    Ok(json!({
        "entries": list.len(),
        "requiresAmount": inputs.amount,
        "requiresAccountData": inputs.account_data,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hopper_token_2022::hook::EXECUTE_DISCRIMINATOR;

    #[test]
    fn reports_amount_seed_and_refuses_a_malformed_execute_list() {
        let mut tlv = EXECUTE_DISCRIMINATOR.to_vec();
        tlv.extend_from_slice(&39u32.to_le_bytes());
        tlv.extend_from_slice(&1u32.to_le_bytes());
        let mut meta = [0; 35];
        meta[..4].copy_from_slice(&[1, 2, 8, 8]);
        tlv.extend_from_slice(&meta);
        assert_eq!(
            analyze(&tlv).unwrap(),
            json!({
                "entries": 1, "requiresAmount": true, "requiresAccountData": false
            })
        );
        tlv.pop();
        assert!(analyze(&tlv).is_err());
    }
}
