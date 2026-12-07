use super::source_calls::SourceCalls;
use hopper_schema::{
    clientgen::TsIdentifier, AccountEntry, InstructionDescriptor, ProgramManifest,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AddressRecipes {
    schema: String,
    entries: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    instruction: String,
    pda: Pda,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pda {
    role: String,
    program: Operand,
    seeds: Vec<Operand>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Operand {
    Executing {
        #[serde(rename = "executingProgram")]
        executing: bool,
    },
    Account {
        account: String,
    },
    Address {
        address: String,
    },
    Bytes {
        bytes: Vec<u8>,
    },
    Integer {
        argument: usize,
        endian: Endian,
        #[serde(rename = "type")]
        kind: String,
    },
}

#[derive(Clone, Deserialize, Serialize)]
enum Endian {
    #[serde(rename = "le")]
    Little,
    #[serde(rename = "be")]
    Big,
}

fn string(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}
fn member(s: &str) -> String {
    string(&TsIdentifier::Member(s).to_string())
}

/// The address the manifest fixes for the account `name` of `ix`. The
/// builders write such an account themselves and do not ask for it, so a
/// recipe that names it reads the address and not a key the caller passed.
fn fixed_address(ix: &InstructionDescriptor, name: &str) -> Option<String> {
    let mut rows = ix.accounts.iter().filter(|account| account.name == name);
    let row = rows.next()?;
    if rows.next().is_some() || !row.seeds.is_empty() {
        return None;
    }
    row.address
        .map(|address| hopper_schema::Base58Address(address).to_string())
}

impl Operand {
    fn valid(&self, ix: &InstructionDescriptor) -> bool {
        match self {
            Self::Executing { executing } => *executing,
            Self::Account { account } => {
                ix.accounts.iter().filter(|a| a.name == account).count() == 1
            }
            Self::Address { address } => address.parse::<solana_pubkey::Pubkey>().is_ok(),
            Self::Bytes { bytes } => bytes.len() <= 32,
            Self::Integer { argument, kind, .. } => ix.args.get(*argument).is_some_and(|a| {
                matches!(
                    kind.as_str(),
                    "u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "u64" | "i64" | "u128" | "i128"
                ) && a.value_type() == kind
                    && a.fixed_size()
                        .is_some_and(|n| n as usize * 8 == kind[1..].parse::<usize>().unwrap())
            }),
        }
    }

    fn ts(&self, ix: &InstructionDescriptor, seed: bool) -> String {
        let key = match self {
            Self::Executing { .. } => "programId".into(),
            Self::Account { account } => match fixed_address(ix, account) {
                Some(address) => format!("new PublicKey({})", string(&address)),
                None => format!("keys[{}]", member(account)),
            },
            Self::Address { address } => format!("new PublicKey({})", string(address)),
            Self::Bytes { bytes } => return format!("Uint8Array.from({bytes:?})"),
            Self::Integer {
                argument,
                endian,
                kind,
            } => {
                return format!(
                    "integerSeed(args[{}], {}, {}, {})",
                    member(ix.args[*argument].name),
                    &kind[1..],
                    kind.starts_with('i'),
                    matches!(endian, Endian::Little)
                )
            }
        };
        if seed {
            format!("{key}.toBytes()")
        } else {
            key
        }
    }
}

impl Operand {
    fn kit_operand(&self, ix: &InstructionDescriptor) -> serde_json::Value {
        use serde_json::json;
        match self {
            Self::Executing { executing } => json!({"executingProgram": executing}),
            Self::Account { account } => match fixed_address(ix, account) {
                Some(address) => json!({"address": address}),
                None => json!({"account": TsIdentifier::Member(account).to_string()}),
            },
            Self::Address { address } => json!({"address": address}),
            Self::Bytes { bytes } => json!({"bytes": bytes}),
            Self::Integer {
                argument,
                endian,
                kind,
            } => json!({
                "argument": TsIdentifier::Member(ix.args[*argument].name).to_string(),
                "bits": kind[1..].parse::<u32>().expect("validated integer seed"),
                "signed": kind.starts_with('i'),
                "littleEndian": matches!(endian, Endian::Little),
            }),
        }
    }
}

impl AddressRecipes {
    pub(super) fn validate(&self, program: &ProgramManifest) -> Result<(), String> {
        if self.schema != "hopper.address-recipes.v1" {
            return Err("unsupported addressRecipes schema".into());
        }
        let mut seen = BTreeSet::new();
        for e in &self.entries {
            let p = &e.pda;
            let ix = program
                .instructions
                .iter()
                .find(|ix| ix.name == e.instruction)
                .ok_or("unknown address recipe instruction")?;
            let mut targets = ix.accounts.iter().filter(|a| a.name == p.role);
            let target = targets.next().ok_or("unknown address recipe role")?;
            let valid_program = match &p.program {
                Operand::Executing { executing } => {
                    *executing
                        && !target.seeds.is_empty()
                        && p.seeds.len() == target.seeds.len()
                        && local_seeds(target).is_none()
                }
                Operand::Account { .. } | Operand::Address { .. } => {
                    target.seeds.is_empty() && p.program.valid(ix)
                }
                _ => false,
            };
            if !seen.insert((&e.instruction, &p.role))
                || targets.next().is_some()
                || !valid_program
                || p.seeds.len() > 15
                || !p
                    .seeds
                    .iter()
                    .all(|o| !matches!(o, Operand::Executing { .. }) && o.valid(ix))
            {
                return Err(format!(
                    "invalid address recipe for {}.{}",
                    e.instruction, p.role
                ));
            }
        }
        Ok(())
    }

    pub(super) fn typescript(
        &self,
        program: &ProgramManifest,
        calls: Option<&SourceCalls>,
    ) -> (String, Vec<String>) {
        let mut exports = Vec::new();
        let ts =
            hopper_schema::clientgen::TsNames::web3(program).expect("a roll is settled in memory");
        let mut out = String::from(
            "import { PublicKey } from '@solana/web3.js';\nimport * as ix from './instructions';\n",
        );
        if self
            .entries
            .iter()
            .any(|e| calls.is_some_and(|c| c.has_record_builder(&e.instruction)))
        {
            out.push_str("import * as records from './indexed';\n");
        }
        if self.entries.iter().any(|e| {
            e.pda
                .seeds
                .iter()
                .any(|s| matches!(s, Operand::Integer { .. }))
        }) {
            out.push_str(include_str!("integer_seed.ts"));
        }
        for ix in program.instructions {
            let pdas: BTreeMap<_, _> = self
                .entries
                .iter()
                .filter(|e| e.instruction == ix.name)
                .map(|e| (e.pda.role.as_str(), &e.pda))
                .collect();
            if pdas.is_empty() {
                continue;
            }
            let roles = pdas.keys().copied().collect::<Vec<_>>();
            let id = TsIdentifier::Type(ix.name);
            let record_builder = calls.is_some_and(|c| c.has_record_builder(ix.name));
            let has_args = !ix.args.is_empty();
            let arg_decl = if has_args {
                format!("args: ix.{}, ", ts.args(ix))
            } else {
                String::new()
            };
            let args = if has_args { "args, " } else { "" };
            let mut keys = Vec::new();
            let mut complete = BTreeSet::new();
            let optional: BTreeSet<_> = program
                .instruction_context(ix)
                .into_iter()
                .flat_map(|ctx| ctx.accounts.iter())
                .filter(|a| a.optional)
                .map(|a| a.name)
                .collect();
            if !roles.iter().all(|role| {
                derive_role(
                    role,
                    &pdas,
                    ix,
                    &optional,
                    &mut BTreeSet::new(),
                    &mut complete,
                    &mut keys,
                )
            }) {
                continue;
            }
            let omitted = pdas
                .keys()
                .map(|s| member(s))
                .collect::<Vec<_>>()
                .join(" | ");
            // Groups the builder asks for by name ride in `accounts`. What
            // is passed by hand is what they leave.
            let remaining = ix.free_remaining().is_some();
            let extra_decl = if remaining {
                ", remainingAccounts?: readonly import('@solana/web3.js').AccountMeta[]"
            } else {
                ""
            };
            let extra_arg = if remaining { ", remainingAccounts" } else { "" };
            let name = ts.builder(ix);
            let accounts_name = ts.accounts(ix);
            exports.push(name.clone());
            let account_type = format!(
                "Omit<ix.{accounts_name}, {omitted}> & Partial<Pick<ix.{accounts_name}, {omitted}>>"
            );
            writeln!(out, "\nexport function {name}({arg_decl}accounts: {account_type}, programId: PublicKey{extra_decl}) {{").unwrap();
            let explicit = roles
                .iter()
                .map(|r| format!("accounts[{}] !== undefined", member(r)))
                .collect::<Vec<_>>()
                .join(" && ");
            writeln!(out, "  if ({explicit}) return ix.{name}({args}accounts as ix.{accounts_name}, programId{extra_arg});").unwrap();
            let names_variant = ix.accounts.iter().any(|account| {
                !hopper_schema::clientgen::account_asked_variants(program, ix, account).is_empty()
            });
            let has_groups = !ix.typed_groups().is_empty();
            if !has_groups && !names_variant {
                out.push_str("  const keys: Record<string, PublicKey> = Object.create(null);\n  for (const [name, value] of Object.entries<PublicKey | null | undefined>(accounts)) if (value != null) keys[name] = value;\n");
            } else {
                // A group field is a list of keys, and the variant a
                // choice is passed as is a name. Neither is a key. They
                // are no seed of anything and go through to the builder
                // as they are.
                let mut skip = String::new();
                if names_variant {
                    skip.push_str(" && typeof value !== \"string\"");
                }
                if has_groups {
                    skip.push_str(" && !Array.isArray(value)");
                }
                writeln!(out, "  const keys: Record<string, PublicKey> = Object.create(null);\n  for (const [name, value] of Object.entries(accounts)) if (value != null{skip}) keys[name] = value as PublicKey;").unwrap();
            }
            for line in keys {
                writeln!(out, "{line}").unwrap();
            }
            let projected = pdas
                .keys()
                .map(|s| format!("[{}]: keys[{}]", member(s), member(s)))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "  const resolved = {{...accounts, {projected}}};").unwrap();
            if record_builder && remaining {
                writeln!(out, "  if (remainingAccounts === undefined) return records.create{id}WithRecords({args}resolved, programId);").unwrap();
            }
            writeln!(
                out,
                "  return ix.{name}({args}resolved, programId{extra_arg});\n}}"
            )
            .unwrap();
        }
        (out, exports)
    }
}

// Reconstruct any local auto-derived PDA referenced by a foreign recipe.
// Forward references are allowed. A cycle keeps the original explicit builder available.
fn derive_role(
    role: &str,
    pdas: &BTreeMap<&str, &Pda>,
    ix: &InstructionDescriptor,
    optional: &BTreeSet<&str>,
    visiting: &mut BTreeSet<String>,
    done: &mut BTreeSet<String>,
    keys: &mut Vec<String>,
) -> bool {
    if optional.contains(role) {
        return false;
    }
    if done.contains(role) {
        return true;
    }
    if !visiting.insert(role.to_string()) {
        return false;
    }
    let mut matches = ix.accounts.iter().filter(|a| a.name == role);
    let Some(account) = matches.next() else {
        return false;
    };
    if matches.next().is_some() {
        return false;
    }
    let local;
    let (program, seeds) = if let Some(p) = pdas.get(role) {
        (Some(&p.program), p.seeds.as_slice())
    } else if let Some(s) = local_seeds(account) {
        local = s;
        (None, local.as_slice())
    } else {
        visiting.remove(role);
        done.insert(role.to_owned());
        return true;
    };
    for o in seeds.iter().chain(program) {
        if let Operand::Account { account } = o {
            if !derive_role(account, pdas, ix, optional, visiting, done, keys) {
                return false;
            }
        }
    }
    let program = program.map_or_else(|| "programId".into(), |o| o.ts(ix, false));
    let seeds = seeds
        .iter()
        .map(|s| s.ts(ix, true))
        .collect::<Vec<_>>()
        .join(", ");
    let assign = if pdas.contains_key(role) { "??=" } else { "=" };
    keys.push(format!(
        "  keys[{}] {assign} PublicKey.findProgramAddressSync([{seeds}], {program})[0];",
        member(role)
    ));
    visiting.remove(role);
    done.insert(role.to_owned());
    true
}

fn local_seeds(account: &AccountEntry) -> Option<Vec<Operand>> {
    if account.seeds.is_empty() {
        return None;
    }
    account
        .seeds
        .iter()
        .map(|s| match hopper_schema::classify_seed(s) {
            hopper_schema::SeedPart::Literal(text) if !text.contains('\\') => {
                Some(Operand::Bytes {
                    bytes: text.as_bytes().to_vec(),
                })
            }
            hopper_schema::SeedPart::Bytes(digits) => Some(Operand::Bytes {
                bytes: hopper_schema::seed_hex_bytes(digits).collect(),
            }),
            hopper_schema::SeedPart::Account(name) => Some(Operand::Account {
                account: name.to_string(),
            }),
            _ => None,
        })
        .collect()
}

impl AddressRecipes {
    /// `program` with the bytes these recipes give written into its seed
    /// text, wherever the text alone does not say what the bytes are: a
    /// constant of the program, or a literal with an escape. The generators
    /// that read seed text then derive those addresses like any other.
    ///
    /// Only a recipe under the executing program is used, since seed text is
    /// always derived under it. `ProgramManifest::with_seed_bytes` has the
    /// rule for which text is written over and how the bytes are spelled,
    /// the one `program_manifest()` follows inside a program crate.
    pub(super) fn written_into(&self, program: &ProgramManifest) -> ProgramManifest {
        let mut seeds: Vec<(&str, &str, usize, &[u8])> = Vec::new();
        for ix in program.instructions {
            for account in ix.accounts {
                let recipe = self.entries.iter().find(|e| {
                    e.instruction == ix.name
                        && e.pda.role == account.name
                        && matches!(e.pda.program, Operand::Executing { executing: true })
                        && e.pda.seeds.len() == account.seeds.len()
                });
                let Some(pda) = recipe.map(|e| &e.pda) else {
                    continue;
                };
                for (place, operand) in pda.seeds.iter().enumerate() {
                    if let Operand::Bytes { bytes } = operand {
                        seeds.push((ix.name, account.name, place, bytes));
                    }
                }
            }
        }
        program.with_seed_bytes(&seeds)
    }
}

/// One recipe as a writer of the schema crate reads it: the instruction,
/// the account, the program and the seeds.
pub(super) type WriterRecipe<'a> = (
    &'a str,
    &'a str,
    hopper_schema::placement::RecipeProgram<'a>,
    Vec<hopper_schema::placement::RecipeSeed<'a>>,
);

impl AddressRecipes {
    /// These recipes for a writer of the schema crate, which reads no
    /// JSON. One that `validate` passed is whole. One that names what is
    /// no address or no integer is left out, and its account stays with
    /// the caller.
    pub(super) fn for_writers(&self) -> Vec<WriterRecipe<'_>> {
        use hopper_schema::placement::{RecipeProgram, RecipeSeed};
        fn address(text: &str) -> Option<[u8; 32]> {
            text.parse::<solana_pubkey::Pubkey>()
                .ok()
                .map(|key| key.to_bytes())
        }
        self.entries
            .iter()
            .filter_map(|entry| {
                let pda = &entry.pda;
                let program = match &pda.program {
                    Operand::Executing { .. } => RecipeProgram::Executing,
                    Operand::Address { address: text } => RecipeProgram::Address(address(text)?),
                    Operand::Account { account } => RecipeProgram::Account(account),
                    Operand::Bytes { .. } | Operand::Integer { .. } => return None,
                };
                let seeds = pda
                    .seeds
                    .iter()
                    .map(|seed| {
                        Some(match seed {
                            Operand::Bytes { bytes } => RecipeSeed::Bytes(bytes),
                            Operand::Address { address: text } => {
                                RecipeSeed::Address(address(text)?)
                            }
                            Operand::Account { account } => RecipeSeed::Account(account),
                            Operand::Integer {
                                argument,
                                endian,
                                kind,
                            } => RecipeSeed::Integer {
                                argument: *argument,
                                bits: kind.get(1..)?.parse().ok()?,
                                signed: kind.starts_with('i'),
                                big_endian: matches!(endian, Endian::Big),
                            },
                            Operand::Executing { .. } => return None,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((
                    entry.instruction.as_str(),
                    pda.role.as_str(),
                    program,
                    seeds,
                ))
            })
            .collect()
    }
}

/// Generate optional, asynchronous account resolution wrappers around the
/// synchronous Kit builders. Both local literal/account seeds and validated
/// address-recipe extensions use the same resolver.
pub(super) fn kit_typescript(
    program: &ProgramManifest,
    recipes: Option<&AddressRecipes>,
) -> String {
    use serde_json::json;
    let mut out = String::new();
    let ts = hopper_schema::clientgen::TsNames::kit(program).expect("a roll is settled in memory");
    for ix in program.instructions {
        let explicit: BTreeMap<_, _> = recipes
            .into_iter()
            .flat_map(|r| r.entries.iter())
            .filter(|entry| entry.instruction == ix.name)
            .map(|entry| (entry.pda.role.as_str(), &entry.pda))
            .collect();
        let mut plans = Vec::new();
        let mut roles = Vec::new();
        for account in ix.accounts {
            // A PDA cannot supply a transaction signature. Keep signer roles
            // explicit even when a manifest lists derivation seeds.
            if account.signer {
                continue;
            }
            let local;
            let (owner, seeds) = if let Some(recipe) = explicit.get(account.name) {
                (recipe.program.kit_operand(ix), recipe.seeds.as_slice())
            } else if let Some(seeds) = local_seeds(account) {
                local = seeds;
                (json!({"executingProgram":true}), local.as_slice())
            } else {
                continue;
            };
            // Unclassified or malformed seed references stay explicit.
            if seeds.len() > 15 || !seeds.iter().all(|seed| seed.valid(ix)) {
                continue;
            }
            let role = TsIdentifier::Member(account.name).to_string();
            roles.push(string(&role));
            plans.push(json!({
                "role": role,
                "program": owner,
                "seeds": seeds.iter().map(|seed| seed.kit_operand(ix)).collect::<Vec<_>>(),
            }));
        }
        if plans.is_empty() {
            continue;
        }
        let optional = program
            .instruction_context(ix)
            .into_iter()
            .flat_map(|ctx| ctx.accounts.iter())
            .filter(|role| role.optional)
            .map(|role| TsIdentifier::Member(role.name).to_string())
            .collect::<Vec<_>>();
        let accounts_name = ts.accounts(ix);
        let resolvable = ts.resolvable_accounts(ix);
        let resolver = ts.resolver(ix);
        let members = roles.join(" | ");
        let plan = serde_json::to_string(&plans).expect("serializable PDA recipes");
        let optional = serde_json::to_string(&optional).expect("serializable roles");
        writeln!(
            out,
            "\nexport type {resolvable} = Omit<{accounts_name}, {members}> & Partial<Pick<{accounts_name}, {members}>>;"
        ).unwrap();
        let arg_decl = if ix.args.is_empty() {
            String::new()
        } else {
            format!("args: {}, ", ts.args(ix))
        };
        let arg_map = if ix.args.is_empty() {
            "{}"
        } else {
            "{...args}"
        };
        writeln!(
            out,
            "export async function {resolver}({arg_decl}accounts: {resolvable}, programId: Address): Promise<{accounts_name}> {{"
        ).unwrap();
        // A group field is a list of keys, not a key, and the variant a
        // choice is passed as is a name. Both are set aside while the
        // context's own accounts resolve and put back after.
        let groups = ix
            .typed_groups()
            .iter()
            .map(|group| TsIdentifier::Member(group.name).to_string())
            .collect::<Vec<_>>();
        let variants = ix
            .accounts
            .iter()
            .filter(|account| {
                !hopper_schema::clientgen::account_asked_variants(program, ix, account).is_empty()
            })
            .map(|account| format!("{}As", TsIdentifier::Member(account.name)))
            .collect::<Vec<_>>();
        if groups.is_empty() && variants.is_empty() {
            writeln!(
                out,
                "  const resolved = await resolveKitAccounts(programId, {{...accounts}}, {arg_map}, {plan}, {optional});"
            ).unwrap();
            writeln!(out, "  return resolved as unknown as {accounts_name};\n}}").unwrap();
        } else {
            // Each is bound to a local of its own name, unless the name
            // is a word the language keeps or one this function uses.
            let members = groups.iter().chain(&variants).collect::<Vec<_>>();
            let locals = hopper_schema::clientgen::typescript_locals(
                members.iter().map(|member| member.as_str()),
            );
            let bind = |member: &String, local: &String| {
                if member == local {
                    member.clone()
                } else {
                    format!("{member}: {local}")
                }
            };
            let names = members
                .iter()
                .zip(&locals)
                .map(|(member, local)| bind(member, local))
                .collect::<Vec<_>>()
                .join(", ");
            let copies = groups
                .iter()
                .zip(&locals)
                .map(|(name, local)| format!("{name}: {local}.map(group => ({{...group}}))"))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "  const {{{names}, ...own}} = accounts;").unwrap();
            let mut back = String::from("...resolved");
            if !groups.is_empty() {
                // The copy is taken before the first await, so a caller
                // that changes its list while addresses derive changes
                // nothing here.
                writeln!(out, "  const groups = {{{copies}}};").unwrap();
                back.push_str(", ...groups");
            }
            for (name, local) in variants.iter().zip(&locals[groups.len()..]) {
                back.push_str(", ");
                back.push_str(&bind(name, local));
            }
            writeln!(
                out,
                "  const resolved = await resolveKitAccounts(programId, {{...own}}, {arg_map}, {plan}, {optional});"
            ).unwrap();
            writeln!(
                out,
                "  return {{{back}}} as unknown as {accounts_name};\n}}"
            )
            .unwrap();
        }

        let remaining = ix.free_remaining().is_some();
        let extra_decl = if remaining {
            ", remainingAccounts: readonly AccountMeta[] = []"
        } else {
            ""
        };
        let extra_arg = if remaining { ", remainingSnapshot" } else { "" };
        writeln!(
            out,
            "export async function {}({arg_decl}accounts: {resolvable}, programId: Address{extra_decl}): Promise<Instruction> {{",
            ts.resolving_builder(ix)
        ).unwrap();
        if remaining {
            writeln!(
                out,
                "  const remainingSnapshot = remainingAccounts.map(meta => ({{...meta}}));"
            )
            .unwrap();
        }
        let args = if ix.args.is_empty() {
            ""
        } else {
            // Argument bytes and integer seeds must come from the same
            // snapshot even if caller-owned arrays change during derivation.
            writeln!(out, "  const snapshot = structuredClone(args);").unwrap();
            "snapshot, "
        };
        writeln!(
            out,
            "  const resolved = await {resolver}({args}accounts, programId);"
        )
        .unwrap();
        writeln!(
            out,
            "  return {}({args}resolved, programId{extra_arg});\n}}",
            ts.builder(ix)
        )
        .unwrap();
    }
    out
}
