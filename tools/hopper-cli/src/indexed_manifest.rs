use hopper_schema::{
    codama::ManifestJsonWithIndexes, FieldRule, LayoutIndex, LayoutRules, ProgramManifest,
};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fmt::Write as _;
mod address_recipes;
mod source_calls;
use address_recipes::AddressRecipes;
use hopper_schema::fact_json::AccountFacts;
use source_calls::SourceCalls;

/// Extensions alongside the stable Rust manifest type. Preserve them when
/// normalizing a source, writing a registry record or generating a TS client.
pub(crate) struct ManifestDocument {
    pub program: ProgramManifest,
    indexes: Vec<Option<LayoutIndex>>,
    masked: Vec<Option<hopper_schema::MaskedLayoutIndex>>,
    banks: Vec<Option<hopper_schema::BankedLayoutIndex>>,
    rules: Vec<LayoutRules>,
    source_calls: Option<SourceCalls>,
    address_recipes: Option<AddressRecipes>,
    account_facts: Option<AccountFacts>,
}

#[derive(Deserialize)]
struct Extensions {
    #[serde(default, rename = "accountFacts")]
    account_facts: Option<AccountFacts>,
    #[serde(default, rename = "addressRecipes")]
    address_recipes: Option<AddressRecipes>,
    #[serde(default, rename = "sourceCalls")]
    source_calls: Option<SourceCalls>,
    #[serde(default)]
    indexes: Vec<IndexJson>,
    #[serde(default, rename = "fieldRules")]
    rules: Vec<RulesJson>,
}

#[derive(Deserialize)]
struct RulesJson {
    layout: String,
    #[serde(default)]
    rules: Vec<RuleJson>,
}

#[derive(Deserialize)]
struct RuleJson {
    field: String,
    rule: String,
    min: Option<String>,
    max: Option<String>,
    #[serde(default)]
    exact: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexJson {
    scheme: String,
    layout: String,
    field: String,
    lanes: u16,
    slots: u16,
    #[serde(default, rename = "pageMask")]
    page_mask: Option<u8>,
    #[serde(default, rename = "bankBits")]
    bank_bits: Option<Vec<u8>>,
}

impl ManifestDocument {
    pub(crate) fn key_forms(&self) -> impl Iterator<Item = (&str, &str, u8)> {
        self.source_calls.iter().flat_map(SourceCalls::key_forms)
    }

    pub fn from_input(arg: &str) -> Result<Self, String> {
        Self::parse(&super::program_manifest_input(arg)?)
    }

    pub fn parse(json: &str) -> Result<Self, String> {
        let program = super::to_program_manifest(&super::parse_program_manifest_json(json)?);
        let extensions: Extensions = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut indexes = Vec::new();
        let mut masked = Vec::new();
        let mut banks = Vec::new();
        let mut seen = BTreeSet::new();
        for idx in extensions.indexes {
            if hopper_core::placement::IndexGeometry::from_contract(
                &idx.scheme,
                idx.slots,
                idx.lanes,
                idx.page_mask,
                idx.bank_bits.as_deref(),
            )
            .is_none()
            {
                return Err(format!("unsupported index geometry for {}", idx.layout));
            }
            let mut layouts = program.layouts.iter().filter(|l| l.name == idx.layout);
            let layout = layouts
                .next()
                .ok_or_else(|| format!("unknown indexed layout {}", idx.layout))?;
            if layouts.next().is_some() || !seen.insert(layout.name) {
                return Err(format!("ambiguous indexed layout {}", idx.layout));
            }
            let field = layout
                .fields
                .iter()
                .find(|f| f.name == idx.field)
                .ok_or_else(|| format!("unknown indexed field {}.{}", idx.layout, idx.field))?;
            let declared_slots = field
                .canonical_type
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.rsplit_once(';'))
                .and_then(|(_, n)| array_length(n));
            if declared_slots != Some(idx.slots) {
                return Err(format!(
                    "index size differs from array length on {}.{}",
                    idx.layout, idx.field
                ));
            }
            let index = LayoutIndex {
                layout: layout.name,
                field: field.name,
                slots: idx.slots,
                lanes: idx.lanes,
            };
            if let Some(page_mask) = idx.page_mask {
                masked.push(Some(hopper_schema::MaskedLayoutIndex { index, page_mask }));
            }
            if let Some(bits) = idx.bank_bits {
                banks.push(Some(hopper_schema::BankedLayoutIndex {
                    index,
                    bank_bits: Box::leak(bits.into_boxed_slice()),
                }));
            }
            indexes.push(Some(index));
        }
        let mut rules = Vec::new();
        for entry in extensions.rules {
            let mut fields = Vec::new();
            for rule in entry.rules {
                let bound = |s: Option<String>| {
                    s.map(|v| {
                        v.parse::<i128>()
                            .map_err(|_| format!("invalid rule bound for {}", rule.field))
                    })
                    .transpose()
                };
                fields.push(FieldRule {
                    min: bound(rule.min)?,
                    max: bound(rule.max)?,
                    exact: rule.exact,
                    field: super::leak_str(&rule.field),
                    rule: super::leak_str(&rule.rule),
                });
            }
            rules.push(LayoutRules {
                layout: super::leak_str(&entry.layout),
                rules: Box::leak(fields.into_boxed_slice()),
            });
        }
        if let Some(calls) = &extensions.source_calls {
            calls.validate(&program, &indexes)?;
        }
        if let Some(recipes) = &extensions.address_recipes {
            recipes.validate(&program)?;
        }
        if let Some(facts) = &extensions.account_facts {
            facts.validate()?;
        }
        Ok(Self {
            program,
            indexes,
            masked,
            banks,
            rules,
            source_calls: extensions.source_calls,
            address_recipes: extensions.address_recipes,
            account_facts: extensions.account_facts,
        })
    }

    pub fn normalized(&self) -> String {
        let placed: BTreeSet<_> = self
            .masked
            .iter()
            .flatten()
            .map(|m| m.index.layout)
            .chain(self.banks.iter().flatten().map(|b| b.index.layout))
            .collect();
        let legacy: Vec<_> = self
            .indexes
            .iter()
            .copied()
            .filter(|idx| idx.is_some_and(|i| !placed.contains(i.layout)))
            .collect();
        let manifest = ManifestJsonWithIndexes(&self.program, &self.rules, &legacy);
        let calls = self.source_calls.as_ref().map(SourceCalls::serialized);
        let recipes = self
            .address_recipes
            .as_ref()
            .map(|r| serde_json::to_string(r).expect("serializable recipes"));
        let facts = self.account_facts.as_ref().map(AccountFacts::serialized);
        let document = manifest.with_contracts(
            calls.as_deref(),
            recipes.as_deref(),
            &self.masked,
            &self.banks,
            facts.as_deref(),
        );
        document.to_string()
    }

    pub fn kit_client(&self) -> String {
        let mut output = hopper_schema::clientgen::TsKitClient(&self.program).to_string();
        output.push_str(&address_recipes::kit_typescript(
            &self.program,
            self.address_recipes.as_ref(),
        ));
        output
    }

    pub fn typescript(&self) -> String {
        let mut output = String::new();
        for (i, (name, contents)) in self.typescript_files().into_iter().enumerate() {
            if i > 0 {
                output.push('\n');
            }
            writeln!(&mut output, "=== {name} ===").unwrap();
            output.push_str(&contents);
        }
        output
    }

    pub fn typescript_files(&self) -> Vec<(&'static str, String)> {
        use hopper_schema::clientgen::{TsAccounts, TsEvents, TsIndex, TsInstructions, TsTypes};
        let mut index = TsIndex(&self.program).to_string();
        let observations = self
            .source_calls
            .as_ref()
            .and_then(SourceCalls::observation_builders);
        if observations.is_some() {
            index.push_str("\nexport * from \"./observations\";\n");
        }
        if let Some(facts) = &self.account_facts {
            writeln!(
                index,
                "\nexport const accountFacts = {} as const;",
                facts.serialized()
            )
            .unwrap();
        }
        if self.source_calls.is_some() {
            index.push_str("\nexport * from \"./source_calls\";\n");
        }
        if !self.indexes.is_empty() {
            index.push_str("\nexport * from \"./indexed\";\n");
        }
        let mut resolved_names = BTreeSet::new();
        let addresses = self.address_recipes.as_ref().map(|recipes| {
            let (module, names) = recipes.typescript(&self.program, self.source_calls.as_ref());
            if !names.is_empty() {
                writeln!(
                    index,
                    "\nexport {{ {} }} from \"./addresses\";",
                    names.join(", ")
                )
                .unwrap();
            }
            resolved_names.extend(names);
            module
        });
        let mut imported = false;
        for instruction in self.program.instructions {
            if self
                .source_calls
                .as_ref()
                .is_some_and(|calls| calls.has_record_builder(instruction.name))
            {
                let name = hopper_schema::clientgen::TsIdentifier::Type(instruction.name);
                let builder = format!("create{name}Instruction");
                if resolved_names.contains(&builder) {
                    continue;
                }
                if !imported {
                    index.push_str("\nimport * as explicitIx from './instructions';\nimport * as indexedIx from './indexed';\n");
                    imported = true;
                }
                writeln!(index, "export function {builder}(...args: Parameters<typeof explicitIx.{builder}>) {{").unwrap();
                writeln!(index, "  return args[3] === undefined ? indexedIx.create{name}WithRecords(args[0], args[1], args[2]) : explicitIx.{builder}(...args);\n}}").unwrap();
            }
        }
        let mut files = vec![
            ("types.ts", TsTypes(&self.program).to_string()),
            ("accounts.ts", TsAccounts(&self.program).to_string()),
            ("instructions.ts", TsInstructions(&self.program).to_string()),
            ("events.ts", TsEvents(&self.program).to_string()),
            ("index.ts", index),
            (
                "transactions.ts",
                hopper_schema::clientgen::TS_TRANSACTIONS_MODULE.to_owned(),
            ),
        ];
        if !self.indexes.is_empty() {
            files.push(("indexed.ts", self.indexed_module()));
        }
        if let Some(calls) = &self.source_calls {
            files.push((
                "source_calls.ts",
                calls.typescript(&self.program, &self.indexes),
            ));
        }
        if let Some(module) = addresses {
            files.push(("addresses.ts", module));
        }
        if let Some(module) = observations {
            files.push(("observations.ts", module));
        }
        files
    }

    fn indexed_module(&self) -> String {
        let descriptors: Vec<_> = self.indexes.iter().flatten().map(|index| {
            let layout = self.program.layouts.iter().find(|l| l.name == index.layout).expect("validated index");
            let mask = self.masked.iter().flatten().find(|m| m.index.layout == index.layout)
                .map_or((index.lanes - 1) as u8, |m| m.page_mask);
            let bits = self.banks.iter().flatten().find(|b| b.index.layout == index.layout)
                .map_or(&[][..], |b| b.bank_bits);
            let page_mask = if bits.is_empty() { mask } else { 0 };
            serde_json::json!({
                "layout": layout.name, "field": index.field, "layoutId": layout.layout_id,
                "lanes": index.lanes, "slots": index.slots, "pageMask": page_mask, "bankBits": bits
            })
        }).collect();
        let mut output = String::from("import { PublicKey } from \"@solana/web3.js\";\n");
        output.push_str("const indexes = ");
        output.push_str(&serde_json::to_string(&descriptors).expect("serializable index"));
        output.push_str(" as const;\n");
        output.push_str(include_str!("indexed_client.ts"));
        if let Some(calls) = &self.source_calls {
            output.push_str(&calls.record_builders(&self.program, &self.indexes));
        }
        output
    }
}

// State accepts a Rust integer literal for the array length.
fn array_length(literal: &str) -> Option<u16> {
    let raw = literal.trim().trim_end_matches("usize").replace('_', "");
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(digits) = raw.strip_prefix(prefix) {
            return u16::from_str_radix(digits, radix).ok();
        }
    }
    raw.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_bundle_preserves_existing_manifest_clients() {
        let doc = ManifestDocument::parse(
            r#"{"name":"old","version":"1","layouts":[],"instructions":[]}"#,
        )
        .unwrap();
        assert_eq!(
            doc.typescript(),
            hopper_schema::clientgen::TsClientGen(&doc.program).to_string()
        );
    }

    #[test]
    fn optional_pda_derives_by_default_and_accepts_explicit_absence() {
        let accounts = serde_json::json!([
            {"name":"authority","kind":"Signer","signer":true,"writable":false},
            {"name":"vault","kind":"UncheckedAccount","signer":false,"writable":true,"optional":true,
             "seeds":["b\"vault\"","authority.key().as_ref()"]}
        ]);
        let manifest = serde_json::json!({"name":"vault","version":"1","layouts":[],
            "instructions":[{"name":"deposit","tag":0,"discriminatorBytes":[0],"args":[],"accounts":accounts}],
            "contexts":[{"name":"Deposit","instructions":["deposit"],"accounts":accounts}]});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        let code = hopper_schema::clientgen::TsInstructions(&doc.program).to_string();
        assert!(code.contains("vault?: null;"));
        assert!(code
            .contains("accounts.vault === null ? [programId] : PublicKey.findProgramAddressSync("));
        assert!(code.contains("accounts.authority.toBuffer()"));
        assert!(code.contains("export function createDepositAccountPlans("));
        assert!(code.contains("depositOptionalSlots = {[\"vault\"]: 1,}"));
    }

    #[test]
    fn kit_resolution_preserves_local_and_foreign_recipes() {
        use serde_json::json;
        let owner = "11111111111111111111111111111111";
        let manifest = json!({"name":"vault","version":"1","layouts":[],
            "instructions":[{"name":"deposit","tag":0,
                "args":[{"name":"nonce","type":"u64","size":8,"encoding":"fixed"}],
                "accounts":[
                    {"name":"foreign_vault","writable":true},
                    {"name":"vault","seeds":["b\"vault\"","authority.key().as_ref()"]},
                    {"name":"authority","signer":true},
                    {"name":"unknown","seeds":["unclassified()"]}
                ]}],
            "addressRecipes":{"schema":"hopper.address-recipes.v1","entries":[{
                "instruction":"deposit","pda":{"role":"foreign_vault",
                    "program":{"address":owner},
                    "seeds":[{"account":"vault"},{"argument":0,"type":"u64","endian":"le"}]}
            }]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        let code = doc.kit_client();
        assert!(code.contains("export type DepositResolvableAccounts"));
        assert!(code.contains("Omit<DepositAccounts, \"foreignVault\" | \"vault\">"));
        assert!(code.contains("createDepositInstructionResolved("));
        assert!(code.contains("const snapshot = structuredClone(args);"));
        assert!(code.contains("\"argument\":\"nonce\""));
        assert!(code.contains("\"bits\":64"));
        assert!(code.contains("\"littleEndian\":true"));
        assert!(code.contains("\"account\":\"authority\""));
        assert!(!code.contains("@solana/web3.js"));
        assert_eq!(
            ManifestDocument::parse(&doc.normalized()).unwrap().kit_client(),
            code
        );
    }

    #[test]
    fn observation_endpoints_survive_normalization_as_a_single_rule() {
        use serde_json::json;
        let mut manifest = json!({"name":"guard","version":"1","layouts":[],"instructions":[
            {"name":"probe_phase","tag":1,"accounts":[{"name":"subject"}],"args":[]},
            {"name":"begin_phase","tag":2,"accounts":[{"name":"subject"}],"args":[{"name":"proposed","type":"[u8;1]","size":1,"encoding":"fixed"}]},
            {"name":"end_phase","tag":3,"accounts":[{"name":"instructions"},{"name":"subject"}],"args":[{"name":"start_index","type":"u16","size":2,"encoding":"fixed"}]}
        ],"sourceCalls":{"schema":"hopper.source-calls.v6","handlers":[],"observations":["phase"]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        let output: serde_json::Value = serde_json::from_str(&doc.normalized()).unwrap();
        assert_eq!(output["sourceCalls"], manifest["sourceCalls"]);
        for (path, value) in [
            ("/sourceCalls/schema", json!("hopper.source-calls.v5")),
            ("/sourceCalls/observations", json!(["phase", "phase"])),
            ("/instructions/2/accounts/0/name", json!("other")),
            ("/instructions/1/name", json!("begin_other")),
        ] {
            let field = manifest.pointer_mut(path).unwrap();
            let old = std::mem::replace(field, value);
            assert!(
                ManifestDocument::parse(&manifest.to_string()).is_err(),
                "{path}"
            );
            *manifest.pointer_mut(path).unwrap() = old;
        }
        manifest["instructions"][1]["accounts"][0]["signer"] = json!(true);
        assert!(ManifestDocument::parse(&manifest.to_string()).is_err());
    }

    #[test]
    fn source_calls_survive_normalization_and_codegen() {
        let table = serde_json::json!({"schema":"hopper.source-calls.v1","handlers":[{
            "name":"pay","sites":[{"builder":"InstructionView","builderPath":"hopper :: cpi :: InstructionView",
            "method":"invoke","roles":[],"programSource":"bank","operands":{"data":"& [1]"},
            "signer":{"argument":null,"bindings":[]},"guards":[],"via":[]}],
            "accountConditions":[{"role":"bank","condition":"needs_bank","guards":[],"via":[]}],
            "unknowns":[{"expression":"custom","reason":"callee body unavailable","guards":[],"via":[]}]
        }]});
        let mut manifest = serde_json::json!({"name":"shop","version":"1","layouts":[],"instructions":[],
            "sourceCalls":table});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        let output: serde_json::Value = serde_json::from_str(&doc.normalized()).unwrap();
        assert_eq!(output["sourceCalls"], table);
        assert!(doc
            .typescript()
            .contains("export * from \"./source_calls\""));
        manifest["sourceCalls"]["handlers"]
            .as_array_mut()
            .unwrap()
            .push(table["handlers"][0].clone());
        assert!(ManifestDocument::parse(&manifest.to_string()).is_err());
    }

    #[test]
    fn producer_contract_requires_explicit_owners_and_read_only_imports() {
        use serde_json::json;
        let address = "CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq";
        let manifest = json!({"name":"consumer","version":"1","layouts":[{
            "name":"Catalog","layoutId":"0102030405060708","disc":100,"version":1,"totalSize":80,
            "fields":[{"name":"prices","type":"[WireU32;16]","size":64,"offset":16,"intent":"custom"}]}],
            "instructions":[{"name":"read","tag":0,"accounts":[{"name":"shop"}],
                "args":[{"name":"item","type":"u64","size":8,"encoding":"fixed"}],"remainingAccountsMax":1}],
            "indexes":[{"layout":"Catalog","field":"prices","scheme":"hopper-index-v1","slots":16,"lanes":1}],
            "sourceCalls":{"schema":"hopper.source-calls.v3","handlers":[{"name":"read","sites":[],"unknowns":[],
                "recordGroups":[{"layout":"Catalog","field":"prices","ownerProgram":address,
                    "bindings":[{"name":"unit","namespace":"shop","id":"item","writable":false}]}]}]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        assert_eq!(
            ManifestDocument::parse(&doc.normalized())
                .unwrap()
                .typescript(),
            doc.typescript()
        );
        for (path, value) in [
            ("/sourceCalls/schema", json!("hopper.source-calls.v2")),
            (
                "/sourceCalls/handlers/0/recordGroups/0/ownerProgram",
                json!(null),
            ),
            (
                "/sourceCalls/handlers/0/recordGroups/0/ownerProgram",
                json!("invalid"),
            ),
            (
                "/sourceCalls/handlers/0/recordGroups/0/bindings/0/writable",
                json!(true),
            ),
        ] {
            let mut invalid = manifest.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(
                ManifestDocument::parse(&invalid.to_string()).is_err(),
                "{path}"
            );
        }
        let mut wire = manifest;
        wire["sourceCalls"]["schema"] = json!("hopper.source-calls.v4");
        wire["instructions"][0]["accounts"] = json!([]);
        wire["instructions"][0]["args"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"shop","type":"Pubkey","size":32,"encoding":"fixed"}));
        wire["sourceCalls"]["handlers"][0]["recordGroups"][0]["bindings"][0]["namespace"] =
            json!({"argument":"shop"});
        let doc = ManifestDocument::parse(&wire.to_string()).unwrap();
        assert_eq!(
            ManifestDocument::parse(&doc.normalized())
                .unwrap()
                .typescript(),
            doc.typescript()
        );
        for (path, value) in [
            ("/sourceCalls/schema", json!("hopper.source-calls.v3")),
            ("/instructions/0/args/1/type", json!("u64")),
            ("/instructions/0/args/1/size", json!(31)),
            (
                "/sourceCalls/handlers/0/recordGroups/0/bindings/0/namespace",
                json!({"argument":"absent"}),
            ),
            (
                "/sourceCalls/handlers/0/recordGroups/0/bindings/0/namespace",
                json!("shop"),
            ),
        ] {
            let mut invalid = wire.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(
                ManifestDocument::parse(&invalid.to_string()).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn account_key_form_requires_a_distinct_tag_and_a_fixed_address() {
        use serde_json::json;
        let manifest = json!({"name":"guard","version":"1","layouts":[],
            "instructions":[{"name":"check","tag":5,"discriminatorBytes":[5],"accounts":[],
                "args":[{"name":"expected","type":"Pubkey","size":32,"encoding":"fixed"}]}],
            "sourceCalls":{"schema":"hopper.source-calls.v5","handlers":[{"name":"check","sites":[],"unknowns":[],
                "accountKeyForm":{"argument":"expected","tag":6}}]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        assert_eq!(
            doc.key_forms().collect::<Vec<_>>(),
            [("check", "expected", 6)]
        );
        assert_eq!(
            ManifestDocument::parse(&doc.normalized())
                .unwrap()
                .typescript(),
            doc.typescript()
        );
        for (path, value) in [
            ("/sourceCalls/schema", json!("hopper.source-calls.v4")),
            ("/sourceCalls/handlers/0/accountKeyForm/tag", json!(5)),
            (
                "/sourceCalls/handlers/0/accountKeyForm/argument",
                json!("absent"),
            ),
            ("/instructions/0/args/0/type", json!("u64")),
            ("/instructions/0/args/0/size", json!(31)),
        ] {
            let mut invalid = manifest.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(
                ManifestDocument::parse(&invalid.to_string()).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn normalize_preserves_executable_index_contract() {
        let json = r#"{"name":"shop","version":"1","layouts":[{"name":"Inventory",
            "layoutId":"0102030405060708","disc":96,"version":1,"totalSize":144,"fieldCount":1,
            "fields":[{"name":"stock","type":"[WireU64;16]","size":128,"offset":16,"intent":"custom"}]}],
            "fieldRules":[{"layout":"Inventory","rules":[{"field":"stock","rule":"value[0] != 0","min":null,"max":null,"exact":false}]}],
            "instructions":[],"indexes":[{"layout":"Inventory","field":"stock","scheme":"hopper-index-v1","slots":16,"lanes":4}]}"#;
        let doc = ManifestDocument::parse(json).unwrap();
        let normalized = doc.normalized();
        let roundtrip = ManifestDocument::parse(&normalized).unwrap();
        assert_eq!(roundtrip.rules[0].rules[0].rule, "value[0] != 0");
        assert_eq!(doc.typescript(), roundtrip.typescript());
        assert!(doc
            .typescript()
            .contains("export function resolveIndexedRecord("));
        let mut bad: serde_json::Value = serde_json::from_str(json).unwrap();
        bad["indexes"][0]["slots"] = 8.into();
        assert!(ManifestDocument::parse(&bad.to_string()).is_err());
    }
}
