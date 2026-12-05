use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct BuiltInstruction {
    program_id: String,
    keys: Vec<Meta>,
    data_hex: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Meta {
    pubkey: String,
    is_signer: bool,
    is_writable: bool,
}

#[derive(Deserialize)]
struct WireManifest {
    instructions: Vec<WireInstruction>,
    #[serde(default)]
    contexts: Vec<Context>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireInstruction {
    #[serde(flatten)]
    descriptor: Instruction,
    discriminator_bytes: Vec<u8>,
    args: Vec<Argument>,
}
#[derive(Deserialize)]
struct Context {
    instructions: Vec<String>,
    accounts: Vec<ContextAccount>,
}
#[derive(Deserialize)]
struct ContextAccount {
    name: String,
    optional: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Argument {
    encoding: String,
    size: usize,
    max_len: Option<usize>,
    element_size: Option<usize>,
}

fn payload(mut bytes: &[u8], args: &[Argument]) -> Result<(), String> {
    for arg in args {
        let size = match arg.encoding.as_str() {
            "fixed" if arg.size > 0 => arg.size,
            "fixed" => return Err("unknown fixed argument size".into()),
            "boundedVec" | "boundedString" => {
                let (count, rest) = bytes
                    .split_at_checked(2)
                    .ok_or("short bounded argument length")?;
                bytes = rest;
                let count = u16::from_le_bytes([count[0], count[1]]) as usize;
                if count > arg.max_len.ok_or("missing bounded argument maximum")? {
                    return Err("bounded argument exceeds manifest maximum".into());
                }
                let stride = if arg.encoding == "boundedString" {
                    1
                } else {
                    arg.element_size
                        .ok_or("missing bounded vector element size")?
                };
                if stride == 0 {
                    return Err("unknown bounded vector element size".into());
                }
                count
                    .checked_mul(stride)
                    .ok_or("bounded argument length overflow")?
            }
            // The rest of the data, with no count before it.
            "rest" => bytes.len(),
            other => return Err(format!("unsupported argument encoding {other}")),
        };
        let (value, rest) = bytes
            .split_at_checked(size)
            .ok_or("truncated instruction argument data")?;
        if arg.encoding == "boundedString" && std::str::from_utf8(value).is_err() {
            return Err("invalid UTF-8 in bounded string".into());
        }
        bytes = rest;
    }
    if !bytes.is_empty() {
        return Err("trailing instruction argument data".into());
    }
    Ok(())
}

fn fixed_positions<'a>(
    ix: &Instruction,
    manifest: &'a WireManifest,
) -> Result<&'a [ContextAccount], String> {
    let mut contexts = manifest
        .contexts
        .iter()
        .filter(|c| c.instructions.contains(&ix.name));
    let Some(ctx) = contexts.next() else {
        return if ix.accounts.is_empty() {
            Ok(&[])
        } else {
            Err("missing context to verify optional entry positions".into())
        };
    };
    if contexts.next().is_some() {
        return Err("ambiguous entry context".into());
    }
    if !ctx
        .accounts
        .iter()
        .map(|a| &a.name)
        .eq(ix.accounts.iter().map(|a| &a.name))
    {
        return Err("entry context disagrees with instruction account positions".into());
    }
    Ok(&ctx.accounts)
}

pub(super) fn resolve(
    input: BuiltInstruction,
    caller: Pubkey,
    payer: Pubkey,
    json: &str,
) -> Result<PlannedCall, String> {
    if address(&input.program_id)? != caller {
        return Err("entryInstruction programId must equal caller".into());
    }
    let m: WireManifest =
        serde_json::from_str(json).map_err(|e| format!("entryInstruction manifest: {e}"))?;
    if !input.data_hex.len().is_multiple_of(2)
        || !input.data_hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("dataHex must contain pairs of hexadecimal digits".into());
    }
    let data: Vec<u8> = (0..input.data_hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&input.data_hex[i..i + 2], 16).unwrap())
        .collect();
    let mut selected = None;
    for ix in &m.instructions {
        let disc = ix.discriminator_bytes.as_slice();
        if !(1..=8).contains(&disc.len()) {
            return Err("instruction discriminatorBytes length must be between 1 and 8".into());
        }
        if let Some(args) = data.strip_prefix(disc) {
            if selected.is_some() {
                return Err("ambiguous instruction discriminator".into());
            }
            selected = Some((ix, args));
        }
    }
    let (wire, args) = selected.ok_or("unknown or incomplete instruction discriminator")?;
    let ix = &wire.descriptor;
    if m.instructions
        .iter()
        .filter(|i| i.descriptor.name == ix.name)
        .count()
        != 1
    {
        return Err("ambiguous manifest instruction name".into());
    }
    let positions = fixed_positions(ix, &m)?;
    payload(args, &wire.args)?;
    if positions
        .iter()
        .skip(input.keys.len())
        .any(|role| !role.optional)
    {
        return Err("missing named entry account".into());
    }
    let extra = input.keys.len().saturating_sub(ix.accounts.len());
    if extra > ix.remaining_accounts_max.unwrap_or(0) {
        return Err("entry suffix exceeds manifest limit".into());
    }
    let mut names = BTreeSet::new();
    let mut roles = Vec::new();
    for (i, meta) in input.keys.into_iter().enumerate() {
        if positions.get(i).is_some_and(|p| p.optional)
            && address(&meta.pubkey)? == caller
            && (meta.is_signer || meta.is_writable)
        {
            return Err("optional program-ID placeholder must be read-only and unsigned".into());
        }
        let role = ix
            .accounts
            .get(i)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| format!("remaining[{}]", i - ix.accounts.len()));
        if !names.insert(role.clone()) {
            return Err(format!("ambiguous entry account label {role}"));
        }
        roles.push(bind(
            Binding {
                role,
                keys: Some(vec![meta.pubkey]),
                pda_seeds: None,
            },
            meta.is_signer,
            meta.is_writable,
            &caller,
        )?);
    }
    let call = PlannedCall {
        program: caller,
        instruction: ix.name.clone(),
        roles,
    };
    let access = caller_access(&call, payer)?;
    for ((expected, actual), position) in ix.accounts.iter().zip(&call.roles).zip(positions) {
        if position.optional && actual.keys[0] == caller {
            continue;
        }
        let rights = access[&actual.keys[0]];
        if expected.signer && !rights.tx_signer || expected.writable && !rights.writable {
            return Err(format!(
                "entryInstruction lacks required privileges for {}",
                expected.name
            ));
        }
    }
    Ok(call)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const PAYER: &str = "4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn";

    fn fixture() -> (Value, Value) {
        let caller = Pubkey::new_from_array([1; 32]).to_string();
        let page = Pubkey::new_from_array([4; 32]).to_string();
        let manifest = json!({"instructions":[{"name":"read","discriminatorBytes":[10,203],
            "args":[{"encoding":"fixed","size":2},{"encoding":"boundedString","size":0,"maxLen":3}],
            "accounts":[{"name":"actor","signer":true,"writable":false}],"remainingAccountsMax":1}],
            "contexts":[{"instructions":["read"],"accounts":[{"name":"actor","optional":false}]}]});
        let request = json!({"caller":caller,"feePayer":PAYER,"maxAccounts":3,
            "entryInstruction":{"programId":caller,"dataHex":"0acbffff010072","keys":[
                {"pubkey":PAYER,"isSigner":false,"isWritable":true},
                {"pubkey":page,"isSigner":false,"isWritable":true}]}});
        (request, manifest)
    }

    fn compile(r: &Value, m: &Value) -> Result<CallFootprint, String> {
        let caller = address(r["caller"].as_str().unwrap()).unwrap();
        plan(&r.to_string(), &BTreeMap::from([(caller, m.to_string())]))
    }

    /// A trailing byte slice is the rest of the data: any number of bytes,
    /// none of them a count.
    #[test]
    fn the_rest_of_the_data_is_any_length() {
        let (mut r, mut m) = fixture();
        m["instructions"][0]["args"] =
            json!([{"encoding":"fixed","size":2},{"encoding":"rest","size":0}]);
        for data in ["0acbffff", "0acbffffdeadbeef"] {
            r["entryInstruction"]["dataHex"] = json!(data);
            assert_eq!(compile(&r, &m).unwrap().entry.unwrap().instruction, "read");
        }
        // The fixed argument before it still has to be whole.
        r["entryInstruction"]["dataHex"] = json!("0acbff");
        assert!(compile(&r, &m).is_err());
    }

    #[test]
    fn resolves_multibyte_entry_and_preserves_order_flags_and_suffix() {
        let (r, m) = fixture();
        let result = compile(&r, &m).unwrap();
        assert!(result.calls.is_empty());
        let call = result.entry.unwrap();
        assert_eq!(call.instruction, "read");
        assert_eq!(call.roles.len(), 2);
        assert_eq!(call.roles[0].role, "actor");
        assert!(!call.roles[0].signer && call.roles[0].writable);
        assert_eq!(call.roles[1].role, "remaining[0]");
        assert_eq!(call.roles[1].keys, [Pubkey::new_from_array([4; 32])]);
        assert!(call.roles[1].writable);
        assert!(result
            .accounts
            .iter()
            .any(|a| a.pubkey == address(PAYER).unwrap() && a.signer));
    }

    #[test]
    fn rejects_ambiguous_or_malformed_built_entries() {
        let (r, m) = fixture();
        for (hex, error) in [
            ("0ac", "pairs"),
            ("GG", "pairs"),
            ("0a", "discriminator"),
            ("ff", "discriminator"),
            ("0acbff", "truncated"),
            ("0acbffff01", "short bounded"),
            ("0acbffff0400", "maximum"),
            ("0acbffff0100fe", "UTF-8"),
            ("0acbffff000000", "trailing"),
        ] {
            let mut v = r.clone();
            v["entryInstruction"]["dataHex"] = json!(hex);
            assert!(compile(&v, &m).unwrap_err().contains(error), "{hex}");
        }
        let mut v = r.clone();
        v["entryInstruction"]["keys"] = json!([]);
        assert!(compile(&v, &m).unwrap_err().contains("missing named"));
        let mut v = r.clone();
        let extra = v["entryInstruction"]["keys"][1].clone();
        v["entryInstruction"]["keys"]
            .as_array_mut()
            .unwrap()
            .push(extra.clone());
        assert!(compile(&v, &m).unwrap_err().contains("suffix"));
        let mut v = r.clone();
        v["entryInstruction"]["keys"][0] = extra;
        assert!(compile(&v, &m).unwrap_err().contains("required privileges"));
        let mut v = r.clone();
        v["entryInstruction"]["programId"] = json!(PAYER);
        assert!(compile(&v, &m).unwrap_err().contains("equal caller"));
        let mut v = r.clone();
        v["entry"] = json!({"program":r["caller"],"instruction":"read","bindings":[]});
        assert!(compile(&v, &m).unwrap_err().contains("either"));

        let mut v = m.clone();
        v["contexts"][0]["accounts"][0]["optional"] = json!(true);
        assert!(compile(&r, &v).is_ok());
        let mut omitted = r.clone();
        omitted["entryInstruction"]["keys"][0] =
            json!({"pubkey":r["caller"],"isSigner":false,"isWritable":false});
        let no_actor = compile(&omitted, &v).unwrap();
        assert!(!no_actor.entry.unwrap().roles[0].writable);
        omitted["entryInstruction"]["keys"][0]["isWritable"] = json!(true);
        assert!(compile(&omitted, &v).unwrap_err().contains("placeholder"));
        omitted["entryInstruction"]["keys"] = json!([]);
        assert!(compile(&omitted, &v)
            .unwrap()
            .entry
            .unwrap()
            .roles
            .is_empty());
        assert!(compile(&omitted, &m).unwrap_err().contains("missing named"));
        let mut v = m.clone();
        v["instructions"][0]["args"][0]["size"] = json!(0);
        assert!(compile(&r, &v).unwrap_err().contains("unknown fixed"));
        let mut v = m.clone();
        let mut another = v["instructions"][0].clone();
        another["name"] = json!("shorter");
        another["discriminatorBytes"] = json!([10]);
        v["instructions"].as_array_mut().unwrap().push(another);
        assert!(compile(&r, &v).unwrap_err().contains("ambiguous"));
        v["instructions"][1]["discriminatorBytes"] = json!([0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(compile(&r, &v).unwrap_err().contains("between 1 and 8"));
    }
}
