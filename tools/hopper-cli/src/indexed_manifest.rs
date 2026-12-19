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
    revisions: hopper_schema::revisions::Clients,
}

#[derive(Deserialize)]
struct Extensions {
    #[serde(default, rename = "sharedRevisions")]
    revisions: hopper_schema::revisions::Contracts,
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
    #[serde(rename = "addressId")]
    address_id: Option<String>,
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
            let expected = layout.has_packed_epoch().then(|| {
                crate::hex_encode(&hopper_core::placement::packed_page_seed(layout.layout_id))
            });
            if idx.address_id != expected {
                return Err(format!(
                    "inconsistent indexed address ID for {}",
                    idx.layout
                ));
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
        let revisions = extensions.revisions.validate(&program)?;
        Ok(Self {
            revisions,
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
        let revisions = self.revisions.serialized();
        let document = manifest.with_revisions(
            calls.as_deref(),
            recipes.as_deref(),
            &self.masked,
            &self.banks,
            facts.as_deref(),
            revisions.as_deref(),
        );
        document.to_string()
    }

    /// The program as the generators of the schema crate should see it,
    /// with what the address recipes say written into it.
    ///
    /// A constant seed, which the seed text names and a recipe resolves,
    /// is written into its row as its bytes, so the generators that read
    /// seed text derive from it. The recipes themselves go along as the
    /// manifest's own, for the accounts no row places: an associated token
    /// account, an address under another program. The TypeScript clients
    /// read the document's recipes and take `program`.
    pub fn client_program(&self) -> ProgramManifest {
        let Some(recipes) = &self.address_recipes else {
            return self.program;
        };
        let mut program = recipes.written_into(&self.program);
        program.address_recipes = Box::leak(recipes.for_writers().into_boxed_slice());
        program
    }

    /// The program as a Codama IDL, for the program at `address`: the rows,
    /// and the address recipes for the accounts no row places. The error
    /// is why the program has no such IDL.
    pub fn codama_idl(&self, address: &str) -> Result<String, String> {
        let program = self.client_program();
        let idl = hopper_schema::codama_idl::CodamaIdl {
            manifest: &program,
            address,
        };
        idl.validate().map_err(|error| error.to_string())?;
        Ok(idl.to_string())
    }

    pub fn rust_client(&self) -> String {
        format!(
            "{}{}",
            hopper_schema::rust_client::RsClientGen(&self.client_program()),
            self.revisions.rust()
        )
    }

    pub fn python_client(&self) -> String {
        format!(
            "{}{}",
            hopper_schema::python_client::PyClientGen(&self.client_program()),
            self.revisions.python()
        )
    }

    pub fn kotlin_client(&self) -> String {
        self.revisions.kotlin(&self.client_program())
    }

    pub fn go_client(&self) -> String {
        self.revisions.go(&self.client_program())
    }

    pub fn c_client(&self) -> String {
        self.revisions.c(&self.client_program())
    }

    pub fn kit_client(&self) -> String {
        let mut output = hopper_schema::clientgen::TsKitClient(&self.program).to_string();
        output.push_str(&address_recipes::kit_typescript(
            &self.program,
            self.address_recipes.as_ref(),
        ));
        output.push_str(&self.revisions.kit());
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
            .and_then(|calls| calls.observation_builders(&self.program));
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
        let ts = hopper_schema::clientgen::TsNames::web3(&self.program)
            .expect("a roll is settled in memory");
        for instruction in self.program.instructions {
            if self
                .source_calls
                .as_ref()
                .is_some_and(|calls| calls.has_record_builder(instruction.name))
            {
                let name = hopper_schema::clientgen::TsIdentifier::Type(instruction.name);
                let builder = ts.builder(instruction);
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
        let revisions = self.revisions.web3();
        if !revisions.is_empty() {
            index.push_str("\nexport * from \"./revisions\";\n");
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
            (
                "intents.ts",
                hopper_schema::clientgen::ts_intents_module().to_owned(),
            ),
        ];
        if !revisions.is_empty() {
            files.push(("revisions.ts", revisions));
        }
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
            let address_id = if layout.has_packed_epoch() {
                hopper_core::placement::packed_page_seed(layout.layout_id)
            } else {
                layout.layout_id
            };
            serde_json::json!({
                "layout": layout.name, "field": index.field, "addressId": address_id,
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

    fn counter_revision() -> serde_json::Value {
        serde_json::json!({
            "name": "counter", "version":"1", "layouts": [],
            "instructions":[{"name":"read","tag":1,"args":[],"accounts":[{
                "name":"record", "signer":false,"writable":false,
                "address":"EvLkWuR2Ko7zj8t5QYHUDrwhsUtxedU54w4La6UqfxNz"
            }]}],
            "sharedRevisions":[{
                "role":"record","layout":"Limit","version":2,"mask":129,
                "program":vec![9u8;32],
                "record":[206, 210, 11, 108, 114, 24, 145, 139, 158, 55, 97, 63, 72, 120, 81, 235, 109, 6, 133, 151, 209, 163, 126, 238, 107, 140, 235, 37, 160, 7, 223, 71],
                "seed":[99, 111, 117, 110, 116, 101, 114, 62, 180, 252, 40, 249, 174, 125, 173],
                "id":[166, 116, 190, 106, 147, 60, 228, 162],
                "length":9,"bodySize":4,
                "fields":[{"name":"remaining","kind":"u32","size":4}],
                "rules":[{"field":"remaining","min":"1","max":"1000","exact":true}]
            }]
        })
    }

    #[test]
    fn revision_round_trip_preserves_all_seven_readers() {
        let value = counter_revision();
        let doc = ManifestDocument::parse(&value.to_string()).unwrap();
        let normalized = doc.normalized();
        let again = ManifestDocument::parse(&normalized).unwrap();
        assert_eq!(normalized, again.normalized());
        let encoded: serde_json::Value = serde_json::from_str(&normalized).unwrap();
        assert_eq!(encoded["sharedRevisions"], value["sharedRevisions"]);
        for (client, name) in [
            (again.rust_client(), "fn decode_record_revision("),
            (again.c_client(), "bool hopper_decode_record_revision("),
            (again.go_client(), "func DecodeRecordRevision("),
            (again.python_client(), "def decode_record_revision("),
            (again.kotlin_client(), "fun decodeRecordRevision("),
            (again.typescript(), "function decodeRecordRevision("),
            (again.kit_client(), "function decodeRecordRevision("),
        ] {
            assert_eq!(client.matches(name).count(), 1, "{name}");
            assert!(!client.contains("@checks"));
        }
        let mut legacy = value;
        legacy.as_object_mut().unwrap().remove("sharedRevisions");
        let old = ManifestDocument::parse(&legacy.to_string()).unwrap();
        assert!(!old.normalized().contains("sharedRevisions"));
        assert!(!old.go_client().contains("crypto/sha256"));
        assert!(!old.c_client().contains("hopper_sha256"));
    }

    #[test]
    fn snapshot_contracts_reject_inconsistent_keys_and_unsafe_names() {
        use serde_json::json;
        for (path, replacement) in [
            ("/role", json!("absent")),
            ("/program/0", json!(10)),
            ("/record/0", json!(5)),
            ("/seed/0", json!(1)),
            ("/mask", json!(0)),
            ("/version", json!(64)),
            ("/length", json!(4)),
            ("/bodySize", json!(9)),
            ("/fields/0/kind", json!("i16")),
            ("/fields/0/size", json!(0)),
            ("/fields/0/name", json!("a()")),
            ("/rules/0/field", json!("missing")),
            ("/rules/0/min", json!("1; exit()")),
        ] {
            let mut m = counter_revision();
            *m["sharedRevisions"][0].pointer_mut(path).unwrap() = replacement;
            assert!(ManifestDocument::parse(&m.to_string()).is_err(), "{path}");
        }
        let mut m = counter_revision();
        m["instructions"][0]["accounts"][0]["signer"] = json!(true);
        assert!(ManifestDocument::parse(&m.to_string()).is_err());
        let mut m = counter_revision();
        let row = m["sharedRevisions"][0].clone();
        m["sharedRevisions"].as_array_mut().unwrap().push(row);
        assert!(ManifestDocument::parse(&m.to_string()).is_err());
    }

    #[test]
    fn an_inexact_rule_cannot_return_a_partially_checked_value() {
        let mut m = counter_revision();
        m["sharedRevisions"][0]["rules"][0]["exact"] = false.into();
        let doc = ManifestDocument::parse(&m.to_string()).unwrap();
        assert!(doc.rust_client().contains("if true { return None; }"));
        assert!(doc
            .python_client()
            .contains("if True:\n        raise ValueError"));
        assert!(doc.go_client().contains("if true {"));
        assert!(doc.c_client().contains("if (true) return false;"));
        assert!(doc.kotlin_client().contains("require(!(true))"));
        for text in [doc.kit_client(), doc.typescript()] {
            assert!(text.contains("if (true) throw new Error"));
        }
    }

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
            ManifestDocument::parse(&doc.normalized())
                .unwrap()
                .kit_client(),
            code
        );
    }

    #[test]
    fn account_groups_pass_through_the_builders_that_resolve_addresses() {
        use serde_json::json;
        let owner = "11111111111111111111111111111111";
        let manifest = json!({"name":"press","version":"1","layouts":[],
        "instructions":[{"name":"pay","tag":0,"args":[],
            "accounts":[
                {"name":"publisher","signer":true},
                {"name":"press","writable":true,"seeds":["b\"press\"","publisher.key().as_ref()"]},
                {"name":"ledger","writable":true}
            ],
            "remainingAccountsMax":6,
            "accountGroups":[{"name":"titles","group":"Title","min":0,"max":3,"accounts":[
                {"name":"book","writable":true,"signer":false},
                {"name":"author","writable":true,"signer":false}]}]}],
        "addressRecipes":{"schema":"hopper.address-recipes.v1","entries":[{
            "instruction":"pay","pda":{"role":"ledger",
                "program":{"address":owner},
                "seeds":[{"account":"press"}]}
        }]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();

        // Kit: the groups are set aside while the press and the ledger
        // derive, copied before the first await, and put back.
        let kit = doc.kit_client();
        assert!(
            kit.contains(
                "  const {titles, ...own} = accounts;\n  const groups = {titles: titles.map(group => ({...group}))};\n  const resolved = await resolveKitAccounts(programId, {...own}, "
            ),
            "{kit}"
        );
        assert!(
            kit.contains("  return {...resolved, ...groups} as unknown as PayAccounts;\n"),
            "{kit}"
        );
        // The titles take every remaining account, so the resolving
        // builder has none to hand on.
        assert!(!kit.contains("remainingAccounts"), "{kit}");
        assert_eq!(
            ManifestDocument::parse(&doc.normalized())
                .unwrap()
                .kit_client(),
            kit
        );

        // web3.js: a list of keys is not a seed, and reaches the builder
        // inside the accounts it was passed in.
        let web3 = doc.typescript();
        assert!(
            web3.contains(
                "Object.entries(accounts)) if (value != null && !Array.isArray(value)) keys[name] = value as PublicKey;"
            ),
            "{web3}"
        );
        assert!(web3.contains("  titles: readonly TitleKeys[];\n"), "{web3}");
        assert!(!web3.contains("remainingAccounts"), "{web3}");
    }

    #[test]
    fn a_named_variant_passes_through_the_builders_that_resolve_addresses() {
        use serde_json::json;
        let choice = json!([{"name":"Harbormaster","signer":true},{"name":"Board","signer":false}]);
        let manifest = json!({"name":"marina","version":"1","layouts":[],
        "instructions":[{"name":"inspect","tag":1,
            "args":[{"name":"berth","type":"u16","size":2,"encoding":"fixed"}],
            "accounts":[
                {"name":"slip","seeds":["b\"slip\"","& berth.to_le_bytes()"]},
                {"name":"witness","oneOf":choice},
                {"name":"ledger","writable":true}
            ]}],
        "addressRecipes":{"schema":"hopper.address-recipes.v1","entries":[{
            "instruction":"inspect","pda":{"role":"slip",
                "program":{"executingProgram":true},
                "seeds":[{"bytes":[115,108,105,112]},{"argument":0,"endian":"le","type":"u16"}]}
        }]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();

        // The reader keeps the variants, so the builder asks which one is
        // passed.
        let kit = doc.kit_client();
        assert!(
            kit.contains("  witnessAs: \"Harbormaster\" | \"Board\";\n"),
            "{kit}"
        );
        // Kit: the variant is a name, not an account. It is set aside
        // while the slip derives and put back.
        assert!(
            kit.contains(
                "  const {witnessAs, ...own} = accounts;\n  const resolved = await resolveKitAccounts(programId, {...own}, "
            ),
            "{kit}"
        );
        assert!(
            kit.contains("  return {...resolved, witnessAs} as unknown as InspectAccounts;\n"),
            "{kit}"
        );
        // The row is written back as it was read.
        assert!(
            doc.normalized().contains("\"oneOf\""),
            "{}",
            doc.normalized()
        );
        assert_eq!(
            ManifestDocument::parse(&doc.normalized())
                .unwrap()
                .kit_client(),
            kit
        );

        // web3.js: the name is no key either.
        let web3 = doc.typescript();
        assert!(
            web3.contains(
                "Object.entries(accounts)) if (value != null && typeof value !== \"string\") keys[name] = value as PublicKey;"
            ),
            "{web3}"
        );
        assert!(
            web3.contains("  witnessAs: \"Harbormaster\" | \"Board\";\n"),
            "{web3}"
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

    /// A manifest row spelled through a type alias says what it resolves
    /// to. The clients are given that, an address recipe may name the
    /// integer, and the manifest written back out still says it.
    #[test]
    fn an_argument_behind_an_alias_is_read_from_the_resolved_key() {
        use hopper_schema::{ArgKind, Scalar};
        use serde_json::json;
        let manifest = json!({"name":"folders","version":"1","layouts":[],
        "instructions":[{"name":"file","tag":7,"discriminatorBytes":[7],
            "args":[
                {"name":"page","type":"Page","size":4,"encoding":"fixed","resolved":"u32"},
                {"name":"cap","type":"Cap","size":9,"encoding":"fixed","resolved":"Option<u64>"},
                {"name":"salt","type":"Salt","size":3,"encoding":"fixed"},
                {"name":"marks","type":"Marks<'_>","size":8,"encoding":"boundedVec",
                    "maxLen":3,"elementSize":2,"resolved":"BoundedVec<u16,3>"}],
            "accounts":[
                {"name":"keeper","signer":true,"writable":true},
                {"name":"folder","seeds":["b\"folder\"","& page.to_be_bytes()"]}]}],
        "addressRecipes":{"schema":"hopper.address-recipes.v1","entries":[
            {"instruction":"file","pda":{"role":"folder","program":{"executingProgram":true},
                "seeds":[{"bytes":[102,111,108,100,101,114]},
                    {"argument":0,"type":"u32","endian":"be"}]}}]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        let kinds = |program: &ProgramManifest| -> Vec<ArgKind> {
            program.instructions[0]
                .args
                .iter()
                .map(|arg| arg.kind)
                .collect()
        };
        let expected = [
            ArgKind::Scalar(Scalar::U32),
            ArgKind::Optional(Scalar::U64),
            ArgKind::Undeclared,
            ArgKind::Scalar(Scalar::U16),
        ];
        assert_eq!(kinds(&doc.program), expected);
        let again = ManifestDocument::parse(&doc.normalized()).unwrap();
        assert_eq!(kinds(&again.program), expected);
        assert!(
            doc.normalized().contains("\"resolved\": \"Option<u64>\""),
            "{}",
            doc.normalized()
        );

        let program = doc.client_program();
        let rust = hopper_schema::rust_client::RsClientGen(&program).to_string();
        assert!(
            rust.contains(
                "pub struct FileArgs {\n    pub page: u32,\n    pub cap: Option<u64>,\n    \
                 pub salt: [u8; 3],\n    pub marks: Vec<u16>,\n}\n"
            ),
            "{rust}"
        );
        assert!(
            rust.contains("&[&b\"folder\"[..], &args.page.to_be_bytes()[..]],"),
            "{rust}"
        );
        // The SDK derives the folder from the recipe, which names the
        // integer the alias is.
        let files = doc.typescript_files();
        let addresses = files
            .iter()
            .find(|(name, _)| *name == "addresses.ts")
            .map(|(_, text)| text.as_str())
            .unwrap();
        assert!(
            addresses.contains("integerSeed(args[\"page\"], 32, false, false)"),
            "{addresses}"
        );

        // A recipe is held to what the argument is. Without the key the
        // row is a name, and no integer.
        let mut spelled = manifest.clone();
        spelled["instructions"][0]["args"][0]
            .as_object_mut()
            .unwrap()
            .remove("resolved");
        assert!(ManifestDocument::parse(&spelled.to_string())
            .err()
            .unwrap()
            .contains("invalid address recipe for file.folder"));
        let mut other = manifest.clone();
        other["instructions"][0]["args"][0]["resolved"] = json!("i32");
        assert!(ManifestDocument::parse(&other.to_string())
            .err()
            .unwrap()
            .contains("invalid address recipe for file.folder"));
        // A text that is no kind is refused, not passed over.
        let mut unknown = manifest.clone();
        unknown["instructions"][0]["args"][0]["resolved"] = json!("Page");
        assert!(ManifestDocument::parse(&unknown.to_string())
            .err()
            .unwrap()
            .contains("unknown resolved argument type `Page`"));
        // Nor is one the row's bytes cannot hold: eight bytes in a row of
        // four, an optional value where a vector is, a vector of elements
        // twice as wide as the row's.
        for (index, text) in [(0, "u64"), (3, "Option<u16>"), (3, "BoundedVec<u32,3>")] {
            let mut wide = manifest.clone();
            wide["instructions"][0]["args"][index]["resolved"] = json!(text);
            let error = ManifestDocument::parse(&wide.to_string()).err().unwrap();
            assert!(
                error.contains(&format!("of `file` resolves to `{text}`, which its size")),
                "{error}"
            );
        }
    }

    /// A manifest whose seeds name constants, with the recipes the export
    /// resolved them into.
    fn beacon_manifest() -> serde_json::Value {
        use serde_json::json;
        json!({"name":"beacon","version":"1","layouts":[],
        "instructions":[{"name":"light","tag":0,"discriminatorBytes":[0],
            "args":[{"name":"round","type":"u64","size":8,"encoding":"fixed"}],
            "accounts":[
                {"name":"keeper","signer":true,"writable":true},
                {"name":"beacon","writable":true,"seeds":["BEACON","keeper"]},
                {"name":"ward","seeds":["& WARD","keeper"]},
                {"name":"log","seeds":["BEACON","round.to_le_bytes()"]},
                {"name":"gauge","seeds":["& SERIES.to_be_bytes()","& round.to_le_bytes()"]},
                {"name":"mark","seeds":["b\"ext\\0\"","keeper"]},
                {"name":"plain","seeds":["b\"plain\"","keeper"]},
                {"name":"other","seeds":["OTHER"]}
            ]}],
        "addressRecipes":{"schema":"hopper.address-recipes.v1","entries":[
            {"instruction":"light","pda":{"role":"beacon","program":{"executingProgram":true},
                "seeds":[{"bytes":[98,101,97,99,111,110]},{"account":"keeper"}]}},
            {"instruction":"light","pda":{"role":"ward","program":{"executingProgram":true},
                "seeds":[{"bytes":[255,0,127]},{"account":"keeper"}]}},
            {"instruction":"light","pda":{"role":"log","program":{"executingProgram":true},
                "seeds":[{"bytes":[98,101,97,99,111,110]},{"argument":0,"type":"u64","endian":"le"}]}},
            {"instruction":"light","pda":{"role":"gauge","program":{"executingProgram":true},
                "seeds":[{"bytes":[1,2]},{"argument":0,"type":"u64","endian":"le"}]}},
            {"instruction":"light","pda":{"role":"mark","program":{"executingProgram":true},
                "seeds":[{"bytes":[101,120,116,0]},{"account":"keeper"}]}}
        ]}})
    }

    #[test]
    fn a_constant_seed_is_written_as_its_bytes_for_the_clients_that_read_seed_text() {
        let doc = ManifestDocument::parse(&beacon_manifest().to_string()).unwrap();
        let seeds = |program: &ProgramManifest, role: &str| -> Vec<&'static str> {
            let account = program.instructions[0]
                .accounts
                .iter()
                .find(|account| account.name == role)
                .unwrap();
            account.seeds.to_vec()
        };

        // The document keeps what the program wrote, and so does the
        // manifest it writes back out.
        assert_eq!(seeds(&doc.program, "beacon"), ["BEACON", "keeper"]);
        let again = ManifestDocument::parse(&doc.normalized()).unwrap();
        assert_eq!(seeds(&again.program, "beacon"), ["BEACON", "keeper"]);
        assert_eq!(seeds(&again.program, "ward"), ["& WARD", "keeper"]);

        let resolved = doc.client_program();
        // Bytes spelled the same in every language are a literal.
        assert_eq!(seeds(&resolved, "beacon"), ["b\"beacon\"", "keeper"]);
        // Any others are hexadecimal.
        assert_eq!(seeds(&resolved, "ward"), ["0xff007f", "keeper"]);
        // A seed the text already says is left as written.
        assert_eq!(
            seeds(&resolved, "log"),
            ["b\"beacon\"", "round.to_le_bytes()"]
        );
        // The bytes of a constant integer are written in, and the argument
        // beside them stays as the context spelled it.
        assert_eq!(
            seeds(&again.program, "gauge"),
            ["& SERIES.to_be_bytes()", "& round.to_le_bytes()"]
        );
        assert_eq!(
            seeds(&resolved, "gauge"),
            ["0x0102", "& round.to_le_bytes()"]
        );
        // A literal with an escape is its bytes, not its spelling.
        assert_eq!(seeds(&resolved, "mark"), ["0x65787400", "keeper"]);
        assert_eq!(seeds(&resolved, "plain"), ["b\"plain\"", "keeper"]);
        // A constant with no recipe stays a name, and its account stays one
        // the caller passes.
        assert_eq!(seeds(&resolved, "other"), ["OTHER"]);
        assert_eq!(
            seeds(&again.client_program(), "ward"),
            ["0xff007f", "keeper"]
        );

        let kotlin = hopper_schema::clientgen::KtClientGen(&resolved).to_string();
        assert!(
            kotlin.contains("PublicKey(\"beacon\".toByteArray(Charsets.UTF_8)),"),
            "{kotlin}"
        );
        assert!(
            kotlin.contains("PublicKey(byteArrayOf(0xff.toByte(), 0x00.toByte(), 0x7f.toByte())),"),
            "{kotlin}"
        );
        assert!(
            kotlin.contains(
                "PublicKey(byteArrayOf(0x65.toByte(), 0x78.toByte(), 0x74.toByte(), 0x00.toByte())),"
            ),
            "{kotlin}"
        );

        let rust = hopper_schema::rust_client::RsClientGen(&resolved).to_string();
        assert!(
            rust.contains("&[&b\"beacon\"[..], accounts.keeper.as_ref()],"),
            "{rust}"
        );
        assert!(
            rust.contains("&[&[0xffu8, 0x00u8, 0x7fu8][..], accounts.keeper.as_ref()],"),
            "{rust}"
        );
        // Before the constants were written in, the Rust client asked the
        // caller for these accounts.
        let unresolved = hopper_schema::rust_client::RsClientGen(&doc.program).to_string();
        assert!(!unresolved.contains("let (beacon, _)"), "{unresolved}");
        assert!(rust.contains("let (beacon, _)"), "{rust}");
        assert!(rust.contains("let (ward, _)"), "{rust}");
        assert!(rust.contains("let (mark, _)"), "{rust}");
        // An integer argument is a seed the Rust client writes itself.
        assert!(
            rust.contains("&[&b\"beacon\"[..], &args.round.to_le_bytes()[..]],"),
            "{rust}"
        );
        assert!(
            rust.contains("&[&[0x01u8, 0x02u8][..], &args.round.to_le_bytes()[..]],"),
            "{rust}"
        );
        assert!(rust.contains("let (log, _)"), "{rust}");
        assert!(rust.contains("let (gauge, _)"), "{rust}");
        // With the constant still a name, the address is the caller's.
        assert!(!unresolved.contains("let (gauge, _)"), "{unresolved}");
        assert!(!rust.contains("let (other, _)"), "{rust}");
        assert!(
            kotlin.contains(
                "PublicKey(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN)\
                 .putLong(args.round.toLong()).array())"
            ),
            "{kotlin}"
        );

        for plan in [
            hopper_schema::python_client::PyClientGen(&resolved).to_string(),
            hopper_schema::go_client::GoClientGen(&resolved).to_string(),
            hopper_schema::c_client::CClientGen(&resolved).to_string(),
        ] {
            assert!(
                plan.contains("beacon: literal \"beacon\", account keeper"),
                "{plan}"
            );
            assert!(
                plan.contains("ward: bytes 0xff007f, account keeper"),
                "{plan}"
            );
            assert!(
                plan.contains("log: literal \"beacon\", arg round as u64 little-endian"),
                "{plan}"
            );
            assert!(
                plan.contains("gauge: bytes 0x0102, arg round as u64 little-endian"),
                "{plan}"
            );
        }

        // The TypeScript clients read the recipes and need no rewriting.
        let typescript = doc.typescript();
        assert!(
            typescript.contains(
                "PublicKey.findProgramAddressSync([Uint8Array.from([98, 101, 97, 99, 111, 110]), keys[\"keeper\"].toBytes()], programId)"
            ),
            "{typescript}"
        );
        assert!(doc.kit_client().contains("\"bytes\":[255,0,127]"));
    }

    #[test]
    fn a_program_with_a_constant_seed_exports_a_solana_idl() {
        let mut manifest = beacon_manifest();
        // An account with no recipe keeps a seed no IDL can carry.
        manifest["instructions"][0]["accounts"]
            .as_array_mut()
            .unwrap()
            .pop();
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        let address = "11111111111111111111111111111111";
        let written = hopper_schema::anchor_idl::AnchorIdlFromManifest {
            manifest: &doc.program,
            address,
        };
        assert!(written.validate().is_err());

        let resolved = doc.client_program();
        let projection = hopper_schema::anchor_idl::AnchorIdlFromManifest {
            manifest: &resolved,
            address,
        };
        projection.validate().unwrap();
        let idl: serde_json::Value = serde_json::from_str(&projection.to_string()).unwrap();
        let pda = |role: &str| {
            idl["instructions"][0]["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|account| account["name"] == role)
                .unwrap()["pda"]["seeds"]
                .clone()
        };
        use serde_json::json;
        assert_eq!(
            pda("beacon"),
            json!([{"kind":"const","value":[98,101,97,99,111,110]},{"kind":"account","path":"keeper"}])
        );
        assert_eq!(
            pda("ward"),
            json!([{"kind":"const","value":[255,0,127]},{"kind":"account","path":"keeper"}])
        );
        assert_eq!(
            pda("log"),
            json!([{"kind":"const","value":[98,101,97,99,111,110]},{"kind":"arg","path":"round"}])
        );
        // A borrowed argument seed is the argument's own encoding, which
        // is little-endian, as the seed is.
        assert_eq!(
            pda("gauge"),
            json!([{"kind":"const","value":[1,2]},{"kind":"arg","path":"round"}])
        );
        assert_eq!(
            pda("mark"),
            json!([{"kind":"const","value":[101,120,116,0]},{"kind":"account","path":"keeper"}])
        );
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
        let packed = json
            .replace("0102030405060708", "0708fefdfcfbfaf9")
            .replace("\"totalSize\":144", "\"totalSize\":138")
            .replace("\"offset\":16", "\"offset\":10");
        assert!(ManifestDocument::parse(&packed).is_err());
        let packed = packed.replace(
            "\"scheme\":",
            "\"addressId\":\"0102030405060708\",\"scheme\":",
        );
        let short = ManifestDocument::parse(&packed).unwrap();
        assert_eq!(short.indexed_module(), doc.indexed_module());
        let normalized = short.normalized();
        assert!(normalized.contains("0708fefdfcfbfaf9"));
        assert_eq!(
            ManifestDocument::parse(&normalized).unwrap().typescript(),
            short.typescript()
        );
        assert!(ManifestDocument::parse(&packed.replace("01020304", "00020304")).is_err());
        bad["indexes"][0]["slots"] = 8.into();
        assert!(ManifestDocument::parse(&bad.to_string()).is_err());
    }

    #[test]
    fn a_fixed_address_is_read_kept_and_used_where_a_recipe_names_it() {
        use serde_json::json;
        let token = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
        let system = "11111111111111111111111111111111";
        let associated = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
        let manifest = json!({"name":"till","version":"1","layouts":[],
        "instructions":[{"name":"open","tag":0,"args":[],
            "accounts":[
                {"name":"payer","signer":true,"writable":true},
                {"name":"mint"},
                {"name":"holding","writable":true},
                {"name":"token_program","address":token},
                {"name":"system_program","address":system}
            ]}],
        "addressRecipes":{"schema":"hopper.address-recipes.v1","entries":[{
            "instruction":"open","pda":{"role":"holding",
                "program":{"address":associated},
                "seeds":[{"account":"payer"},{"account":"token_program"},{"account":"mint"}]}
        }]}});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        let open = &doc.program.instructions[0];
        assert_eq!(open.accounts[0].address, None);
        assert_eq!(
            open.accounts[3]
                .address
                .map(|address| hopper_schema::Base58Address(address).to_string())
                .as_deref(),
            Some(token)
        );
        assert_eq!(open.accounts[4].address, Some([0; 32]));

        // The address is in the normalized form, and reads back the same.
        let normalized = doc.normalized();
        assert_eq!(
            normalized
                .matches(&format!("\"address\": \"{system}\""))
                .count(),
            1,
            "{normalized}"
        );
        let again = ManifestDocument::parse(&normalized).unwrap();
        assert_eq!(
            again.program.instructions[0].accounts[3].address,
            open.accounts[3].address
        );

        // web3.js: the caller does not pass the token program, so the
        // recipe that names it reads the address.
        let files = doc.typescript_files();
        let (_, addresses) = files
            .iter()
            .find(|(name, _)| name.contains("addresses"))
            .expect("a manifest with recipes has an addresses module");
        assert!(
            addresses.contains(&format!(
                "[keys[\"payer\"].toBytes(), new PublicKey(\"{token}\").toBytes(), keys[\"mint\"].toBytes()]"
            )),
            "{addresses}"
        );
        assert!(!addresses.contains("keys[\"tokenProgram\"]"), "{addresses}");

        // Kit: the same recipe, with the address in place of the account.
        let kit = doc.kit_client();
        assert!(
            kit.contains(&format!(
                "\"seeds\":[{{\"account\":\"payer\"}},{{\"address\":\"{token}\"}},{{\"account\":\"mint\"}}]"
            )),
            "{kit}"
        );
        assert!(!kit.contains("\"account\":\"tokenProgram\""), "{kit}");
    }

    #[test]
    fn a_row_is_derived_or_fixed_and_an_optional_account_is_neither() {
        use serde_json::json;
        let system = "11111111111111111111111111111111";
        let row = |account: serde_json::Value| {
            json!({"name":"till","version":"1","layouts":[],
                "instructions":[{"name":"open","tag":0,"args":[],"accounts":[account]}]})
            .to_string()
        };
        let both = ManifestDocument::parse(&row(
            json!({"name":"vault","seeds":["b\"vault\""],"address":system}),
        ));
        assert!(
            both.as_ref()
                .is_err_and(|error| error.contains("both `seeds` and an `address`")),
            "{:?}",
            both.err()
        );
        let wrong = ManifestDocument::parse(&row(json!({"name":"vault","address":"not base58!"})));
        assert!(
            wrong
                .as_ref()
                .is_err_and(|error| error.contains("not a base58 address")),
            "{:?}",
            wrong.err()
        );

        // Left out, an optional account is at the program's own address, so
        // it has two and the builders go on asking for it.
        let accounts = json!([
            {"name":"memo_program","kind":"Program","optional":true,"address":system}
        ]);
        let manifest = json!({"name":"till","version":"1","layouts":[],
            "instructions":[{"name":"open","tag":0,"discriminatorBytes":[0],"args":[],"accounts":accounts}],
            "contexts":[{"name":"Open","instructions":["open"],"accounts":accounts}]});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
        assert_eq!(doc.program.instructions[0].accounts[0].address, None);
    }

    /// A sorting office whose names are words some client language keeps.
    /// `from` and `import` are Python's, `object` and `package` Kotlin's,
    /// `register` and `long` C's, `type`, `match`, `in` and `for` Rust's,
    /// `new` and `default` JavaScript's. `data`, `offset` and `len` are no
    /// one's keyword: they are what the generated functions call their
    /// own variables, or a builtin one of them calls.
    fn sorting_office() -> serde_json::Value {
        use serde_json::json;
        json!({"name":"sorting_office","version":"0.1.0",
        "layouts":[{"name":"Parcel","disc":21,"version":1,"layoutId":"5a17c0de0badf00d",
            "totalSize":66,"hasDynamicTail":false,"fieldCount":7,"fields":[
            {"name":"from","type":"Address","size":32,"offset":16,"intent":"custom"},
            {"name":"object","type":"WireU64","size":8,"offset":48,"intent":"custom"},
            {"name":"register","type":"WireU16","size":2,"offset":56,"intent":"custom"},
            {"name":"data","type":"[u8; 4]","size":4,"offset":58,"intent":"custom"},
            {"name":"len","type":"WireU16","size":2,"offset":62,"intent":"custom"},
            {"name":"type","type":"u8","size":1,"offset":64,"intent":"custom"},
            {"name":"class","type":"u8","size":1,"offset":65,"intent":"custom"}]}],
        "instructions":[{"name":"dispatch","tag":3,"discriminatorBytes":[3],
            "args":[
                {"name":"long","type":"u64","size":8},
                {"name":"offset","type":"u16","size":2},
                {"name":"import","type":"bool","size":1},
                {"name":"match","type":"Option<u64>","size":9},
                {"name":"package","type":"BoundedString<8>","size":10,
                    "encoding":"boundedString","maxLen":8}],
            "accounts":[
                {"name":"from","writable":true,"signer":true},
                {"name":"default","writable":true,"signer":false,
                    "seeds":["b\"sack\"","from","long.to_le_bytes()"]},
                {"name":"new","writable":false,"signer":false,"seeds":["b\"tag\"","from"]},
                {"name":"data","writable":false,"signer":false,
                    "address":"SysvarC1ock11111111111111111111111111111111"},
                {"name":"object","writable":false,"signer":false,"oneOf":[
                    {"name":"Sworn","signer":true},{"name":"Named","signer":false}]}],
            "remainingAccountsMax":4,
            "accountGroups":[{"name":"in","group":"Bag","min":0,"max":2,"accounts":[
                {"name":"class","writable":true,"signer":false},
                {"name":"for","writable":false,"signer":false}]}]}],
        "events":[{"name":"Sorted","tag":4,"fields":[
            {"name":"from","type":"Address","size":32,"offset":0,"intent":"custom"},
            {"name":"in","type":"bool","size":1,"offset":32,"intent":"custom"},
            {"name":"offset","type":"WireU64","size":8,"offset":33,"intent":"custom"}]}]})
    }

    #[track_caller]
    fn has(text: &str, wanted: &str) {
        assert!(text.contains(wanted), "missing `{wanted}` in:\n{text}");
    }

    #[track_caller]
    fn lacks(text: &str, unwanted: &str) {
        assert!(!text.contains(unwanted), "found `{unwanted}` in:\n{text}");
    }

    #[test]
    fn the_rust_client_writes_a_keyword_raw_and_keeps_its_own_locals() {
        let doc = ManifestDocument::parse(&sorting_office().to_string()).unwrap();
        let rust = hopper_schema::rust_client::RsClientGen(&doc.client_program()).to_string();

        // A word Rust keeps is written raw, as a field, behind a dot and
        // as the local a decoder binds for it.
        has(&rust, "    pub r#type: u8,\n");
        has(&rust, "    let r#type = {\n");
        has(&rust, "        r#type,\n");
        has(&rust, "    pub r#match: Option<u64>,\n");
        has(&rust, "    match args.r#match {\n");
        has(&rust, "    pub r#in: Vec<BagKeys>,\n");
        has(&rust, "    if accounts.r#in.len() > 2 {\n");
        has(&rust, "    for group in accounts.r#in.iter() {\n");
        has(
            &rust,
            "        account_metas.push(AccountMeta::new_readonly(group.r#for, false));\n",
        );
        // The count check names the group as the program does.
        has(&rust, "            what: \"in\",\n");

        // `data` is the bytes a decoder reads, so the field of that name
        // is bound beside them and the fields after it still read them.
        has(&rust, "    pub data: [u8; 4],\n");
        has(&rust, "    let data_ = {\n");
        has(&rust, "        data: data_,\n");
        has(&rust, "        data[64]\n");
        // The argument decoder moves `offset` along as it reads.
        has(&rust, "    pub offset: u16,\n");
        has(&rust, "    let offset_ = {\n");
        has(&rust, "        offset: offset_,\n");
        // The builder has encoded `data` when it places the account of
        // that name.
        has(&rust, "    let data = encode_dispatch_data(args)?;\n");
        has(&rust, "    let data_ = Pubkey::new_from_array([");
        has(&rust, "        AccountMeta::new_readonly(data_, false),\n");

        // Another language's word is no one's business here.
        has(&rust, "    pub from: Pubkey,\n");
        has(&rust, "    pub object: u64,\n");
        has(&rust, "    pub register: u16,\n");
        has(
            &rust,
            "    let (default, _) = Pubkey::find_program_address(\n",
        );
        has(&rust, "    let (new, _) = Pubkey::find_program_address(\n");
        has(
            &rust,
            "        &[&b\"sack\"[..], accounts.from.as_ref(), &args.long.to_le_bytes()[..]],\n",
        );
    }

    #[test]
    fn the_c_header_puts_an_underscore_after_a_word_c_or_cxx_keeps() {
        let doc = ManifestDocument::parse(&sorting_office().to_string()).unwrap();
        let c = hopper_schema::c_client::CClientGen(&doc.client_program()).to_string();

        has(&c, "    uint16_t register_;\n");
        has(&c, "    out->register_ = hopper_read_le_u16(data + 56);\n");
        // C++ reads the header too.
        has(&c, "    uint8_t class_;\n");
        has(&c, "    out->class_ = data[65];\n");
        has(&c, "    uint64_t long_;\n");
        has(&c, "    hopper_write_le_u64(at + 0, args->long_);\n");
        has(&c, "    HopperPubkey default_;\n");
        has(&c, "    out[1].pubkey = accounts->default_;\n");
        has(&c, "    HopperPubkey new_;\n");
        has(&c, "        out[at].pubkey = accounts->in[i].for_;\n");
        // The member beside a choice is `<name>_as`, which is no word.
        has(&c, "    HopperDispatchObjectVariant object_as;\n");
        has(
            &c,
            "    out[4].is_signer = accounts->object_as == HOPPER_DISPATCH_OBJECT_SWORN;\n",
        );
        // And so is the length beside a string.
        has(&c, "    size_t package_len;\n");

        // Words of other languages stay as they are.
        has(&c, "    HopperPubkey from;\n");
        has(&c, "    uint64_t object;\n");
        has(&c, "    const uint64_t *match;\n");
        lacks(&c, "from_");
        lacks(&c, "object_;");
    }

    #[test]
    fn the_python_client_keeps_clear_of_keywords_and_of_what_decode_reads() {
        let doc = ManifestDocument::parse(&sorting_office().to_string()).unwrap();
        let python = hopper_schema::python_client::PyClientGen(&doc.client_program()).to_string();

        // A keyword gets an underscore as a field and as a parameter.
        has(&python, "    from_: bytes\n");
        has(&python, "    class_: int\n");
        has(&python, "    in_: bool\n");
        has(
            &python,
            "def build_dispatch(long: int, offset: int, import_: bool, match: \"int | None\", package: str) -> bytes:\n",
        );
        has(
            &python,
            "    _hopper_args = (long, offset, import_, match, package, )\n",
        );
        // `decode` calls `len` before it reads a field, so a field named
        // `len` keeps its name and is bound beside the builtin.
        has(&python, "    len: int\n");
        has(
            &python,
            "        len_ = struct.unpack_from(\"<H\", buf, 62)[0]\n",
        );
        has(
            &python,
            "        return cls(from_=from_, object=object, register=register, data=data, len=len_, type=type, class_=class_)\n",
        );
        // `match` and `type` are keywords only where a statement starts.
        has(&python, "    type: int\n");
        // The name the program gave stays in the table a host reads.
        has(
            &python,
            "    (\"from\", {\"writable\": True, \"signer\": True",
        );
    }

    #[test]
    fn the_kotlin_client_quotes_a_keyword_and_keeps_its_own_locals() {
        let doc = ManifestDocument::parse(&sorting_office().to_string()).unwrap();
        let kotlin = hopper_schema::clientgen::KtClientGen(&doc.client_program()).to_string();

        has(&kotlin, "    val `object`: ULong,\n");
        has(&kotlin, "    val `class`: UByte\n");
        has(
            &kotlin,
            "    val `object` = ByteBuffer.wrap(data, 48, 8).order(ByteOrder.LITTLE_ENDIAN).long.toULong()\n",
        );
        has(&kotlin, "        `object` = `object`,\n");
        has(&kotlin, "    val `package`: String\n");
        has(
            &kotlin,
            "    val packageBytes = args.`package`.toByteArray(Charsets.UTF_8)\n",
        );
        has(&kotlin, "    val `in`: List<BagKeys>,\n");
        has(
            &kotlin,
            "    require(accounts.`in`.size <= 2) { \"dispatch accepts at most 2 in\" }\n",
        );
        has(&kotlin, "    for (group in accounts.`in`) {\n");
        has(
            &kotlin,
            "        keys.add(AccountMeta(group.`for`, signer = false, writable = false))\n",
        );
        // The variant beside a choice is `<name>As`, which is no word.
        has(
            &kotlin,
            "        AccountMeta(accounts.`object`, signer = accounts.objectAs == DispatchObjectVariant.Sworn, writable = false),\n",
        );

        // `data` is the bytes a decoder reads and the bytes a builder
        // writes.
        has(&kotlin, "    val data: ByteArray,\n");
        has(&kotlin, "    val data_ = data.copyOfRange(58, 62)\n");
        has(&kotlin, "        data = data_,\n");
        has(
            &kotlin,
            "    val data_ = PublicKey(\"SysvarC1ock11111111111111111111111111111111\")\n",
        );
        has(
            &kotlin,
            "        AccountMeta(data_, signer = false, writable = false),\n",
        );

        // Words of other languages stay as they are.
        has(&kotlin, "    val from: PublicKey,\n");
        has(&kotlin, "    val register: UShort,\n");
        has(&kotlin, "    val default = PublicKey.findProgramAddress(\n");
    }

    #[test]
    fn the_typescript_builders_bind_no_keyword_and_none_of_their_own_names() {
        let doc = ManifestDocument::parse(&sorting_office().to_string()).unwrap();

        // web3.js places the clock and derives the tag itself.
        let web3 = doc.typescript();
        has(
            &web3,
            "  const data_ = new PublicKey(\"SysvarC1ock11111111111111111111111111111111\");\n",
        );
        has(
            &web3,
            "  const [new_] = PublicKey.findProgramAddressSync(\n    [Buffer.from(\"tag\"), accounts.from.toBuffer()],\n",
        );
        has(
            &web3,
            "    { pubkey: new_, isSigner: false, isWritable: false },\n    { pubkey: data_, isSigner: false, isWritable: false },\n",
        );
        // A property may be any word, so the interface is the program's.
        has(&web3, "  default: PublicKey;\n");
        has(
            &web3,
            "    { pubkey: accounts.default, isSigner: false, isWritable: true },\n",
        );
        has(&web3, "  for (const group of accounts.in) {\n");
        has(&web3, "  import: boolean;\n");

        // Kit sets the group aside by a name of its own while the
        // addresses resolve, and hands it back under the program's.
        let kit = doc.kit_client();
        has(
            &kit,
            "  const {in: in_, objectAs, ...own} = accounts;\n  const groups = {in: in_.map(group => ({...group}))};\n",
        );
        has(
            &kit,
            "  return {...resolved, ...groups, objectAs} as unknown as DispatchAccounts;\n",
        );
        has(&kit, "  for (const group of accounts.in) {\n");
    }

    #[test]
    fn a_local_takes_underscores_until_it_is_no_other_name() {
        use serde_json::json;
        // A ledger page with `data` beside `data_` and `buf` beside
        // `buf_`. Two locals of one name would compile and read the
        // wrong byte.
        let manifest = json!({"name":"ledger","version":"1",
        "layouts":[{"name":"Page","disc":2,"version":1,"layoutId":"0102030405060708",
            "totalSize":21,"hasDynamicTail":false,"fieldCount":5,"fields":[
            {"name":"data","type":"u8","size":1,"offset":16,"intent":"custom"},
            {"name":"data_","type":"u8","size":1,"offset":17,"intent":"custom"},
            {"name":"offset","type":"u8","size":1,"offset":18,"intent":"custom"},
            {"name":"buf","type":"u8","size":1,"offset":19,"intent":"custom"},
            {"name":"buf_","type":"u8","size":1,"offset":20,"intent":"custom"}]}],
        "instructions":[]});
        let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();

        // Rust reads `data`, so that field's local moves past `data_`.
        let rust = hopper_schema::rust_client::RsClientGen(&doc.client_program()).to_string();
        has(
            &rust,
            "    let data__ = {
        data[16]
    };
",
        );
        has(
            &rust,
            "    let data_ = {
        data[17]
    };
",
        );
        has(
            &rust,
            "    let buf = {
        data[19]
    };
",
        );
        has(
            &rust,
            "        data: data__,
        data_,
        offset: offset_,
        buf,
        buf_,
",
        );

        // Python reads `buf`, so that one moves past `buf_`.
        let python = hopper_schema::python_client::PyClientGen(&doc.client_program()).to_string();
        has(
            &python,
            "        buf__ = struct.unpack_from(\"<B\", buf, 19)[0]
        buf_ = struct.unpack_from(\"<B\", buf, 20)[0]
",
        );
        has(
            &python,
            "        return cls(data=data, data_=data_, offset=offset, buf=buf__, buf_=buf_)
",
        );
    }

    #[test]
    fn a_program_with_ordinary_names_gets_no_escape() {
        let doc = ManifestDocument::parse(
            r#"{"name":"till","version":"1","layouts":[{"name":"Drawer","disc":1,"version":1,
            "layoutId":"0102030405060708","totalSize":56,"hasDynamicTail":false,"fieldCount":2,
            "fields":[{"name":"owner","type":"Address","size":32,"offset":16,"intent":"custom"},
            {"name":"coins","type":"WireU64","size":8,"offset":48,"intent":"custom"}]}],
            "instructions":[{"name":"open","tag":0,"discriminatorBytes":[0],
            "args":[{"name":"amount","type":"u64","size":8}],
            "accounts":[{"name":"owner","writable":true,"signer":true},
            {"name":"drawer","writable":true,"signer":false,"seeds":["b\"drawer\"","owner"]}]}]}"#,
        )
        .unwrap();
        let program = doc.client_program();
        let rust = hopper_schema::rust_client::RsClientGen(&program).to_string();
        lacks(&rust, "r#");
        lacks(&rust, "_ = ");
        lacks(&rust, "_,");
        let python = hopper_schema::python_client::PyClientGen(&program).to_string();
        has(&python, "        return cls(owner=owner, coins=coins)\n");
        let kotlin = hopper_schema::clientgen::KtClientGen(&program).to_string();
        lacks(&kotlin, "`owner`");
        lacks(&kotlin, "_ = ");
        let c = hopper_schema::c_client::CClientGen(&program).to_string();
        has(&c, "    HopperPubkey owner;\n");
        has(&c, "    uint64_t coins;\n");
    }

    /// A grower brings a batch of fruit to the cider press. The basket
    /// is the grower's token account for the fruit and the vat is the
    /// press house's. The cask is kept by the cellar, a program passed as
    /// an account. The ledger has the guild's address among its seeds.
    /// No row says where any of the four is, and the recipes do.
    #[test]
    fn the_builders_find_the_addresses_the_recipes_find() {
        use serde_json::json;
        use solana_pubkey::Pubkey;
        const TOKEN_ACCOUNTS: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
        const TOKENS: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
        let guild = Pubkey::new_from_array([0x47; 32]);
        let document = json!({"name":"press","version":"0.1.0","layouts":[],
        "instructions":[{"name":"press","tag":6,"discriminatorBytes":[6],
            "args":[{"name":"batch","type":"u16","size":2,"encoding":"fixed"}],
            "accounts":[
                {"name":"grower","signer":true},
                {"name":"fruit"},
                {"name":"tally","writable":true,"seeds":["b\"tally\"","basket"]},
                {"name":"basket","writable":true},
                {"name":"cellar"},
                {"name":"cask","writable":true},
                {"name":"vat","writable":true},
                {"name":"press_house","seeds":["b\"house\""]},
                {"name":"ledger","writable":true,"seeds":["b\"ledger\"","GUILD.as_ref()"]}
            ]}],
        "addressRecipes":{"schema":"hopper.address-recipes.v1","entries":[
            {"instruction":"press","pda":{"role":"basket",
                "program":{"address":TOKEN_ACCOUNTS},
                "seeds":[{"account":"grower"},{"address":TOKENS},{"account":"fruit"}]}},
            {"instruction":"press","pda":{"role":"cask",
                "program":{"account":"cellar"},
                "seeds":[{"bytes":[99,97,115,107]},{"account":"grower"},
                    {"argument":0,"type":"u16","endian":"be"}]}},
            {"instruction":"press","pda":{"role":"vat",
                "program":{"address":TOKEN_ACCOUNTS},
                "seeds":[{"account":"press_house"},{"address":TOKENS},{"account":"fruit"}]}},
            {"instruction":"press","pda":{"role":"ledger",
                "program":{"executingProgram":true},
                "seeds":[{"bytes":[108,101,100,103,101,114]},{"address":guild.to_string()}]}}
        ]}});
        let doc = ManifestDocument::parse(&document.to_string()).unwrap();
        // The recipes go to the generators with the program. The rows as
        // they were read carry none.
        let program = doc.client_program();
        assert_eq!(program.address_recipes.len(), 4);
        assert!(doc.program.address_recipes.is_empty());

        // Where the Solana SDK finds each address.
        let id = Pubkey::new_from_array([11; 32]);
        let token_accounts: Pubkey = TOKEN_ACCOUNTS.parse().unwrap();
        let tokens: Pubkey = TOKENS.parse().unwrap();
        let (grower, fruit, cellar) = (
            Pubkey::new_from_array([1; 32]),
            Pubkey::new_from_array([2; 32]),
            Pubkey::new_from_array([3; 32]),
        );
        let batch: u16 = 0x0207;
        let basket = Pubkey::find_program_address(
            &[grower.as_ref(), tokens.as_ref(), fruit.as_ref()],
            &token_accounts,
        )
        .0;
        let tally = Pubkey::find_program_address(&[b"tally", basket.as_ref()], &id).0;
        let cask = Pubkey::find_program_address(
            &[b"cask", grower.as_ref(), &batch.to_be_bytes()],
            &cellar,
        )
        .0;
        let house = Pubkey::find_program_address(&[b"house"], &id).0;
        let vat = Pubkey::find_program_address(
            &[house.as_ref(), tokens.as_ref(), fruit.as_ref()],
            &token_accounts,
        )
        .0;
        let ledger = Pubkey::find_program_address(&[b"ledger", guild.as_ref()], &id).0;

        // The manifest finds the same six from the three that are passed,
        // going round as a builder does.
        let ix = &program.instructions[0];
        let wire = batch.to_le_bytes();
        let arguments: [&[u8]; 1] = [&wire];
        let mut known: Vec<Option<[u8; 32]>> = vec![None; ix.accounts.len()];
        known[0] = Some(grower.to_bytes());
        known[1] = Some(fruit.to_bytes());
        known[4] = Some(cellar.to_bytes());
        for _ in 0..2 {
            for index in 0..known.len() {
                if known[index].is_some() {
                    continue;
                }
                if let Ok(address) =
                    program.derive_account(ix, index, &id.to_bytes(), &known, &arguments)
                {
                    known[index] = Some(address);
                }
            }
        }
        let found: Vec<Pubkey> = known
            .iter()
            .map(|address| Pubkey::new_from_array(address.expect("every account is placed")))
            .collect();
        assert_eq!(
            found,
            [grower, fruit, tally, basket, cellar, cask, vat, house, ledger]
        );

        // Each builder derives the four, and asks for them when it is
        // handed the rows alone.
        let rust = hopper_schema::rust_client::RsClientGen(&program).to_string();
        has(
            &rust,
            "pub struct PressAccounts {\n    pub grower: Pubkey,\n    pub fruit: Pubkey,\n    pub cellar: Pubkey,\n}\n",
        );
        has(
            &rust,
            &format!("    // basket: account grower, address {TOKENS}, account fruit, under {TOKEN_ACCOUNTS}\n"),
        );
        has(&rust, "        &[&b\"cask\"[..], accounts.grower.as_ref(), &args.batch.to_be_bytes()[..]],\n        &accounts.cellar,\n");
        has(
            &rust,
            &format!("    // ledger: literal \"ledger\", address {guild}\n"),
        );
        let asked = hopper_schema::rust_client::RsClientGen(&doc.program).to_string();
        has(&asked, "    pub basket: Pubkey,\n    pub cellar: Pubkey,\n    pub cask: Pubkey,\n    pub vat: Pubkey,\n    pub ledger: Pubkey,\n");

        let kotlin = hopper_schema::clientgen::KtClientGen(&program).to_string();
        has(
            &kotlin,
            &format!("            accounts.grower,\n            PublicKey(\"{TOKENS}\"),\n            accounts.fruit\n        ),\n        PublicKey(\"{TOKEN_ACCOUNTS}\"),\n"),
        );
        has(&kotlin, "        accounts.cellar,\n    ).publicKey\n");
        lacks(&kotlin, "    val basket: PublicKey,\n");

        let python = hopper_schema::python_client::PyClientGen(&program).to_string();
        has(
            &python,
            &format!("\"seeds\": ((\"account\", \"grower\"), (\"address\", \"{TOKENS}\"), (\"account\", \"fruit\"),), \"under\": \"{TOKEN_ACCOUNTS}\"}}),\n"),
        );
        has(&python, "\"under\": (\"account\", \"cellar\")}),\n");
        has(
            &python,
            &format!("\"seeds\": ((\"bytes\", b\"ledger\"), (\"address\", \"{guild}\"),)}}),\n"),
        );

        // The C header keeps all four as members and has a function that
        // finds each one: the basket under the token account program,
        // the cask under the cellar the caller passed.
        let c = hopper_schema::c_client::CClientGen(&program).to_string();
        has(&c, "    HopperPubkey basket;\n");
        has(&c, "    HopperPubkey cask;\n");
        has(
            &c,
            &format!("/* PDA basket: account grower, address {TOKENS}, account fruit, under {TOKEN_ACCOUNTS} */\nstatic inline HopperClientError hopper_press_find_basket(const HopperPressAccounts *accounts, const HopperPressArgs *args, const HopperPubkey *program_id, HopperPubkey *out, uint8_t *bump) {{\n"),
        );
        has(
            &c,
            "    if (!hopper_find_program_address(seeds, lens, 3u, accounts->cellar.bytes, out->bytes, &found)) return HOPPER_CLIENT_NO_ADDRESS;\n",
        );
        has(
            &c,
            "    found = hopper_press_find_ledger(accounts, args, program_id, &accounts->ledger, NULL);\n",
        );
        // The Go client carries no derivation. It asks for all four and
        // prints each plan beside the builder.
        let go = hopper_schema::go_client::GoClientGen(&program).to_string();
        has(&go, "\tBasket     Pubkey\n");
        has(
            &go,
            "\t// PDA cask: literal \"cask\", account grower, arg batch as u16 big-endian, under account cellar\n",
        );
    }

    /// The address a Codama IDL places `account` of its first instruction
    /// at, worked out from the IDL alone: the account's default, the PDA
    /// it links, and the values given for the accounts and the arguments.
    fn placed_by_the_idl(
        idl: &serde_json::Value,
        account: &str,
        accounts: &[(&str, solana_pubkey::Pubkey)],
        arguments: &[(&str, u64)],
    ) -> Option<solana_pubkey::Pubkey> {
        use solana_pubkey::Pubkey;
        let key = |name: &str| accounts.iter().find(|(n, _)| *n == name).map(|(_, k)| *k);
        let program = &idl["program"];
        let default = program["instructions"][0]["accounts"]
            .as_array()?
            .iter()
            .find(|a| a["name"] == account)?
            .get("defaultValue")?;
        assert_eq!(default["kind"], "pdaValueNode");
        let pda = program["pdas"]
            .as_array()?
            .iter()
            .find(|pda| pda["name"] == default["pda"]["name"])?;
        let under = match (default.get("programId"), pda.get("programId")) {
            (Some(passed), _) => {
                assert_eq!(passed["kind"], "accountValueNode");
                key(passed["name"].as_str()?)?
            }
            (None, Some(fixed)) => fixed.as_str()?.parse().ok()?,
            (None, None) => program["publicKey"].as_str()?.parse().ok()?,
        };
        let mut seeds: Vec<Vec<u8>> = Vec::new();
        for seed in pda["seeds"].as_array()? {
            if seed["kind"] == "constantPdaSeedNode" {
                seeds.push(match seed["value"]["kind"].as_str()? {
                    "publicKeyValueNode" => seed["value"]["publicKey"]
                        .as_str()?
                        .parse::<Pubkey>()
                        .ok()?
                        .to_bytes()
                        .to_vec(),
                    _ => {
                        assert_eq!(seed["value"]["encoding"], "base16");
                        let digits = seed["value"]["data"].as_str()?;
                        (0..digits.len())
                            .step_by(2)
                            .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap())
                            .collect()
                    }
                });
                continue;
            }
            let value = &default["seeds"]
                .as_array()?
                .iter()
                .find(|value| value["name"] == seed["name"])?["value"];
            seeds.push(match value["kind"].as_str()? {
                "accountValueNode" => key(value["name"].as_str()?)?.to_bytes().to_vec(),
                _ => {
                    let name = value["name"].as_str()?;
                    let number = arguments.iter().find(|(n, _)| *n == name)?.1;
                    let width = match seed["type"]["format"].as_str()? {
                        "u8" => 1,
                        "u16" => 2,
                        "u32" => 4,
                        _ => 8,
                    };
                    let mut bytes = number.to_le_bytes()[..width].to_vec();
                    if seed["type"]["endian"] == "be" {
                        bytes.reverse();
                    }
                    bytes
                }
            });
        }
        let slices: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        Some(Pubkey::find_program_address(&slices, &under).0)
    }

    #[test]
    fn a_codama_idl_finds_the_addresses_the_recipes_find() {
        use serde_json::{json, Value};
        use solana_pubkey::Pubkey;
        const TOKEN_ACCOUNTS: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
        const TOKENS: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
        // A skipper settles the dues of a berth. The purse is the
        // skipper's token account for the coin. The dues are kept by the
        // harbour, another program, under the skipper and the berth.
        let rows = json!({"name":"quayside","version":"0.2.0","layouts":[],
        "instructions":[{"name":"settle","tag":4,"discriminatorBytes":[4],
            "args":[{"name":"berth","type":"u16","size":2,"encoding":"fixed"}],
            "accounts":[
                {"name":"skipper","signer":true},
                {"name":"coin"},
                {"name":"purse","writable":true},
                {"name":"harbour"},
                {"name":"dues","writable":true}
            ]}]});
        let mut with_recipes = rows.clone();
        with_recipes["addressRecipes"] = json!({"schema":"hopper.address-recipes.v1","entries":[
            {"instruction":"settle","pda":{"role":"purse",
                "program":{"address":TOKEN_ACCOUNTS},
                "seeds":[{"account":"skipper"},{"address":TOKENS},{"account":"coin"}]}},
            {"instruction":"settle","pda":{"role":"dues",
                "program":{"account":"harbour"},
                "seeds":[{"bytes":[100,117,101,115]},{"account":"skipper"},
                    {"argument":0,"type":"u16","endian":"be"}]}}
        ]});

        let program = Pubkey::new_from_array([9; 32]);
        let skipper = Pubkey::new_from_array([1; 32]);
        let coin = Pubkey::new_from_array([2; 32]);
        let harbour = Pubkey::new_from_array([3; 32]);
        let accounts = [("skipper", skipper), ("coin", coin), ("harbour", harbour)];
        let berth: u16 = 0x0102;
        let arguments = [("berth", u64::from(berth))];
        let idl = |manifest: &Value| -> Value {
            let doc = ManifestDocument::parse(&manifest.to_string()).unwrap();
            serde_json::from_str(&doc.codama_idl(&program.to_string()).unwrap()).unwrap()
        };

        // With the rows alone both accounts are the caller's to pass.
        let bare = idl(&rows);
        assert_eq!(bare["program"]["pdas"], json!([]));
        assert_eq!(
            placed_by_the_idl(&bare, "purse", &accounts, &arguments),
            None
        );
        assert_eq!(
            placed_by_the_idl(&bare, "dues", &accounts, &arguments),
            None
        );

        // With the recipes the IDL finds both where the programs do.
        let idl = idl(&with_recipes);
        let token_accounts: Pubkey = TOKEN_ACCOUNTS.parse().unwrap();
        let tokens: Pubkey = TOKENS.parse().unwrap();
        let purse = Pubkey::find_program_address(
            &[skipper.as_ref(), tokens.as_ref(), coin.as_ref()],
            &token_accounts,
        )
        .0;
        assert_eq!(
            placed_by_the_idl(&idl, "purse", &accounts, &arguments),
            Some(purse)
        );
        let dues = Pubkey::find_program_address(
            &[b"dues", skipper.as_ref(), &berth.to_be_bytes()],
            &harbour,
        )
        .0;
        assert_eq!(
            placed_by_the_idl(&idl, "dues", &accounts, &arguments),
            Some(dues)
        );
        // The purse is a PDA of the token account program, by its address.
        let pdas = idl["program"]["pdas"].as_array().unwrap();
        assert_eq!(pdas.len(), 2);
        assert_eq!(pdas[0]["programId"], TOKEN_ACCOUNTS);
        assert_eq!(pdas[1].get("programId"), None);
    }
}
