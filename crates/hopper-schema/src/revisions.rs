//! Compile the host's shared revision contracts into client snapshot readers.
//! An instance has no standalone header. A reader needs the authority and
//! the record from the same bank as the instance, even for read-only use.
use crate::{reserved, ProgramManifest, Scalar};
use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt::Write;
use hopper_runtime::{pda, Address};
use serde::{Deserialize, Serialize};

mod fields;
use fields::Projection;

/// Raw manifest extension. Only validated contracts can emit source code.
#[derive(Deserialize, Default)]
#[serde(transparent)]
pub struct Contracts(Vec<Revision>);

/// Decoder inputs checked against the program's fixed account roles.
#[derive(Serialize, Default)]
#[serde(transparent)]
pub struct Clients(Vec<Revision>);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Revision {
    role: String,
    program: [u8; 32],
    record: [u8; 32],
    seed: Vec<u8>,
    version: u8,
    mask: u8,
    length: u32,
    id: [u8; 8],
    body_size: u32,
    layout: String,
    fields: Vec<Field>,
    rules: Vec<Rule>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    kind: String,
    size: u16,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    field: String,
    exact: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<String>,
}

fn identifier(s: &str) -> bool {
    s.bytes()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && s != "_"
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn pascal(s: &str) -> String {
    let mut name = String::new();
    for part in s.split('_').filter(|p| !p.is_empty()) {
        name.push(part.as_bytes()[0].to_ascii_uppercase() as char);
        name.push_str(&part[1..]);
    }
    name
}

impl Contracts {
    /// Check the record derivation independently of the supplied key and
    /// reject role mismatches before generating any client source.
    pub fn validate(self, program: &ProgramManifest) -> Result<Clients, String> {
        let mut names = BTreeSet::new();
        let mut constants = BTreeSet::new();
        for row in &self.0 {
            if row.program != self.0[0].program {
                return Err("shared revisions belong to different programs".into());
            }
            if !identifier(&row.role)
                || !identifier(&pascal(&row.role))
                || !names.insert(pascal(&row.role))
                || !constants.insert(row.role.to_ascii_uppercase())
            {
                return Err(format!(
                    "invalid or duplicate shared revision role {}",
                    row.role
                ));
            }
            row.validate(program)
                .map_err(|why| format!("shared revision {}: {why}", row.role))?;
        }
        Ok(Clients(self.0))
    }
}

impl Revision {
    fn validate(&self, program: &ProgramManifest) -> Result<(), &'static str> {
        if !(2..=63).contains(&self.version)
            || !(9..=32).contains(&self.seed.len())
            || self.seed.ends_with(&self.id)
            || self.length <= self.body_size
        {
            return Err("invalid version, origin seed, layout ID or size");
        }
        let n = self.version - 1;
        if self.mask != n | (((n.count_ones() & 1) as u8) << 7) {
            return Err("wrong version mask");
        }
        let (key, _) = pda::try_find_program_address(
            &[b"hopper:revision:1", &self.seed, &[self.version]],
            &Address::new_from_array(self.program),
        )
        .map_err(|_| "invalid record seeds")?;
        if key.to_bytes() != self.record {
            return Err("wrong record PDA");
        }
        let mut found = false;
        for a in program
            .instructions
            .iter()
            .flat_map(|ix| ix.accounts)
            .filter(|a| a.name == self.role)
        {
            if a.signer || !a.seeds.is_empty() || a.address != Some(self.record) {
                return Err("record must be a fixed non-signer");
            }
            found = true;
        }
        if !found {
            return Err("no instruction uses this record");
        }
        let mut size = 0u32;
        let mut names = BTreeSet::new();
        for f in &self.fields {
            if !identifier(&f.name)
                || !identifier(&pascal(&f.name))
                || !names.insert(pascal(&f.name))
            {
                return Err("invalid or duplicate body field");
            }
            if f.size == 0 {
                return Err("empty wire field");
            }
            if !matches!(f.kind.as_str(), "opaque" | "bytes")
                && Scalar::from_name(&f.kind).is_none_or(|s| s.size() != f.size)
            {
                return Err("invalid wire scalar or width");
            }
            size = size.checked_add(u32::from(f.size)).ok_or("body overflow")?;
        }
        if size != self.body_size {
            return Err("body size differs from field widths");
        }
        for r in &self.rules {
            if !self.fields.iter().any(|f| f.name == r.field)
                || [&r.min, &r.max]
                    .into_iter()
                    .flatten()
                    .any(|s| s.parse::<i128>().is_err())
            {
                return Err("invalid field rule");
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    Go,
    C,
    Kotlin,
    Web3,
    Kit,
}
use Lang::*;

impl Clients {
    /// Omit the extension for programs that have no records.
    pub fn serialized(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| serde_json::to_string(self).expect("serializable revisions"))
    }

    /// Complete C header, including the shared PDA helpers inside its guard.
    pub fn c(&self, program: &ProgramManifest) -> String {
        crate::c_client::WithSnapshots(program, &self.emit(C)).to_string()
    }

    /// Complete Go client with the required imports and a single curve check.
    pub fn go(&self, program: &ProgramManifest) -> String {
        crate::go_client::WithSnapshots(program, &self.emit(Go)).to_string()
    }

    /// Additional Rust items in the generated client module.
    pub fn rust(&self) -> String {
        self.emit(Rust)
    }
    /// Additional Python items alongside the instruction address helpers.
    pub fn python(&self) -> String {
        self.emit(Python)
    }
    /// Additional functions in the Kotlin accounts file.
    pub fn kotlin(&self, program: &ProgramManifest) -> String {
        crate::clientgen::KtWithSnapshots(program, &self.emit(Kotlin)).to_string()
    }
    /// A separate web3.js module re-exported by the generated index.
    pub fn web3(&self) -> String {
        self.emit(Web3)
    }
    /// Additional exports in the Kit module.
    pub fn kit(&self) -> String {
        self.emit(Kit)
    }

    fn emit(&self, lang: Lang) -> String {
        if self.0.is_empty() {
            return String::new();
        }
        let source = match lang {
            Rust => include_str!("revisions/rust.txt"),
            Python => include_str!("revisions/python.txt"),
            Go => include_str!("revisions/go.txt"),
            C => include_str!("revisions/c.txt"),
            Kotlin => include_str!("revisions/kotlin.txt"),
            Web3 => include_str!("revisions/web3.txt"),
            Kit => include_str!("revisions/kit.txt"),
        };
        let (common, decoder) = source.split_once("@decoder").expect("revision template");
        let mut out = String::from(common);
        for row in &self.0 {
            let body = Projection::new(row, lang);
            let bytes = |b: &[u8]| {
                b.iter()
                    .map(|v| {
                        if lang == Kotlin {
                            (*v as i8).to_string()
                        } else {
                            v.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let reader = decoder
                .replace("@role", &row.role)
                .replace("@ROLE", &row.role.to_ascii_uppercase())
                .replace("@camel", &{
                    let mut name = pascal(&row.role);
                    name[..1].make_ascii_lowercase();
                    name
                })
                .replace("@Name", &pascal(&row.role))
                .replace("@program", &bytes(&row.program))
                .replace("@record", &bytes(&row.record))
                .replace("@seed", &bytes(&row.seed))
                .replace("@id", &bytes(&row.id))
                .replace("@mask", &row.mask.to_string())
                .replace("@length", &row.length.to_string())
                .replace("@end", &(1 + row.body_size).to_string())
                .replace("@fields", &body.fields)
                .replace("@checks", &body.checks)
                .replace("@values", &body.values);
            out.push_str(&reader);
        }
        out
    }
}
