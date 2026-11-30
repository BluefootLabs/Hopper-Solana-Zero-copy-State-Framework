//! Account requirements for a finite sequence of CPIs issued by one caller.
use serde::{Deserialize, Serialize, Serializer};
use solana_pubkey::Pubkey;
use std::collections::{BTreeMap, BTreeSet};
mod built_entry;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    caller: String,
    fee_payer: String,
    max_accounts: usize,
    entry: Option<Call>,
    entry_instruction: Option<built_entry::BuiltInstruction>,
    #[serde(default)]
    calls: Vec<Call>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    program: String,
    instruction: String,
    bindings: Vec<Binding>,
    remaining: Option<Vec<Suffix>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Binding {
    role: String,
    keys: Option<Vec<String>>,
    pda_seeds: Option<Vec<Vec<u8>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Suffix {
    role: String,
    keys: Option<Vec<String>>,
    pda_seeds: Option<Vec<Vec<u8>>>,
    signer: bool,
    writable: bool,
}

// Program manifests may contain additional layouts, args and policy metadata.
// The signer/writable fields are required, including when false.
#[derive(Deserialize)]
struct Manifest {
    instructions: Vec<Instruction>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Instruction {
    name: String,
    accounts: Vec<Role>,
    remaining_accounts_max: Option<usize>,
}
#[derive(Deserialize)]
struct Role {
    name: String,
    signer: bool,
    writable: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallFootprint {
    #[serde(serialize_with = "crate::locks::write_pubkey")]
    pub caller: Pubkey,
    #[serde(serialize_with = "crate::locks::write_pubkey")]
    pub fee_payer: Pubkey,
    /// Requested message privileges, in ascending public-key byte order.
    /// This order is for reporting, not the compiled message account order.
    pub accounts: Vec<AccountRequirement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<PlannedCall>,
    pub calls: Vec<PlannedCall>,
}

#[derive(Debug, Serialize)]
pub struct AccountRequirement {
    #[serde(serialize_with = "crate::locks::write_pubkey")]
    pub pubkey: Pubkey,
    pub signer: bool,
    pub writable: bool,
}

#[derive(Debug, Serialize)]
pub struct PlannedCall {
    #[serde(serialize_with = "crate::locks::write_pubkey")]
    pub program: Pubkey,
    pub instruction: String,
    /// In callee order, including repeated physical keys across positions.
    pub roles: Vec<PlannedRole>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedRole {
    pub role: String,
    #[serde(serialize_with = "write_choices")]
    pub keys: Vec<Pubkey>,
    pub signer: bool,
    pub writable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signer_source: Option<SignerSource>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SignerSource {
    Transaction,
    CallerPda { bump: u8 },
}

fn write_choices<S: Serializer>(keys: &[Pubkey], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(keys.iter().map(ToString::to_string))
}

fn address(text: &str) -> Result<Pubkey, String> {
    text.parse()
        .map_err(|_| format!("invalid public key '{text}'"))
}

fn bind(b: Binding, signer: bool, writable: bool, caller: &Pubkey) -> Result<PlannedRole, String> {
    let (keys, signer_source) = match (b.keys, b.pda_seeds) {
        (Some(keys), None) if !keys.is_empty() => {
            let keys = keys
                .iter()
                .map(|k| address(k))
                .collect::<Result<BTreeSet<_>, _>>()?;
            if signer && keys.iter().any(|k| !k.is_on_curve()) {
                return Err(format!("{} needs a transaction signer; an off-curve key requires explicit caller PDA seeds", b.role));
            }
            (
                keys.into_iter().collect(),
                signer.then_some(SignerSource::Transaction),
            )
        }
        (None, Some(seeds)) if signer => {
            if seeds.len() > 15 || seeds.iter().any(|s| s.len() > 32) {
                return Err(format!("{} exceeds PDA seed limits", b.role));
            }
            let seeds: Vec<_> = seeds.iter().map(Vec::as_slice).collect();
            let (key, bump) = Pubkey::try_find_program_address(&seeds, caller)
                .ok_or_else(|| format!("no canonical caller PDA for {}", b.role))?;
            (vec![key], Some(SignerSource::CallerPda { bump }))
        }
        _ => {
            return Err(format!(
                "{} requires nonempty keys or, for a signer, explicit pdaSeeds",
                b.role
            ))
        }
    };
    Ok(PlannedRole {
        role: b.role,
        keys,
        signer,
        writable,
        signer_source,
    })
}

fn bind_call(call: Call, ix: &Instruction, caller: &Pubkey) -> Result<Vec<PlannedRole>, String> {
    let mut bindings = BTreeMap::new();
    for binding in call.bindings {
        if bindings.insert(binding.role.clone(), binding).is_some() {
            return Err("duplicate role binding".into());
        }
    }
    let mut names = BTreeSet::new();
    let mut out = Vec::new();
    for role in &ix.accounts {
        if !names.insert(role.name.clone()) {
            return Err(format!("ambiguous manifest role {}", role.name));
        }
        let b = bindings
            .remove(&role.name)
            .ok_or_else(|| format!("missing role {}", role.name))?;
        out.push(bind(b, role.signer, role.writable, caller)?);
    }
    if let Some(name) = bindings.keys().next() {
        return Err(format!("unknown role {name}"));
    }
    match (ix.remaining_accounts_max, call.remaining) {
        (None, None) => (),
        (Some(max), Some(extra)) if extra.len() <= max => {
            for s in extra {
                if !names.insert(s.role.clone()) {
                    return Err(format!("duplicate suffix role {}", s.role));
                }
                let b = Binding {
                    role: s.role,
                    keys: s.keys,
                    pda_seeds: s.pda_seeds,
                };
                out.push(bind(b, s.signer, s.writable, caller)?);
            }
        }
        (Some(max), Some(extra)) => {
            return Err(format!(
                "{} suffix roles exceed manifest limit {max}",
                extra.len()
            ))
        }
        (Some(_), None) => {
            return Err("instruction requires an explicit remaining list (possibly empty)".into())
        }
        (None, Some(_)) => return Err("manifest declares no remaining-account suffix".into()),
    }
    Ok(out)
}

fn bind_site(
    call: Call,
    caller: &Pubkey,
    definitions: &BTreeMap<Pubkey, Manifest>,
) -> Result<PlannedCall, String> {
    let program = address(&call.program)?;
    let name = call.instruction.clone();
    let manifest = definitions
        .get(&program)
        .ok_or_else(|| format!("no manifest for {program}"))?;
    let mut matches = manifest.instructions.iter().filter(|ix| ix.name == name);
    let ix = matches
        .next()
        .ok_or_else(|| format!("unknown instruction {name}"))?;
    if matches.next().is_some() {
        return Err(format!("ambiguous instruction {name}"));
    }
    let roles = bind_call(call, ix, caller).map_err(|e| format!("{name}: {e}"))?;
    Ok(PlannedCall {
        program,
        instruction: name,
        roles,
    })
}

#[derive(Clone, Copy, Default)]
struct Privileges {
    tx_signer: bool,
    writable: bool,
}

impl PlannedCall {
    fn required_keys(&self) -> impl Iterator<Item = (Pubkey, Privileges)> + '_ {
        self.roles.iter().flat_map(|role| {
            role.keys.iter().map(move |key| {
                (
                    *key,
                    Privileges {
                        tx_signer: role.signer_source == Some(SignerSource::Transaction),
                        writable: role.writable,
                    },
                )
            })
        })
    }
}

fn include(keys: &mut BTreeMap<Pubkey, Privileges>, key: Pubkey, requested: Privileges) {
    let flags = keys.entry(key).or_default();
    flags.tx_signer |= requested.tx_signer;
    flags.writable |= requested.writable;
}

fn caller_access(
    entry: &PlannedCall,
    payer: Pubkey,
) -> Result<BTreeMap<Pubkey, Privileges>, String> {
    for role in &entry.roles {
        if matches!(role.signer_source, Some(SignerSource::CallerPda { .. })) {
            return Err(format!(
                "entry role {} cannot sign with pdaSeeds",
                role.role
            ));
        }
        if role.keys.len() != 1 {
            return Err(format!("entry role {} needs one concrete key; supply alternatives as separate account positions",role.role));
        }
    }
    let mut access = BTreeMap::new();
    for (key, mut rights) in entry.required_keys() {
        if key == payer {
            rights = Privileges {
                tx_signer: true,
                writable: true,
            };
        }
        include(&mut access, key, rights);
    }
    Ok(access)
}

fn check_cpi(call: &PlannedCall, access: &BTreeMap<Pubkey, Privileges>) -> Result<(), String> {
    if !access.contains_key(&call.program) {
        return Err(format!(
            "CPI program {} is absent from entry accounts",
            call.program
        ));
    }
    for (key, needed) in call.required_keys() {
        let available = access
            .get(&key)
            .ok_or_else(|| format!("CPI key {key} is absent from entry accounts"))?;
        if needed.writable && !available.writable {
            return Err(format!(
                "CPI key {key} requires write access absent from entry"
            ));
        }
        if needed.tx_signer && !available.tx_signer {
            return Err(format!(
                "CPI key {key} requires a transaction signer absent from entry"
            ));
        }
    }
    Ok(())
}

/// Build the requested key union and each call's independent ordered bindings.
/// The program-to-manifest association is supplied by the caller.
pub fn plan(request: &str, manifests: &BTreeMap<Pubkey, String>) -> Result<CallFootprint, String> {
    let request: Request = serde_json::from_str(request).map_err(|e| e.to_string())?;
    let caller = address(&request.caller)?;
    let payer = address(&request.fee_payer)?;
    if caller == payer {
        return Err("the invoked outer program cannot be the fee payer".into());
    }
    if !payer.is_on_curve() {
        return Err("fee payer must be a transaction signer".into());
    }
    if request.calls.is_empty() && request.entry.is_none() && request.entry_instruction.is_none() {
        return Err("provide an entry or at least one CPI call".into());
    }
    let definitions: BTreeMap<_, Manifest> = manifests
        .iter()
        .map(|(program, json)| {
            serde_json::from_str(json)
                .map(|m| (*program, m))
                .map_err(|e| format!("manifest for {program}: {e}"))
        })
        .collect::<Result<_, _>>()?;
    let entry = match (request.entry, request.entry_instruction) {
        (Some(_), Some(_)) => return Err("provide either entry or entryInstruction".into()),
        (Some(call), None) => {
            if address(&call.program)? != caller {
                return Err("entry program must equal caller".to_string());
            }
            Some(bind_site(call, &caller, &definitions).map_err(|e| format!("entry: {e}"))?)
        }
        (None, Some(ix)) => Some(built_entry::resolve(
            ix,
            caller,
            payer,
            manifests.get(&caller).ok_or("missing caller manifest")?,
        )?),
        (None, None) => None,
    };
    let access = entry
        .as_ref()
        .map(|entry| caller_access(entry, payer))
        .transpose()?;
    let mut union = access.clone().unwrap_or_default();
    include(&mut union, caller, Privileges::default());
    include(
        &mut union,
        payer,
        Privileges {
            tx_signer: true,
            writable: true,
        },
    );
    let mut calls = Vec::new();
    for (i, call) in request.calls.into_iter().enumerate() {
        let call = bind_site(call, &caller, &definitions).map_err(|e| format!("call {i}: {e}"))?;
        if let Some(access) = &access {
            check_cpi(&call, access)
                .map_err(|e| format!("call {i} ({}): {e}", call.instruction))?;
        }
        include(&mut union, call.program, Privileges::default());
        for (key, rights) in call.required_keys() {
            include(&mut union, key, rights);
        }
        calls.push(call);
    }
    // The SDK demotes top-level program IDs unless the upgradeable loader
    // is present in the message. A CPI target alone is not a top-level ID.
    let loader = solana_pubkey::pubkey!("BPFLoaderUpgradeab1e11111111111111111111111");
    if entry.is_some() && union[&caller].writable && !union.contains_key(&loader) {
        return Err("outer program write access is demoted without the upgradeable loader in the planned message".into());
    }
    if union.len() > request.max_accounts {
        return Err(format!(
            "calls, caller and fee payer require {} distinct accounts; account budget is {}",
            union.len(),
            request.max_accounts
        ));
    }
    let accounts = union
        .into_iter()
        .map(|(pubkey, rights)| AccountRequirement {
            pubkey,
            signer: rights.tx_signer,
            writable: rights.writable,
        })
        .collect();
    Ok(CallFootprint {
        caller,
        fee_payer: payer,
        accounts,
        entry,
        calls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const PAYER: &str = "4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn";

    fn example() -> (Value, BTreeMap<Pubkey, String>) {
        let key = |byte| Pubkey::new_from_array([byte; 32]);
        let program = key(2);
        let manifest = json!({"instructions":[
            {"name":"observe","accounts":[{"name":"state","writable":false,"signer":false}]},
            {"name":"update","accounts":[
                {"name":"authority","writable":false,"signer":true},{"name":"account","writable":true,"signer":false},
                {"name":"reference","writable":false,"signer":false}],"remainingAccountsMax":1}
        ]});
        let update = |state: u8| {
            json!({"program":program.to_string(),"instruction":"update","bindings":[
            {"role":"reference","keys":[key(state).to_string()]},
            {"role":"authority","pdaSeeds":[[111,112]]},
            {"role":"account","keys":[key(state).to_string()]}],"remaining":[]})
        };
        let request = json!({"caller":key(1).to_string(),"feePayer":PAYER,"maxAccounts":6,"calls":[
            {"program":program.to_string(),"instruction":"observe","bindings":[{"role":"state","keys":[key(4).to_string(),key(3).to_string(),key(3).to_string()]}]},
            update(3), update(4)]});
        (request, BTreeMap::from([(program, manifest.to_string())]))
    }

    #[test]
    fn unions_physical_privileges_without_widening_requested_cpi_metas() {
        let (request, defs) = example();
        let actual = plan(&request.to_string(), &defs).unwrap();
        let a = Pubkey::new_from_array([3; 32]);
        let b = Pubkey::new_from_array([4; 32]);
        let observed = &actual.calls[0].roles[0];
        assert_eq!(observed.keys, [a, b]);
        assert!(!observed.writable);
        let caller = address(request["caller"].as_str().unwrap()).unwrap();
        let (pda, bump) = Pubkey::find_program_address(&[b"op"], &caller);
        let lookup = |key| actual.accounts.iter().find(|a| a.pubkey == key).unwrap();
        assert_eq!(actual.accounts.len(), 6);
        assert!(lookup(a).writable && lookup(b).writable);
        assert!(!lookup(pda).signer && !lookup(pda).writable);
        assert!(lookup(address(PAYER).unwrap()).signer);
        for (call, key) in actual.calls[1..].iter().zip([a, b]) {
            assert_eq!(
                call.roles
                    .iter()
                    .map(|r| r.role.as_str())
                    .collect::<Vec<_>>(),
                ["authority", "account", "reference"]
            );
            assert_eq!(
                call.roles[0].signer_source,
                Some(SignerSource::CallerPda { bump })
            );
            assert!(call.roles[0].signer);
            assert_eq!(call.roles[0].keys, [pda]);
            assert_eq!(call.roles[1].keys, [key]);
            assert_eq!(call.roles[2].keys, [key]);
            assert!(call.roles[1].writable && !call.roles[2].writable);
        }
    }

    #[test]
    fn entry_holds_private_state_while_feed_cpi_only_observes_its_input() {
        let key = |n| Pubkey::new_from_array([n; 32]).to_string();
        let caller = key(1);
        let feed_program = key(2);
        let page = key(3);
        let feed = key(4);
        let outer = json!({"instructions":[{"name":"receive","accounts":[
            {"name":"merchant","signer":true,"writable":false},
            {"name":"feedProgram","signer":false,"writable":false},
            {"name":"feed","signer":false,"writable":false}],"remainingAccountsMax":2},
            {"name":"pure","accounts":[]}]});
        let inner = json!({"instructions":[{"name":"read","accounts":[{"name":"input","signer":false,"writable":false}]},
            {"name":"write","accounts":[{"name":"input","signer":false,"writable":true}]}]});
        let defs = BTreeMap::from([
            (address(&caller).unwrap(), outer.to_string()),
            (address(&feed_program).unwrap(), inner.to_string()),
        ]);
        let request = json!({"caller":caller,"feePayer":PAYER,"maxAccounts":5,
           "entry":{"program":caller,"instruction":"receive","bindings":[
                {"role":"merchant","keys":[PAYER]},{"role":"feedProgram","keys":[feed_program]},{"role":"feed","keys":[feed]}],
                "remaining":[{"role":"page","keys":[page],"signer":false,"writable":true}]},
           "calls":[{"program":feed_program,"instruction":"read","bindings":[{"role":"input","keys":[feed]}]}]});
        let compile = |req: &Value| plan(&req.to_string(), &defs);
        let plan = compile(&request).unwrap();
        assert_eq!(plan.entry.as_ref().unwrap().roles.len(), 4);
        assert_eq!(plan.calls[0].roles.len(), 1);
        assert_eq!(plan.calls[0].roles[0].keys, [address(&feed).unwrap()]);
        assert_eq!(plan.accounts.len(), 5);
        assert!(
            plan.accounts
                .iter()
                .find(|a| a.pubkey == address(&page).unwrap())
                .unwrap()
                .writable
        );
        assert!(!plan.entry.as_ref().unwrap().roles[0].writable);
        assert!(
            plan.accounts
                .iter()
                .find(|a| a.pubkey == address(PAYER).unwrap())
                .unwrap()
                .writable
        );
        let mut v = request.clone();
        v["calls"][0]["instruction"] = json!("write");
        assert!(compile(&v).unwrap_err().contains("write access absent"));
        v["calls"][0]["bindings"][0]["keys"] = json!([PAYER]);
        assert!(compile(&v).is_ok()); // A declared entry position is also the writable payer.
        v["calls"][0]["bindings"][0]["keys"] = json!([key(9)]);
        assert!(compile(&v)
            .unwrap_err()
            .contains("absent from entry accounts"));
        let mut v = request.clone();
        v["entry"]["bindings"][1]["keys"] = json!([key(8)]);
        assert!(compile(&v).unwrap_err().contains("CPI program"));
        let mut v = request.clone();
        v["entry"]["bindings"][2]["keys"] = json!([feed, key(8)]);
        assert!(compile(&v).unwrap_err().contains("one concrete key"));
        let mut v = request.clone();
        v["entry"]["bindings"][0] = json!({"role":"merchant","pdaSeeds":[]});
        assert!(compile(&v)
            .unwrap_err()
            .contains("entry role merchant cannot sign with pdaSeeds"));
        let mut v = request.clone();
        v["entry"]["program"] = json!(feed_program);
        assert!(compile(&v).unwrap_err().contains("must equal caller"));
        let pure = json!({"caller":caller,"feePayer":PAYER,"maxAccounts":2,"entry":{"program":caller,"instruction":"pure","bindings":[]}});
        let planned = compile(&pure).unwrap();
        assert_eq!(planned.accounts.len(), 2);
        assert!(planned.calls.is_empty());
        let mut v = pure.clone();
        v["caller"] = json!(PAYER);
        v["entry"]["program"] = json!(PAYER);
        assert!(compile(&v).unwrap_err().contains("cannot be the fee payer"));
        let mut v = request.clone();
        v["entry"]["remaining"][0]["keys"] = json!([caller]);
        assert!(compile(&v).unwrap_err().contains("demoted"));
        // Only the enclosing instruction program is called as a top-level
        // program. An inner CPI program key is not demoted by this rule.
        v["entry"]["remaining"][0]["keys"] = json!([feed_program]);
        assert!(compile(&v).is_ok());
        v["entry"]["remaining"][0]["keys"] = json!([caller]);
        v["entry"]["remaining"].as_array_mut().unwrap().push(json!({"role":"loader","keys":["BPFLoaderUpgradeab1e11111111111111111111111"],"signer":false,"writable":false}));
        assert!(compile(&v).is_ok());
    }

    #[test]
    fn rejects_ambiguous_missing_excess_and_implicitly_signed_bindings() {
        let (original, defs) = example();
        let rejects = |v: &Value, needle: &str| {
            let err = plan(&v.to_string(), &defs).unwrap_err();
            assert!(err.contains(needle), "{err}");
        };
        let mut v = original.clone();
        v["maxAccounts"] = json!(5);
        rejects(&v, "6 distinct accounts");
        let mut v = original.clone();
        v["calls"][1]["bindings"].as_array_mut().unwrap().pop();
        rejects(&v, "missing role account");
        let mut v = original.clone();
        v["calls"][1]["bindings"][0]["role"] = json!("account");
        rejects(&v, "duplicate role");
        let mut v = original.clone();
        v["calls"][1].as_object_mut().unwrap().remove("remaining");
        rejects(&v, "explicit remaining");
        let mut v = original.clone();
        v["calls"][0]["bindings"][0]["writabl"] = json!(true);
        rejects(&v, "unknown field");
        let pda = Pubkey::find_program_address(
            &[b"op"],
            &address(original["caller"].as_str().unwrap()).unwrap(),
        )
        .0;
        let mut v = original.clone();
        v["calls"][1]["bindings"][1] = json!({"role":"authority","keys":[pda.to_string()]});
        rejects(&v, "off-curve");
        let mut v = original.clone();
        v["calls"][1]["bindings"][1]["keys"] = json!([PAYER]);
        rejects(&v, "requires nonempty keys or");
        let mut v = original.clone();
        v["calls"][1]["remaining"] =
            json!([{"role":"first","keys":[PAYER],"signer":true,"writable":false}]);
        let planned = plan(&v.to_string(), &defs).unwrap();
        assert_eq!(
            planned.calls[1].roles[3].signer_source,
            Some(SignerSource::Transaction)
        );
        let extra = v["calls"][1]["remaining"][0].clone();
        v["calls"][1]["remaining"]
            .as_array_mut()
            .unwrap()
            .push(extra);
        rejects(&v, "exceed manifest limit");
        let mut ambiguous = defs.clone();
        let m = ambiguous.values_mut().next().unwrap();
        let mut manifest: Value = serde_json::from_str(m).unwrap();
        let repeated = manifest["instructions"][0].clone();
        manifest["instructions"]
            .as_array_mut()
            .unwrap()
            .push(repeated);
        *m = manifest.to_string();
        assert!(plan(&original.to_string(), &ambiguous)
            .unwrap_err()
            .contains("ambiguous instruction"));
    }
}
