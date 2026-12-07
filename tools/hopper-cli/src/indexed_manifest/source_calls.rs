use hopper_schema::{
    clientgen::{TsIdentifier, TsNames},
    InstructionDescriptor, LayoutIndex, ProgramManifest,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize, Serialize)]
pub(super) struct SourceCalls {
    schema: String,
    handlers: Vec<Handler>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    observations: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Handler {
    name: String,
    #[serde(
        default,
        rename = "accountKeyForm",
        skip_serializing_if = "Option::is_none"
    )]
    account_key_form: Option<KeyForm>,
    sites: Vec<Site>,
    #[serde(
        default,
        rename = "accountConditions",
        skip_serializing_if = "Vec::is_empty"
    )]
    account_conditions: Vec<AccountCondition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    outcomes: Vec<FieldOutcome>,
    #[serde(
        default,
        rename = "recordBorrows",
        skip_serializing_if = "Option::is_none"
    )]
    record_borrows: Option<RecordBorrows>,
    #[serde(
        default,
        rename = "recordGroups",
        skip_serializing_if = "Vec::is_empty"
    )]
    record_groups: Vec<RecordBorrows>,
    unknowns: Vec<Unknown>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct KeyForm {
    argument: String,
    tag: u8,
}

fn wire_step(arg: &hopper_schema::ArgDescriptor) -> Option<serde_json::Value> {
    use hopper_schema::ArgEncoding;
    let mut step = json!({"name":arg.name,"type":arg.canonical_type});
    match arg.encoding {
        ArgEncoding::Fixed if arg.size > 0 => step["size"] = json!(arg.size),
        ArgEncoding::BoundedVec {
            max_len,
            element_size,
        } if element_size > 0 => {
            step["max"] = json!(max_len);
            step["stride"] = json!(element_size);
        }
        ArgEncoding::BoundedString { max_len } => {
            step["max"] = json!(max_len);
            step["stride"] = json!(1);
            step["utf8"] = json!(true);
        }
        _ => return None,
    }
    Some(step)
}

#[derive(Deserialize, Serialize)]
struct RecordBorrows {
    layout: String,
    field: String,
    #[serde(
        default,
        rename = "ownerProgram",
        skip_serializing_if = "Option::is_none"
    )]
    owner_program: Option<String>,
    bindings: Vec<NamedRecord>,
}

impl RecordBorrows {
    fn pinned_owner(&self) -> Option<&str> {
        self.owner_program.as_deref().filter(|key| *key != "self")
    }
}

#[derive(Deserialize, Serialize)]
struct NamedRecord {
    name: String,
    namespace: Namespace,
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writable: Option<bool>,
}

#[derive(Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(untagged, deny_unknown_fields)]
enum Namespace {
    Account(String),
    Wire { argument: String },
}

impl Handler {
    fn groups(&self) -> impl Iterator<Item = &RecordBorrows> {
        self.record_borrows.iter().chain(&self.record_groups)
    }
}

#[derive(Deserialize, Serialize)]
struct FieldOutcome {
    role: String,
    field: String,
    argument: String,
    relation: Relation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record: Option<Record>,
}

#[derive(Deserialize, Serialize)]
struct Record {
    namespace: String,
    id: String,
}

impl FieldOutcome {
    fn field_layout(
        &self,
        ix: &InstructionDescriptor,
        program: &ProgramManifest,
        indexes: &[Option<LayoutIndex>],
    ) -> Option<serde_json::Value> {
        let account = ix
            .accounts
            .iter()
            .find(|account| account.name == self.role)?;
        let mut layouts = program
            .layouts
            .iter()
            .filter(|layout| layout.name == account.layout_ref);
        let layout = layouts.next()?;
        if layouts.next().is_some() {
            return None;
        }
        let mut fields = layout
            .fields
            .iter()
            .filter(|field| field.name == self.field);
        let field = fields.next()?;
        if fields.next().is_some()
            || usize::from(field.offset) + usize::from(field.size) > layout.total_size
        {
            return None;
        }
        let (size, ty) = if self.record.is_some() {
            let index = indexes
                .iter()
                .flatten()
                .find(|index| index.layout == layout.name && index.field == field.name)?;
            if index.slots == 0 || field.size == 0 || field.size % index.slots != 0 {
                return None;
            }
            let element = field
                .canonical_type
                .strip_prefix('[')?
                .rsplit_once(';')?
                .0
                .trim();
            (field.size / index.slots, element)
        } else {
            (field.size, field.canonical_type)
        };
        Some(json!({
            "role":self.role, "field":self.field, "layout":layout.name, "layoutId":crate::hex_encode(&layout.layout_id),
            "offset":field.offset, "size":size, "type":ty
        }))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Relation {
    Credit,
    Debit,
    Equals,
}

#[derive(Deserialize, Serialize)]
struct AccountCondition {
    role: String,
    condition: String,
    guards: Vec<Guard>,
    via: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Site {
    builder: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    builder_path: Option<String>,
    method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    program_source: Option<String>,
    roles: Vec<Role>,
    operands: BTreeMap<String, String>,
    signer: Signer,
    guards: Vec<Guard>,
    via: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Role {
    name: String,
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expression: Option<String>,
    signer: bool,
    writable: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Signer {
    argument: Option<String>,
    bindings: Vec<Binding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bindings_truncated: Option<bool>,
}

#[derive(Deserialize, Serialize)]
struct Binding {
    name: String,
    expression: String,
}

#[derive(Deserialize, Serialize)]
struct Unknown {
    expression: String,
    reason: String,
    guards: Vec<Guard>,
    via: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Guard {
    condition: String,
    branch: String,
}

impl SourceCalls {
    pub(super) fn observation_builders(&self, program: &ProgramManifest) -> Option<String> {
        use std::fmt::Write;
        if self.observations.is_empty() {
            return None;
        }
        let ts = TsNames::web3(program).expect("a roll is settled in memory");
        let mut out = String::from("import { PublicKey, SYSVAR_INSTRUCTIONS_PUBKEY, TransactionInstruction } from '@solana/web3.js';\nimport * as ix from './instructions';\n");
        for rule in &self.observations {
            let name = TsIdentifier::Type(rule);
            let begin_name = format!("begin_{rule}");
            let end_name = format!("end_{rule}");
            let (begin_args, begin_builder) = spelled(&ts, program, &begin_name);
            let (end_args, end_builder) = spelled(&ts, program, &end_name);
            writeln!(out, "\n/** Wrap the intervening calls before signing. Rebuild if the prefix changes. */\nexport function plan{name}Observation(programId: PublicKey, subject: PublicKey, proposed: ix.{begin_args}['proposed'], args: Omit<ix.{end_args}, 'startIndex'>, prefix: readonly TransactionInstruction[], between: readonly TransactionInstruction[]): TransactionInstruction[] {{\n  const begin = ix.{begin_builder}({{ proposed }}, {{ subject }}, programId);\n  const end = ix.{end_builder}({{ ...args, startIndex: prefix.length }}, {{ instructions: SYSVAR_INSTRUCTIONS_PUBKEY, subject }}, programId);\n  return [...prefix, begin, ...between, end];\n}}").unwrap();
        }
        Some(out)
    }

    pub(super) fn key_forms(&self) -> impl Iterator<Item = (&str, &str, u8)> {
        self.handlers.iter().filter_map(|handler| {
            let form = handler.account_key_form.as_ref()?;
            Some((handler.name.as_str(), form.argument.as_str(), form.tag))
        })
    }

    pub(super) fn has_record_builder(&self, name: &str) -> bool {
        self.handlers
            .iter()
            .any(|h| h.name == name && h.groups().next().is_some())
    }

    pub(super) fn validate(
        &self,
        program: &ProgramManifest,
        indexes: &[Option<LayoutIndex>],
    ) -> Result<(), String> {
        let version = match self.schema.as_str() {
            "hopper.source-calls.v1" => 1,
            "hopper.source-calls.v2" => 2,
            "hopper.source-calls.v3" => 3,
            "hopper.source-calls.v4" => 4,
            "hopper.source-calls.v5" => 5,
            "hopper.source-calls.v6" => 6,
            _ => return Err(format!("unsupported sourceCalls schema {}", self.schema)),
        };
        if (version == 6) == self.observations.is_empty() {
            return Err(format!("invalid observations for {}", self.schema));
        }
        let mut observations = BTreeSet::new();
        for name in &self.observations {
            if name.is_empty() || !observations.insert(name) {
                return Err(format!("empty or duplicate observation: {name}"));
            }
            for prefix in ["probe", "begin", "end"] {
                let endpoint = format!("{prefix}_{name}");
                let ix = program
                    .instructions
                    .iter()
                    .find(|ix| ix.name == endpoint)
                    .ok_or_else(|| format!("missing observation instruction {endpoint}"))?;
                let roles: &[&str] = if prefix == "end" {
                    &["instructions", "subject"]
                } else {
                    &["subject"]
                };
                let valid_args = match (prefix, ix.args) {
                    ("probe", []) => true,
                    ("begin", [proposal]) => {
                        proposal.name == "proposed"
                            && matches!(proposal.fixed_size(), Some(1..=1024))
                    }
                    ("end", [index, ..]) => {
                        index.name == "start_index"
                            && index.scalar() == Some(hopper_schema::Scalar::U16)
                    }
                    _ => false,
                };
                if !valid_args
                    || ix.accounts.iter().any(|a| a.signer || a.writable)
                    || !ix.accounts.iter().map(|a| a.name).eq(roles.iter().copied())
                {
                    return Err(format!("invalid observation instruction {endpoint}"));
                }
            }
        }
        let mut names = BTreeSet::new();
        let mut key_tags = BTreeSet::new();
        for handler in &self.handlers {
            if let Some(form) = &handler.account_key_form {
                let prefix = program
                    .instructions
                    .iter()
                    .find(|ix| ix.name == handler.name)
                    .and_then(|ix| {
                        ix.args
                            .iter()
                            .position(|a| {
                                a.name == form.argument
                                    && a.scalar() == Some(hopper_schema::Scalar::Address)
                            })
                            .map(|i| &ix.args[..i])
                    });
                if version < 5
                    || !key_tags.insert(form.tag)
                    || program
                        .instructions
                        .iter()
                        .any(|ix| ix.discriminator.first() == Some(&form.tag))
                    || !prefix.is_some_and(|args| args.iter().all(|a| wire_step(a).is_some()))
                {
                    return Err(format!("invalid account-key form for {}", handler.name));
                }
            }
            if handler.groups().next().is_some() {
                let ix = program
                    .instructions
                    .iter()
                    .find(|ix| ix.name == handler.name)
                    .ok_or_else(|| format!("missing record instruction {}", handler.name))?;
                let mut bindings = BTreeSet::new();
                let mut layouts = BTreeSet::new();
                let legacy = handler.record_borrows.is_some();
                let count = handler.groups().map(|g| g.bindings.len()).sum::<usize>();
                if (!handler.record_groups.is_empty()
                    && (legacy || self.schema == "hopper.source-calls.v1"))
                    || count > 64
                    || ix.remaining_accounts.map(|r| usize::from(r.max)) != Some(count)
                {
                    return Err(format!("invalid record bindings for {}", handler.name));
                }
                for group in handler.groups() {
                    let requires_owner = !legacy && version >= 3;
                    if group.owner_program.is_some() != requires_owner
                        || group
                            .pinned_owner()
                            .is_some_and(|owner| owner.parse::<solana_pubkey::Pubkey>().is_err())
                        || !layouts.insert((&group.layout, group.pinned_owner()))
                        || group.bindings.is_empty()
                        || !indexes
                            .iter()
                            .flatten()
                            .any(|i| i.layout == group.layout && i.field == group.field)
                    {
                        return Err(format!("invalid record layout for {}", handler.name));
                    }
                    let mut cells = BTreeMap::new();
                    for r in &group.bindings {
                        let writable = r.writable.unwrap_or(true);
                        let previous = cells.insert((&r.namespace, &r.id), writable);
                        let valid_namespace = match &r.namespace {
                            Namespace::Account(role) => ix.accounts.iter().any(|a| a.name == role),
                            Namespace::Wire { argument } => {
                                version >= 4
                                    && ix.args.iter().any(|a| {
                                        a.name == argument
                                            && a.scalar() == Some(hopper_schema::Scalar::Address)
                                    })
                            }
                        };
                        if r.writable.is_some() == legacy
                            || (writable && group.pinned_owner().is_some())
                            || !bindings.insert(&r.name)
                            || previous.is_some_and(|prior| prior || writable)
                            || !valid_namespace
                            || !ix.args.iter().any(|a| {
                                a.name == r.id && a.scalar() == Some(hopper_schema::Scalar::U64)
                            })
                        {
                            return Err(format!("invalid record bindings for {}", handler.name));
                        }
                    }
                }
            }
            if !names.insert(&handler.name) {
                return Err(format!("duplicate sourceCalls handler {}", handler.name));
            }
        }
        Ok(())
    }

    pub(super) fn serialized(&self) -> String {
        serde_json::to_string(self).expect("serializable source description")
    }

    pub(super) fn typescript(
        &self,
        program: &ProgramManifest,
        indexes: &[Option<LayoutIndex>],
    ) -> String {
        let entries: Vec<_> = program
            .instructions
            .iter()
            .map(|ix| {
                let accounts: Vec<_> = ix.accounts.iter().map(|role| role.name).collect();
                let context = program.instruction_context(ix);
                let positional = context.is_some() || accounts.is_empty();
                let optional: Vec<_> = context.into_iter().flat_map(|c| c.accounts)
                    .filter(|a| a.optional).map(|a| a.name).collect();
                let handler = self.handlers.iter().find(|handler| handler.name == ix.name);
                let rules = handler.map_or(&[][..], |handler| handler.outcomes.as_slice());
                let expected: BTreeSet<_> = rules.iter().flat_map(|rule| std::iter::once(rule.argument.as_str())
                    .chain(rule.record.iter().map(|record| record.id.as_str())))
                    .chain(handler.into_iter().flat_map(Handler::groups).flat_map(|group| group.bindings.iter().flat_map(|r| {
                        let address = match &r.namespace { Namespace::Wire {argument} => Some(argument.as_str()), Namespace::Account(_) => None };
                        std::iter::once(r.id.as_str()).chain(address)
                    })))
                    .collect();
                let mut offset = ix.discriminator.len();
                let mut operands = Vec::new();
                for arg in ix.args {
                    if operands.len() == expected.len() { break; }
                    let Some(width) = arg.fixed_size().filter(|&size| size > 0) else { break };
                    if expected.contains(arg.name) {
                        operands.push(json!({"name":arg.name,"offset":offset,"size":width,"type":arg.canonical_type}));
                    }
                    let Some(next) = offset.checked_add(usize::from(width)) else { break };
                    offset = next;
                }
                let mut entry = json!({"name":ix.name,"discriminator":ix.discriminator,"accounts":accounts,
                    "positional":positional,"optional":optional,"maxRemaining":ix.remaining_accounts.map_or(0, |r| r.max)});
                if let Some(form) = handler.and_then(|h| h.account_key_form.as_ref()) {
                    let prefix: Vec<_> = ix.args.iter().take_while(|a| a.name != form.argument)
                        .map(|a| wire_step(a).expect("validated key-argument prefix")).collect();
                    entry["keyForm"] = json!({"tag":form.tag,"prefix":prefix});
                }
                if operands.len() < expected.len() {
                    let mut prefix = Vec::new();
                    for arg in ix.args.iter().take(ix.args.iter().rposition(|a| expected.contains(a.name)).map_or(0, |i| i+1)) {
                        let Some(step) = wire_step(arg) else { break };
                        prefix.push(step);
                    }
                    entry["wirePrefix"] = json!(prefix);
                }
                if !expected.is_empty() {
                    entry["operands"] = json!(operands);
                }
                if !rules.is_empty() {
                    let fields: Vec<_> = rules.iter().filter_map(|rule| rule.field_layout(ix, program, indexes)).collect();
                    entry["fieldLayouts"] = json!(fields);
                }
                entry
            })
            .collect();
        let routes = if indexes.iter().any(Option::is_some)
            && self.handlers.iter().any(|h| {
                h.groups().next().is_some() || h.outcomes.iter().any(|rule| rule.record.is_some())
            }) {
            "import { resolveIndexedRecord } from './indexed';\nconst sourceRoutes: SourceRoutes = { locate: (layout, p, ns, id) => resolveIndexedRecord(layout as Parameters<typeof resolveIndexedRecord>[0], p, ns, id) };"
        } else {
            "const sourceRoutes: SourceRoutes = {};"
        };
        format!("import {{ PublicKey, TransactionInstruction }} from \"@solana/web3.js\";\nimport {{ profileMessage, type TransactionScheduleInput }} from \"./transactions\";\n{routes}\nconst sourceCalls: SourceCallTable = {};\nconst sourceEntries: readonly SourceEntry[] = {};\n{}",
            self.serialized(), serde_json::to_string(&entries).expect("serializable entries"),
            include_str!("../source_calls_client.ts"))
    }

    pub(super) fn record_builders(
        &self,
        program: &ProgramManifest,
        indexes: &[Option<LayoutIndex>],
    ) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let ts = TsNames::web3(program).expect("a roll is settled in memory");
        for ix in program.instructions {
            let Some(handler) = self.handlers.iter().find(|h| h.name == ix.name) else {
                continue;
            };
            if handler.groups().next().is_some() {
                if out.is_empty() {
                    out.push_str("\nimport * as ix from './instructions';\n");
                }
                let name = TsIdentifier::Type(ix.name);
                writeln!(out, "export function create{name}WithRecords(args: ix.{}, accounts: ix.{}, programId: PublicKey) {{", ts.args(ix), ts.accounts(ix)).unwrap();
                writeln!(
                    out,
                    "  const instruction = ix.{}(args, accounts, programId);",
                    ts.builder(ix)
                )
                .unwrap();
                writeln!(out, "  const pages = planRecordAccess(programId, [").unwrap();
                for group in handler.groups() {
                    let layout = serde_json::to_string(&group.layout).expect("serializable layout");
                    let owner = group
                        .pinned_owner()
                        .map(|key| format!(", new PublicKey(\"{key}\")"))
                        .unwrap_or_default();
                    for binding in &group.bindings {
                        let namespace = match &binding.namespace {
                            Namespace::Account(role) => {
                                let position = ix
                                    .accounts
                                    .iter()
                                    .position(|a| a.name == role)
                                    .expect("validated namespace");
                                format!("instruction.keys[{position}].pubkey")
                            }
                            Namespace::Wire { argument } => {
                                format!("args.{}", TsIdentifier::Member(argument))
                            }
                        };
                        let id = TsIdentifier::Member(&binding.id);
                        let writable = binding.writable.unwrap_or(true);
                        writeln!(
                            out,
                            "    [{layout}, {namespace}, args.{id}, {writable}{owner}],"
                        )
                        .unwrap();
                    }
                }
                writeln!(out, "  ]);\n  if (pages.some(page => instruction.keys.some(meta => meta.pubkey.equals(page.pubkey)))) throw new Error('Record page aliases a declared account');\n  instruction.keys.push(...pages);\n  return instruction;\n}}").unwrap();
            }
            let [rule] = handler.outcomes.as_slice() else {
                continue;
            };
            let Some(record) = &rule.record else { continue };
            if rule.field_layout(ix, program, indexes).is_none() {
                continue;
            }
            let Some(role) = ix.accounts.iter().find(|role| role.name == rule.role) else {
                continue;
            };
            if !ix.accounts.iter().any(|a| a.name == record.namespace)
                || !ix.args.iter().any(|arg| {
                    arg.name == record.id && arg.scalar() == Some(hopper_schema::Scalar::U64)
                })
            {
                continue;
            }
            if out.is_empty() {
                out.push_str("\nimport * as ix from './instructions';\n");
            }
            let name = TsIdentifier::Type(ix.name);
            let role_name = TsIdentifier::Member(role.name);
            let namespace = TsIdentifier::Member(&record.namespace);
            let id = TsIdentifier::Member(&record.id);
            let layout = serde_json::to_string(role.layout_ref).expect("serializable layout name");
            let (suffix, pass) = if ix.free_remaining().is_some() {
                (
                    ", remainingAccounts: readonly import('@solana/web3.js').AccountMeta[] = []",
                    ", remainingAccounts",
                )
            } else {
                ("", "")
            };
            writeln!(out, "export function create{name}Transition(args: ix.{}, accounts: Omit<ix.{}, '{role_name}'> & {{ {namespace}: PublicKey }}, programId: PublicKey{suffix}) {{", ts.args(ix), ts.accounts(ix)).unwrap();
            if matches!(rule.relation, Relation::Credit | Relation::Debit)
                && ix.args.iter().any(|arg| {
                    arg.name == rule.argument
                        && arg.scalar().is_some_and(|scalar| scalar.is_signed())
                })
            {
                let amount = TsIdentifier::Member(&rule.argument);
                writeln!(out, "  if (args.{amount} < 0) throw new RangeError(\"{amount} must be nonnegative\");").unwrap();
            }
            writeln!(out, "  const record = resolveIndexedRecord({layout}, programId, accounts.{namespace}, args.{id});").unwrap();
            writeln!(out, "  return ix.{}(args, {{...accounts, {role_name}: record.page}}, programId{pass});\n}}", ts.builder(ix)).unwrap();
        }
        out
    }
}

/// What the generated modules call the arguments and the builder of the
/// instruction named `name`.
fn spelled(ts: &TsNames, program: &ProgramManifest, name: &str) -> (String, String) {
    match program.instructions.iter().find(|ix| ix.name == name) {
        Some(ix) => (ts.args(ix), ts.builder(ix)),
        None => {
            let id = TsIdentifier::Type(name);
            (format!("{id}Args"), format!("create{id}Instruction"))
        }
    }
}
