//! # Codama Projection Module
//!
//! JSON formatting for the three-tier schema export:
//!
//! ```text
//! ProgramManifest  ⊃  ProgramIdl  ⊃  CodamaProjection
//!       (rich)         (public)         (interop)
//! ```
//!
//! All formatters use `core::fmt::Write` so they work in `#![no_std]`.
//!
//! The interop tier is a reduced projection under Hopper's own key names.
//! Its name is older than the format: it is not a Codama IDL, and the
//! Codama library does not read it. [`crate::codama_idl::CodamaIdl`]
//! writes one from a manifest.

use core::fmt;

use crate::{
    ArgDescriptor, CodamaProjection, CompatibilityPair, DescriptorGroup, DescriptorMetadata,
    EventDescriptor, FieldDescriptor, IdlAccountEntry, InstructionDescriptor, LayoutFingerprint,
    LayoutKind, LayoutManifest, MigrationPolicy, PdaSeedHint, PolicyDescriptor, ProgramIdl,
    ProgramManifest,
};

// ---------------------------------------------------------------------------
// Shared JSON helpers
// ---------------------------------------------------------------------------

fn write_json_str(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    write!(f, "\"")?;
    for c in s.chars() {
        match c {
            '"' => write!(f, "\\\"")?,
            '\\' => write!(f, "\\\\")?,
            '\n' => write!(f, "\\n")?,
            '\r' => write!(f, "\\r")?,
            '\t' => write!(f, "\\t")?,
            _ => write!(f, "{}", c)?,
        }
    }
    write!(f, "\"")
}

fn write_hex_json(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    write!(f, "\"")?;
    for b in bytes {
        write!(f, "{:02x}", b)?;
    }
    write!(f, "\"")
}

fn write_indent(f: &mut fmt::Formatter<'_>, level: usize) -> fmt::Result {
    for _ in 0..level {
        write!(f, "  ")?;
    }
    Ok(())
}

fn write_str_array(f: &mut fmt::Formatter<'_>, items: &[&str], indent: usize) -> fmt::Result {
    if items.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, s) in items.iter().enumerate() {
        write_indent(f, indent + 1)?;
        write_json_str(f, s)?;
        if i + 1 < items.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

// ---------------------------------------------------------------------------
// FieldDescriptor JSON
// ---------------------------------------------------------------------------

fn write_field_json(
    f: &mut fmt::Formatter<'_>,
    field: &FieldDescriptor,
    indent: usize,
) -> fmt::Result {
    write_indent(f, indent)?;
    write!(f, "{{ \"name\": ")?;
    write_json_str(f, field.name)?;
    write!(f, ", \"type\": ")?;
    write_json_str(f, field.canonical_type)?;
    write!(
        f,
        ", \"size\": {}, \"offset\": {}",
        field.size, field.offset
    )?;
    write!(f, ", \"intent\": ")?;
    write_json_str(f, field.intent.name())?;
    // What the type resolves to, as for an argument: only where the
    // layout's spelling does not already say it.
    if let Some(resolved) = field.resolved() {
        write!(f, ", \"resolved\": ")?;
        write_json_str(f, resolved)?;
    }
    write!(f, " }}")
}

fn write_fields_json(
    f: &mut fmt::Formatter<'_>,
    fields: &[FieldDescriptor],
    indent: usize,
) -> fmt::Result {
    if fields.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, field) in fields.iter().enumerate() {
        write_field_json(f, field, indent + 1)?;
        if i + 1 < fields.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

// ---------------------------------------------------------------------------
// ArgDescriptor JSON
// ---------------------------------------------------------------------------

fn write_args_json(
    f: &mut fmt::Formatter<'_>,
    args: &[ArgDescriptor],
    indent: usize,
) -> fmt::Result {
    if args.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, arg) in args.iter().enumerate() {
        write_indent(f, indent + 1)?;
        write!(f, "{{ \"name\": ")?;
        write_json_str(f, arg.name)?;
        write!(f, ", \"type\": ")?;
        write_json_str(f, arg.canonical_type)?;
        write!(f, ", \"size\": {}", arg.size)?;
        match arg.encoding {
            crate::ArgEncoding::Fixed => write!(f, ", \"encoding\": \"fixed\"")?,
            crate::ArgEncoding::BoundedVec {
                max_len,
                element_size,
            } => write!(
                f,
                ", \"encoding\": \"boundedVec\", \"maxLen\": {}, \"elementSize\": {}",
                max_len, element_size
            )?,
            crate::ArgEncoding::BoundedString { max_len } => write!(
                f,
                ", \"encoding\": \"boundedString\", \"maxLen\": {}",
                max_len
            )?,
            crate::ArgEncoding::Rest => write!(f, ", \"encoding\": \"rest\"")?,
        }
        // What the type resolves to, beside the handler's spelling of it:
        // `"type": "Nonce", "resolved": "u16"`. A row whose spelling says
        // it already has no such key, so a program with no alias writes
        // the manifest it always wrote. Neither has an argument whose type
        // declares nothing.
        if arg.is_resolved() && !arg.spelling_resolves() {
            write!(f, ", \"resolved\": \"")?;
            arg.write_resolved(f)?;
            write!(f, "\"")?;
        }
        write!(f, " }}")?;
        if i + 1 < args.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

// ---------------------------------------------------------------------------
// CodamaProjection JSON
// ---------------------------------------------------------------------------

fn write_idl_account_json(
    f: &mut fmt::Formatter<'_>,
    a: &IdlAccountEntry,
    indent: usize,
) -> fmt::Result {
    write_indent(f, indent)?;
    writeln!(f, "{{")?;
    write_indent(f, indent + 1)?;
    write!(f, "\"name\": ")?;
    write_json_str(f, a.name)?;
    writeln!(f, ",")?;
    write_indent(f, indent + 1)?;
    writeln!(f, "\"writable\": {},", a.writable)?;
    write_indent(f, indent + 1)?;
    write!(f, "\"signer\": {}", a.signer)?;
    if !a.layout_ref.is_empty() {
        writeln!(f, ",")?;
        write_indent(f, indent + 1)?;
        write!(f, "\"layoutRef\": ")?;
        write_json_str(f, a.layout_ref)?;
    }
    if !a.pda_seeds.is_empty() {
        writeln!(f, ",")?;
        write_indent(f, indent + 1)?;
        write!(f, "\"pdaSeeds\": ")?;
        write_pda_seeds_json(f, a.pda_seeds, indent + 1)?;
    }
    writeln!(f)?;
    write_indent(f, indent)?;
    write!(f, "}}")
}

fn write_pda_seeds_json(
    f: &mut fmt::Formatter<'_>,
    seeds: &[PdaSeedHint],
    indent: usize,
) -> fmt::Result {
    writeln!(f, "[")?;
    for (i, seed) in seeds.iter().enumerate() {
        write_indent(f, indent + 1)?;
        write!(f, "{{ \"kind\": ")?;
        write_json_str(f, seed.kind)?;
        write!(f, ", \"value\": ")?;
        write_json_str(f, seed.value)?;
        write!(f, " }}")?;
        if i + 1 < seeds.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

/// Wrapper for JSON formatting of `CodamaProjection`.
///
/// This is the interop subset under Hopper's own key names, not a Codama
/// IDL. [`CodamaIdl`](crate::codama_idl::CodamaIdl) writes one.
pub struct CodamaJson<'a>(pub &'a CodamaProjection);

impl<'a> fmt::Display for CodamaJson<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = self.0;
        writeln!(f, "{{")?;
        write!(f, "  \"name\": ")?;
        write_json_str(f, p.name)?;
        writeln!(f, ",")?;
        write!(f, "  \"version\": ")?;
        write_json_str(f, p.version)?;
        writeln!(f, ",")?;

        // Instructions
        write!(f, "  \"instructions\": ")?;
        if p.instructions.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, ix) in p.instructions.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, ix.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminator\": {},", ix.discriminator)?;
                write_indent(f, 3)?;
                write!(f, "\"args\": ")?;
                write_args_json(f, ix.args, 3)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                write!(f, "\"accounts\": ")?;
                if ix.accounts.is_empty() {
                    write!(f, "[]")?;
                } else {
                    writeln!(f, "[")?;
                    for (j, a) in ix.accounts.iter().enumerate() {
                        write_idl_account_json(f, a, 4)?;
                        if j + 1 < ix.accounts.len() {
                            writeln!(f, ",")?;
                        } else {
                            writeln!(f)?;
                        }
                    }
                    write_indent(f, 3)?;
                    write!(f, "]")?;
                }
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.instructions.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Accounts
        write!(f, "  \"accounts\": ")?;
        if p.accounts.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, a) in p.accounts.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, a.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminator\": {},", a.discriminator)?;
                write_indent(f, 3)?;
                writeln!(f, "\"size\": {},", a.size)?;
                write_indent(f, 3)?;
                write!(f, "\"fields\": ")?;
                write_fields_json(f, a.fields, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.accounts.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Events
        write!(f, "  \"events\": ")?;
        if p.events.is_empty() {
            writeln!(f, "[]")?;
        } else {
            writeln!(f, "[")?;
            for (i, e) in p.events.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, e.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminator\": {},", e.discriminator)?;
                write_indent(f, 3)?;
                write!(f, "\"fields\": ")?;
                write_fields_json(f, e.fields, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.events.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ]")?;
        }

        write!(f, "}}")
    }
}

// ---------------------------------------------------------------------------
// ProgramIdl JSON
// ---------------------------------------------------------------------------

/// Wrapper for JSON formatting of `ProgramIdl`.
pub struct IdlJson<'a>(pub &'a ProgramIdl);

impl<'a> fmt::Display for IdlJson<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = self.0;
        writeln!(f, "{{")?;
        write!(f, "  \"name\": ")?;
        write_json_str(f, p.name)?;
        writeln!(f, ",")?;
        write!(f, "  \"version\": ")?;
        write_json_str(f, p.version)?;
        writeln!(f, ",")?;
        write!(f, "  \"description\": ")?;
        write_json_str(f, p.description)?;
        writeln!(f, ",")?;

        // Instructions
        write!(f, "  \"instructions\": ")?;
        if p.instructions.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, ix) in p.instructions.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, ix.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"tag\": {},", ix.tag)?;
                write_indent(f, 3)?;
                write!(f, "\"args\": ")?;
                write_args_json(f, ix.args, 3)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                write!(f, "\"accounts\": ")?;
                if ix.accounts.is_empty() {
                    write!(f, "[]")?;
                } else {
                    writeln!(f, "[")?;
                    for (j, a) in ix.accounts.iter().enumerate() {
                        write_idl_account_json(f, a, 4)?;
                        if j + 1 < ix.accounts.len() {
                            writeln!(f, ",")?;
                        } else {
                            writeln!(f)?;
                        }
                    }
                    write_indent(f, 3)?;
                    write!(f, "]")?;
                }
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.instructions.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Accounts
        write!(f, "  \"accounts\": ")?;
        if p.accounts.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, a) in p.accounts.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, a.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"disc\": {},", a.disc)?;
                write_indent(f, 3)?;
                writeln!(f, "\"version\": {},", a.version)?;
                write_indent(f, 3)?;
                write!(f, "\"layoutId\": ")?;
                write_hex_json(f, &a.layout_id)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"totalSize\": {},", a.total_size)?;
                write_indent(f, 3)?;
                write!(f, "\"fields\": ")?;
                write_fields_json(f, a.fields, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.accounts.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Events
        write!(f, "  \"events\": ")?;
        if p.events.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, e) in p.events.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, e.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"tag\": {},", e.tag)?;
                write_indent(f, 3)?;
                write!(f, "\"fields\": ")?;
                write_fields_json(f, e.fields, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.events.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Fingerprints
        write!(f, "  \"fingerprints\": ")?;
        if p.fingerprints.is_empty() {
            writeln!(f, "[]")?;
        } else {
            writeln!(f, "[")?;
            for (i, (fp, name)) in p.fingerprints.iter().enumerate() {
                write_indent(f, 2)?;
                write!(f, "{{ \"layoutId\": ")?;
                write_hex_json(f, fp)?;
                write!(f, ", \"name\": ")?;
                write_json_str(f, name)?;
                write!(f, " }}")?;
                if i + 1 < p.fingerprints.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ]")?;
        }

        write!(f, "}}")
    }
}

// ---------------------------------------------------------------------------
// ProgramManifest JSON
// ---------------------------------------------------------------------------

/// Wrapper for JSON formatting of `ProgramManifest`.
pub struct ManifestJson<'a>(pub &'a ProgramManifest);

/// Line printed before the manifest JSON by the `#[test]` that
/// `hopper::program_manifest!` emits. `hopper compile --emit manifest
/// --package` runs that test and reads the JSON back between the markers.
pub const MANIFEST_EXPORT_BEGIN: &str = "<<<hopper-manifest-json-begin>>>";
/// Line printed after the manifest JSON by the same test.
pub const MANIFEST_EXPORT_END: &str = "<<<hopper-manifest-json-end>>>";

impl<'a> fmt::Display for ManifestJson<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_manifest(f, self.0, &[], &[], ManifestTables::default(), None, None)
    }
}

/// [`ManifestJson`] plus the layouts' `#[check]` rules, written as the
/// `fieldRules` key. `hopper::program_manifest!` prints this one. The key
/// is left out when no layout declares a rule, so a program without rules
/// exports the same bytes as before.
pub struct ManifestJsonWithRules<'a>(pub &'a ProgramManifest, pub &'a [crate::LayoutRules]);

impl<'a> fmt::Display for ManifestJsonWithRules<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_manifest(
            f,
            self.0,
            self.1,
            &[],
            ManifestTables::default(),
            None,
            None,
        )
    }
}

/// Source-generated manifest including logical array addressing contracts.
pub struct ManifestJsonWithIndexes<'a>(
    pub &'a ProgramManifest,
    pub &'a [crate::LayoutRules],
    pub &'a [Option<crate::LayoutIndex>],
);

impl fmt::Display for ManifestJsonWithIndexes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_manifest(
            f,
            self.0,
            self.1,
            self.2,
            ManifestTables::default(),
            None,
            None,
        )
    }
}

impl<'a> ManifestJsonWithIndexes<'a> {
    /// Include the pre-serialized JSON object produced by the host program
    /// macro. Its source descriptions are advisory and outside the on-chain
    /// interface commitment. Callers loading a manifest must parse the object
    /// before passing its serialized form here.
    pub fn with_source_calls(self, calls_json: &'a str) -> impl fmt::Display + 'a {
        self.with_extensions(Some(calls_json), None)
    }

    /// Include validated JSON for source calls and canonical PDA derivations.
    pub fn with_extensions(
        self,
        calls: Option<&'a str>,
        recipes: Option<&'a str>,
    ) -> impl fmt::Display + 'a {
        self.with_placements(calls, recipes, &[])
    }

    /// Emit both classic lane counts and indexes with a sparse page mask.
    pub fn with_placements(
        self,
        calls: Option<&'a str>,
        recipes: Option<&'a str>,
        masks: &'a [Option<crate::MaskedLayoutIndex>],
    ) -> impl fmt::Display + 'a {
        self.with_index_tables(calls, recipes, masks, &[])
    }

    /// Include the complete address contracts in the program manifest.
    pub fn with_index_tables(
        self,
        calls: Option<&'a str>,
        recipes: Option<&'a str>,
        masks: &'a [Option<crate::MaskedLayoutIndex>],
        banks: &'a [Option<crate::BankedLayoutIndex>],
    ) -> impl fmt::Display + 'a {
        self.with_contracts(calls, recipes, masks, banks, None)
    }

    /// Include the account fact contracts exported by the program's host printer.
    pub fn with_contracts(
        self,
        calls: Option<&'a str>,
        recipes: Option<&'a str>,
        masks: &'a [Option<crate::MaskedLayoutIndex>],
        banks: &'a [Option<crate::BankedLayoutIndex>],
        facts: Option<&'a str>,
    ) -> impl fmt::Display + 'a {
        self.with_revisions(calls, recipes, masks, banks, facts, None)
    }

    /// Include the shared snapshot contracts alongside the ordinary account rows.
    pub fn with_revisions(
        self,
        calls: Option<&'a str>,
        recipes: Option<&'a str>,
        masks: &'a [Option<crate::MaskedLayoutIndex>],
        banks: &'a [Option<crate::BankedLayoutIndex>],
        facts: Option<&'a str>,
        revisions: Option<&'a str>,
    ) -> impl fmt::Display + 'a {
        struct WithExtensions<'a>(
            ManifestJsonWithIndexes<'a>,
            Option<&'a str>,
            Option<&'a str>,
            ManifestTables<'a>,
        );
        impl fmt::Display for WithExtensions<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let WithExtensions(
                    ManifestJsonWithIndexes(program, rules, indexes),
                    calls,
                    recipes,
                    tables,
                ) = self;
                write_manifest(f, program, rules, indexes, *tables, *calls, *recipes)
            }
        }
        WithExtensions(
            self,
            calls,
            recipes,
            ManifestTables {
                masks,
                banks,
                facts,
                revisions,
            },
        )
    }
}

/// Rules for a fixed body even when it is not a standalone account.
#[cfg(not(target_os = "solana"))]
pub trait RevisionSchema: crate::SchemaExport + hopper_runtime::RevisionBody {
    /// All rules checked by the on-chain revision reader.
    const RULES: &'static [crate::FieldRule];
}

/// One host-side decoder contract, derived from the same constant as the record address.
#[cfg(not(target_os = "solana"))]
pub struct RevisionJson<'a, O, T>(pub &'a str, pub &'a hopper_runtime::SharedRevision<O, T>);

#[cfg(not(target_os = "solana"))]
impl<O, T> fmt::Display for RevisionJson<'_, O, T>
where
    O: hopper_runtime::RevisionBody + hopper_runtime::layout::StoredBump,
    T: RevisionSchema,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (program, seed) = self.1.origin();
        let body = T::layout_manifest();
        write!(f, "{{\"role\":")?;
        write_json_str(f, self.0.strip_prefix("r#").unwrap_or(self.0))?;
        write!(f, ",\"program\":{:?},\"record\":{:?},\"seed\":{:?},\"version\":{},\"mask\":{},\"length\":{},\"id\":{:?},\"bodySize\":{},\"layout\":",
            program.to_bytes(), self.1.address().to_bytes(), seed, T::VERSION,
            self.1.creation_bump(0), O::SIZE, self.1.layout_id(), core::mem::size_of::<T>())?;
        write_json_str(f, body.name)?;
        write!(f, ",\"fields\":[")?;
        for (i, field) in body.fields.iter().enumerate() {
            if i != 0 {
                write!(f, ",")?;
            }
            write!(f, "{{\"name\":")?;
            write_json_str(f, field.name)?;
            write!(f, ",\"kind\":")?;
            let kind = match field.kind {
                crate::ArgKind::Scalar(s) => s.name(),
                _ if field.canonical_type.starts_with("[u8;") => "bytes",
                _ => "opaque",
            };
            write_json_str(f, kind)?;
            write!(f, ",\"size\":{}}}", field.size)?;
        }
        write!(f, "],\"rules\":[")?;
        for (i, rule) in T::RULES.iter().enumerate() {
            if i != 0 {
                write!(f, ",")?;
            }
            write!(f, "{{\"field\":")?;
            write_json_str(f, rule.field)?;
            write!(f, ",\"exact\":{}", rule.exact)?;
            if let Some(v) = rule.min {
                write!(f, ",\"min\":\"{v}\"")?;
            }
            if let Some(v) = rule.max {
                write!(f, ",\"max\":\"{v}\"")?;
            }
            write!(f, "}}")?;
        }
        write!(f, "]}}")
    }
}

fn write_field_rules(f: &mut fmt::Formatter<'_>, layouts: &[crate::LayoutRules]) -> fmt::Result {
    writeln!(f, "[")?;
    let mut first_layout = true;
    for layout in layouts.iter().filter(|l| !l.rules.is_empty()) {
        if !first_layout {
            writeln!(f, ",")?;
        }
        first_layout = false;
        write_indent(f, 2)?;
        write!(f, "{{ \"layout\": ")?;
        write_json_str(f, layout.layout)?;
        writeln!(f, ", \"rules\": [")?;
        for (i, rule) in layout.rules.iter().enumerate() {
            write_indent(f, 3)?;
            write!(f, "{{ \"field\": ")?;
            write_json_str(f, rule.field)?;
            write!(f, ", \"rule\": ")?;
            write_json_str(f, rule.rule)?;
            // Bounds are decimal strings: an `i128` does not fit a JSON
            // number every reader can hold.
            match rule.min {
                Some(min) => write!(f, ", \"min\": \"{min}\"")?,
                None => write!(f, ", \"min\": null")?,
            }
            match rule.max {
                Some(max) => write!(f, ", \"max\": \"{max}\"")?,
                None => write!(f, ", \"max\": null")?,
            }
            write!(f, ", \"exact\": {} }}", rule.exact)?;
            if i + 1 < layout.rules.len() {
                writeln!(f, ",")?;
            } else {
                writeln!(f)?;
            }
        }
        write_indent(f, 2)?;
        write!(f, "] }}")?;
    }
    writeln!(f)?;
    write_indent(f, 1)?;
    write!(f, "]")
}

#[derive(Clone, Copy, Default)]
struct ManifestTables<'a> {
    masks: &'a [Option<crate::MaskedLayoutIndex>],
    banks: &'a [Option<crate::BankedLayoutIndex>],
    facts: Option<&'a str>,
    revisions: Option<&'a str>,
}

fn write_manifest(
    f: &mut fmt::Formatter<'_>,
    p: &ProgramManifest,
    field_rules: &[crate::LayoutRules],
    indexes: &[Option<crate::LayoutIndex>],
    tables: ManifestTables<'_>,
    source_calls: Option<&str>,
    address_recipes: Option<&str>,
) -> fmt::Result {
    writeln!(f, "{{")?;
    write!(f, "  \"name\": ")?;
    write_json_str(f, p.name)?;
    writeln!(f, ",")?;
    write!(f, "  \"version\": ")?;
    write_json_str(f, p.version)?;
    writeln!(f, ",")?;
    write!(f, "  \"description\": ")?;
    write_json_str(f, p.description)?;
    writeln!(f, ",")?;

    // Layouts
    write!(f, "  \"layouts\": ")?;
    write_layout_array(f, p.layouts)?;
    writeln!(f, ",")?;

    // Instructions
    write!(f, "  \"instructions\": ")?;
    write_instruction_array(f, p.instructions)?;
    writeln!(f, ",")?;

    // Events
    write!(f, "  \"events\": ")?;
    write_event_array(f, p.events)?;
    writeln!(f, ",")?;

    // Errors. Present only when the program lists an error type, so a
    // manifest without one is byte-identical to what it was before the key
    // existed.
    if !p.errors.is_empty() {
        writeln!(f, "  \"errors\": [")?;
        for (i, error) in p.errors.iter().enumerate() {
            write!(f, "    {{ \"name\": ")?;
            write_json_str(f, error.name)?;
            write!(f, ", \"code\": {}", error.code)?;
            if !error.invariant.is_empty() {
                write!(f, ", \"invariant\": ")?;
                write_json_str(f, error.invariant)?;
            }
            if !error.doc.is_empty() {
                write!(f, ", \"msg\": ")?;
                write_json_str(f, error.doc)?;
            }
            writeln!(f, " }}{}", if i + 1 < p.errors.len() { "," } else { "" })?;
        }
        writeln!(f, "  ],")?;
    }

    // Policies
    write!(f, "  \"policies\": ")?;
    write_policy_array(f, p.policies)?;
    writeln!(f, ",")?;

    // Operational layout metadata and typed context contracts are part of
    // the rich manifest. Omitting them made a source-emitted manifest lose
    // PDA, lifecycle, owner, address, parametric-write, and lamport rules
    // when the CLI loaded it again.
    write!(f, "  \"layoutMetadata\": ")?;
    write_layout_metadata_array(f, p.layout_metadata)?;
    writeln!(f, ",")?;
    write!(f, "  \"contexts\": ")?;
    write_context_array(f, p.contexts)?;
    writeln!(f, ",")?;

    // Compatibility rules
    write!(f, "  \"compatRules\": ")?;
    write_compat_pair_array(f, p.compatibility_pairs)?;
    writeln!(f, ",")?;

    // Receipt wire schema
    write!(f, "  \"receiptSchema\": ")?;
    write_receipt_schema(f)?;
    writeln!(f, ",")?;

    // Value rules on layout fields, when any layout declares one.
    if field_rules.iter().any(|l| !l.rules.is_empty()) {
        write!(f, "  \"fieldRules\": ")?;
        write_field_rules(f, field_rules)?;
        writeln!(f, ",")?;
    }

    let mut indexes = indexes
        .iter()
        .flatten()
        .map(|i| (i, None, None))
        .chain(
            tables
                .masks
                .iter()
                .flatten()
                .map(|m| (&m.index, Some(m.page_mask), None)),
        )
        .chain(
            tables
                .banks
                .iter()
                .flatten()
                .map(|b| (&b.index, None, Some(b.bank_bits))),
        )
        .peekable();
    if indexes.peek().is_some() {
        write!(f, "  \"indexes\": [")?;
        while let Some((index, mask, banks)) = indexes.next() {
            write!(f, "{{\"layout\":")?;
            write_json_str(f, index.layout)?;
            write!(f, ",\"field\":")?;
            write_json_str(f, index.field)?;
            if let Some(layout) = p
                .layouts
                .iter()
                .find(|l| l.name == index.layout && l.has_packed_epoch())
            {
                write!(f, ",\"addressId\":")?;
                write_hex_json(
                    f,
                    &hopper_core::placement::packed_page_seed(layout.layout_id),
                )?;
            }
            let scheme = if let Some(bits) = banks {
                write!(f, ",\"bankBits\":[")?;
                for (i, byte) in bits.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{byte}")?;
                }
                write!(f, "]")?;
                hopper_core::placement::BANK_SCHEME
            } else if let Some(mask) = mask {
                write!(f, ",\"pageMask\":{mask}")?;
                hopper_core::placement::MASK_SCHEME
            } else {
                "hopper-index-v1"
            };
            write!(
                f,
                ",\"scheme\":\"{scheme}\",\"slots\":{},\"lanes\":{}}}",
                index.slots, index.lanes
            )?;
            if indexes.peek().is_some() {
                write!(f, ",")?;
            }
        }
        writeln!(f, "],")?;
    }

    if let Some(calls) = source_calls {
        writeln!(f, "  \"sourceCalls\": {calls},")?;
    }
    if let Some(recipes) = address_recipes {
        writeln!(f, "  \"addressRecipes\": {recipes},")?;
    }
    if let Some(revisions) = tables.revisions {
        writeln!(f, "  \"sharedRevisions\": {revisions},")?;
    }
    if let Some(facts) = tables.facts {
        writeln!(f, "  \"accountFacts\": {facts},")?;
    }

    // Tooling hints
    write!(f, "  \"toolingHints\": ")?;
    write_str_array(f, p.tooling_hints, 1)?;
    writeln!(f)?;

    write!(f, "}}")
}

fn write_layout_array(f: &mut fmt::Formatter<'_>, layouts: &[LayoutManifest]) -> fmt::Result {
    if layouts.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, l) in layouts.iter().enumerate() {
        write_indent(f, 2)?;
        writeln!(f, "{{")?;
        write_indent(f, 3)?;
        write!(f, "\"name\": ")?;
        write_json_str(f, l.name)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"disc\": {},", l.disc)?;
        write_indent(f, 3)?;
        writeln!(f, "\"version\": {},", l.version)?;
        write_indent(f, 3)?;
        write!(f, "\"layoutId\": ")?;
        write_hex_json(f, &l.layout_id)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"totalSize\": {},", l.total_size)?;
        write_indent(f, 3)?;
        writeln!(f, "\"hasDynamicTail\": {},", l.has_dynamic_tail)?;
        // A layout with no header says so, since `disc` above is not
        // stored in its accounts. A reader that predates the form still
        // has the offsets, which begin at zero.
        if l.has_tag0() {
            write_indent(f, 3)?;
            writeln!(f, "\"headerLen\": 0,")?;
            if let Some(tag) = l.final_tag() {
                write_indent(f, 3)?;
                writeln!(f, "\"finalTag\": {tag},")?;
            }
        }
        write_indent(f, 3)?;
        writeln!(f, "\"fieldCount\": {},", l.field_count)?;
        write_indent(f, 3)?;
        write!(f, "\"fields\": ")?;
        write_fields_json(f, l.fields, 3)?;
        writeln!(f, ",")?;
        // Semantic fingerprint (v2)
        let fp = LayoutFingerprint::from_manifest(l);
        write_indent(f, 3)?;
        write!(f, "\"semanticFingerprint\": ")?;
        write_hex_json(f, &fp.semantic_hash)?;
        writeln!(f)?;
        write_indent(f, 2)?;
        write!(f, "}}")?;
        if i + 1 < layouts.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 1)?;
    write!(f, "]")
}

fn write_instruction_array(
    f: &mut fmt::Formatter<'_>,
    instrs: &[InstructionDescriptor],
) -> fmt::Result {
    if instrs.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, ix) in instrs.iter().enumerate() {
        write_indent(f, 2)?;
        writeln!(f, "{{")?;
        write_indent(f, 3)?;
        write!(f, "\"name\": ")?;
        write_json_str(f, ix.name)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"tag\": {},", ix.tag)?;
        write_indent(f, 3)?;
        write!(f, "\"discriminatorBytes\": [")?;
        for (d, byte) in ix.discriminator.iter().enumerate() {
            if d > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{}", byte)?;
        }
        writeln!(f, "],")?;
        write_indent(f, 3)?;
        write!(f, "\"args\": ")?;
        write_args_json(f, ix.args, 3)?;
        writeln!(f, ",")?;
        // Present only for a handler that returns a value: an absent key
        // means the instruction sets no return data.
        if let Some(returned) = ix.returns {
            write_indent(f, 3)?;
            write!(f, "\"returns\": {{ \"type\": ")?;
            write_json_str(f, returned.canonical_type)?;
            write!(f, ", \"size\": {}, \"encoding\": \"fixed\"", returned.size)?;
            // What the type resolves to, as for an argument: only where the
            // handler's spelling does not already say it.
            if returned.is_resolved() && !returned.spelling_resolves() {
                write!(f, ", \"resolved\": \"")?;
                returned.write_resolved(f)?;
                write!(f, "\"")?;
            }
            writeln!(f, " }},")?;
        }
        write_indent(f, 3)?;
        write!(f, "\"accounts\": ")?;
        write_account_entry_array(f, ix.accounts, 3)?;
        writeln!(f, ",")?;
        if let Some(remaining) = ix.remaining_accounts {
            write_indent(f, 3)?;
            writeln!(f, "\"remainingAccountsMax\": {},", remaining.max)?;
            // Present only when the instruction's context takes account
            // groups: what the front of the remaining accounts is made of.
            if !remaining.groups.is_empty() {
                write_indent(f, 3)?;
                write!(f, "\"accountGroups\": ")?;
                write_account_groups_json(f, remaining.groups, 3)?;
                writeln!(f, ",")?;
            }
        }
        write_indent(f, 3)?;
        write!(f, "\"capabilities\": ")?;
        write_str_array(f, ix.capabilities, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"policyPack\": ")?;
        write_json_str(f, ix.policy_pack)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"receiptExpected\": {},", ix.receipt_expected)?;
        // Measured CU upper bound (SIMD-553 play: tight client compute
        // budgets are the cheapest transactions). Emitted only when the
        // author published an estimate; 0 means unknown and the key is
        // omitted entirely so consumers never mistake "unmeasured" for
        // "costs zero CU".
        if ix.cu_estimate > 0 {
            write_indent(f, 3)?;
            writeln!(f, "\"cuEstimate\": {},", ix.cu_estimate)?;
        }
        write_indent(f, 3)?;
        writeln!(f, "\"strictWrites\": {},", ix.strict_writes)?;
        // Publish this only when the write set covers both
        // mutation dimensions (data ranges + lamports). A `false` value
        // is never emitted, absence means "not mutation-complete", so
        // a consumer can never mistake an older manifest (which lacks
        // the key entirely) for a completeness claim. `lamportAccounts`
        // rides along because a demotion decision needs it: an account
        // with no data range may still be a declared lamport
        // credit/debit target and must stay writable.
        if ix.mutation_complete {
            write_indent(f, 3)?;
            writeln!(f, "\"mutationComplete\": true,")?;
            write_indent(f, 3)?;
            write!(f, "\"lamportAccounts\": [")?;
            for (k, idx) in ix.lamport_accounts.iter().enumerate() {
                if k > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{}", idx)?;
            }
            writeln!(f, "],")?;
        }
        write_indent(f, 3)?;
        write!(f, "\"writeRanges\": ")?;
        write_write_ranges_json(f, ix, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"parametricWriteRanges\": ")?;
        write_parametric_write_ranges_json(f, ix.parametric_write_ranges, 3)?;
        writeln!(f)?;
        write_indent(f, 2)?;
        write!(f, "}}")?;
        if i + 1 < instrs.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 1)?;
    write!(f, "]")
}

fn write_parametric_write_ranges_json(
    f: &mut fmt::Formatter<'_>,
    ranges: &[crate::ParametricWriteRange],
    indent: usize,
) -> fmt::Result {
    if ranges.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (index, range) in ranges.iter().enumerate() {
        write_indent(f, indent + 1)?;
        write!(
            f,
            "{{ \"accountIndex\": {}, \"baseOffset\": {}, \"stride\": {}, \"cellSize\": {}, \"count\": {}, \"argumentIndex\": {}, \"argument\": ",
            range.account_index,
            range.base_offset,
            range.stride,
            range.cell_size,
            range.count,
            range.argument_index,
        )?;
        write_json_str(f, range.argument_name)?;
        write!(f, ", \"segment\": ")?;
        write_json_str(f, range.segment_name)?;
        write!(f, " }}")?;
        if index + 1 < ranges.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

/// `, "oneOf": [{ "name": "Warden", "signer": true }, ..]`: the variants
/// of a choice, in the order the program tries them. Nothing for an
/// account that is not a choice.
fn write_variants_json(
    f: &mut fmt::Formatter<'_>,
    variants: &[crate::ChoiceVariant],
) -> fmt::Result {
    if variants.is_empty() {
        return Ok(());
    }
    write!(f, ", \"oneOf\": [")?;
    for (i, variant) in variants.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "{{ \"name\": ")?;
        write_json_str(f, variant.name)?;
        write!(f, ", \"signer\": {} }}", variant.signer)?;
    }
    write!(f, "]")
}

fn write_account_entry_array(
    f: &mut fmt::Formatter<'_>,
    accounts: &[crate::AccountEntry],
    indent: usize,
) -> fmt::Result {
    if accounts.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, a) in accounts.iter().enumerate() {
        write_indent(f, indent + 1)?;
        write!(f, "{{ \"name\": ")?;
        write_json_str(f, a.name)?;
        write!(
            f,
            ", \"writable\": {}, \"signer\": {}",
            a.writable, a.signer
        )?;
        if !a.layout_ref.is_empty() {
            write!(f, ", \"layoutRef\": ")?;
            write_json_str(f, a.layout_ref)?;
        }
        if !a.seeds.is_empty() {
            write!(f, ", \"seeds\": ")?;
            write_str_array(f, a.seeds, indent + 1)?;
        }
        if let Some(address) = a.address {
            write!(f, ", \"address\": \"{}\"", crate::Base58Address(address))?;
        }
        write_variants_json(f, a.variants)?;
        write!(f, " }}")?;
        if i + 1 < accounts.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

/// The account groups an instruction takes after its own accounts, as a
/// JSON array in the order they are passed.
///
/// Each entry is `{ "name": "<field>", "group": "<type>", "min": N,
/// "max": N, "accounts": [{ "name", "writable", "signer" }] }`. `min` and
/// `max` count groups, and are equal for an array. `accounts` is one group.
/// An account the group fixes the address of has it as `"address"`, in
/// base58, and it is the same account in every group passed.
fn write_account_groups_json(
    f: &mut fmt::Formatter<'_>,
    groups: &[crate::AccountGroupDescriptor],
    indent: usize,
) -> fmt::Result {
    writeln!(f, "[")?;
    for (i, group) in groups.iter().enumerate() {
        write_indent(f, indent + 1)?;
        write!(f, "{{ \"name\": ")?;
        write_json_str(f, group.name)?;
        write!(f, ", \"group\": ")?;
        write_json_str(f, group.group)?;
        write!(
            f,
            ", \"min\": {}, \"max\": {}, \"accounts\": [",
            group.min, group.max
        )?;
        for (a, account) in group.accounts.iter().enumerate() {
            if a > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{{ \"name\": ")?;
            write_json_str(f, account.name)?;
            write!(
                f,
                ", \"writable\": {}, \"signer\": {}",
                account.writable, account.signer
            )?;
            if let Some(address) = account.address {
                write!(f, ", \"address\": \"{}\"", crate::Base58Address(address))?;
            }
            write_variants_json(f, account.variants)?;
            write!(f, " }}")?;
        }
        write!(f, "] }}")?;
        if i + 1 < groups.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

/// Emit an instruction's declared byte-range write-set as a JSON array.
///
/// Each entry is `{ "account": "<name>", "accountIndex": N, "offset": N,
/// "size": N }`. `accountIndex` is the [`WriteRange::account_index`] the
/// runtime `WritePolicy` enforces; `account` resolves that index to the
/// instruction's account name when in range (empty string otherwise, e.g. a
/// hand-authored manifest whose ranges out-run its account list). Offsets and
/// sizes are the exact values the `strict_writes` macro compiled, so tooling
/// sees the same byte surface the runtime enforces.
fn write_write_ranges_json(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    indent: usize,
) -> fmt::Result {
    let ranges = ix.write_ranges;
    if ranges.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, r) in ranges.iter().enumerate() {
        let name = ix
            .accounts
            .get(r.account_index as usize)
            .map(|a| a.name)
            .unwrap_or("");
        write_indent(f, indent + 1)?;
        write!(f, "{{ \"account\": ")?;
        write_json_str(f, name)?;
        write!(
            f,
            ", \"accountIndex\": {}, \"offset\": {}, \"size\": {} }}",
            r.account_index, r.offset, r.size
        )?;
        if i + 1 < ranges.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

fn write_event_array(f: &mut fmt::Formatter<'_>, events: &[EventDescriptor]) -> fmt::Result {
    if events.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, e) in events.iter().enumerate() {
        write_indent(f, 2)?;
        writeln!(f, "{{")?;
        write_indent(f, 3)?;
        write!(f, "\"name\": ")?;
        write_json_str(f, e.name)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"tag\": {},", e.tag)?;
        write_indent(f, 3)?;
        write!(f, "\"fields\": ")?;
        write_fields_json(f, e.fields, 3)?;
        writeln!(f)?;
        write_indent(f, 2)?;
        write!(f, "}}")?;
        if i + 1 < events.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 1)?;
    write!(f, "]")
}

fn write_policy_array(f: &mut fmt::Formatter<'_>, policies: &[PolicyDescriptor]) -> fmt::Result {
    if policies.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, p) in policies.iter().enumerate() {
        write_indent(f, 2)?;
        writeln!(f, "{{")?;
        write_indent(f, 3)?;
        write!(f, "\"name\": ")?;
        write_json_str(f, p.name)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"capabilities\": ")?;
        write_str_array(f, p.capabilities, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"requirements\": ")?;
        write_str_array(f, p.requirements, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"invariants\": ")?;
        write_str_array(f, p.invariants, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"receiptProfile\": ")?;
        write_json_str(f, p.receipt_profile)?;
        writeln!(f)?;
        write_indent(f, 2)?;
        write!(f, "}}")?;
        if i + 1 < policies.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 1)?;
    write!(f, "]")
}

fn write_layout_metadata_array(
    f: &mut fmt::Formatter<'_>,
    metadata: &[crate::LayoutMetadata],
) -> fmt::Result {
    if metadata.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (index, layout) in metadata.iter().enumerate() {
        write_indent(f, 2)?;
        writeln!(f, "{{")?;
        write_indent(f, 3)?;
        write!(f, "\"name\": ")?;
        write_json_str(f, layout.name)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"segmentRoles\": ")?;
        write_str_array(f, layout.segment_roles, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"appendSafe\": {},", layout.append_safe)?;
        write_indent(f, 3)?;
        writeln!(f, "\"migrationRequired\": {},", layout.migration_required)?;
        write_indent(f, 3)?;
        writeln!(f, "\"rebuildable\": {},", layout.rebuildable)?;
        write_indent(f, 3)?;
        write!(f, "\"policyPack\": ")?;
        write_json_str(f, layout.policy_pack)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"invariantPack\": ")?;
        write_str_array(f, layout.invariant_pack, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"receiptProfile\": ")?;
        write_json_str(f, layout.receipt_profile)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"phaseRequirements\": ")?;
        write_str_array(f, layout.phase_requirements, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"trustProfile\": ")?;
        write_json_str(f, layout.trust_profile)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"managerHints\": ")?;
        write_str_array(f, layout.manager_hints, 3)?;
        writeln!(f)?;
        write_indent(f, 2)?;
        write!(f, "}}")?;
        if index + 1 < metadata.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 1)?;
    write!(f, "]")
}

fn write_context_array(
    f: &mut fmt::Formatter<'_>,
    contexts: &[crate::accounts::ContextDescriptor],
) -> fmt::Result {
    if contexts.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (context_index, context) in contexts.iter().enumerate() {
        write_indent(f, 2)?;
        writeln!(f, "{{")?;
        write_indent(f, 3)?;
        write!(f, "\"name\": ")?;
        write_json_str(f, context.name)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"accounts\": ")?;
        write_context_accounts(f, context.accounts, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"instructions\": ")?;
        write_str_array(f, context.instructions, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"policies\": ")?;
        write_str_array(f, context.policies, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"receiptsExpected\": {},", context.receipts_expected)?;
        write_indent(f, 3)?;
        write!(f, "\"mutationClasses\": ")?;
        write_str_array(f, context.mutation_classes, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"strictWrites\": {},", context.strict_writes)?;
        if context.mutation_complete {
            write_indent(f, 3)?;
            writeln!(f, "\"mutationComplete\": true,")?;
            write_indent(f, 3)?;
            write!(f, "\"lamportAccounts\": [")?;
            for (index, account) in context.lamport_accounts.iter().enumerate() {
                if index > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{}", account)?;
            }
            writeln!(f, "],")?;
        }
        write_indent(f, 3)?;
        write!(f, "\"writeRanges\": ")?;
        write_context_write_ranges(f, context.write_ranges, context.accounts, 3)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        write!(f, "\"parametricWriteRanges\": ")?;
        write_parametric_write_ranges_json(f, context.parametric_write_ranges, 3)?;
        writeln!(f)?;
        write_indent(f, 2)?;
        write!(f, "}}")?;
        if context_index + 1 < contexts.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 1)?;
    write!(f, "]")
}

fn write_context_accounts(
    f: &mut fmt::Formatter<'_>,
    accounts: &[crate::accounts::ContextAccountDescriptor],
    indent: usize,
) -> fmt::Result {
    if accounts.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (index, account) in accounts.iter().enumerate() {
        write_indent(f, indent + 1)?;
        write!(f, "{{ \"name\": ")?;
        write_json_str(f, account.name)?;
        write!(f, ", \"kind\": ")?;
        write_json_str(f, account.kind)?;
        write!(
            f,
            ", \"writable\": {}, \"signer\": {}",
            account.writable, account.signer
        )?;
        if !account.layout_ref.is_empty() {
            write!(f, ", \"layoutRef\": ")?;
            write_json_str(f, account.layout_ref)?;
        }
        if !account.policy_ref.is_empty() {
            write!(f, ", \"policyRef\": ")?;
            write_json_str(f, account.policy_ref)?;
        }
        write!(f, ", \"seeds\": ")?;
        write_str_array(f, account.seeds, indent + 1)?;
        write!(f, ", \"optional\": {}, \"lifecycle\": ", account.optional)?;
        write_json_str(f, account.lifecycle.as_str())?;
        if !account.payer.is_empty() {
            write!(f, ", \"payer\": ")?;
            write_json_str(f, account.payer)?;
        }
        if account.init_space > 0 {
            write!(f, ", \"initSpace\": {}", account.init_space)?;
        }
        write!(f, ", \"hasOne\": ")?;
        write_str_array(f, account.has_one, indent + 1)?;
        if !account.expected_address.is_empty() {
            write!(f, ", \"expectedAddress\": ")?;
            write_json_str(f, account.expected_address)?;
        }
        if !account.expected_owner.is_empty() {
            write!(f, ", \"expectedOwner\": ")?;
            write_json_str(f, account.expected_owner)?;
        }
        write!(f, " }}")?;
        if index + 1 < accounts.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

fn write_context_write_ranges(
    f: &mut fmt::Formatter<'_>,
    ranges: &[crate::WriteRange],
    accounts: &[crate::accounts::ContextAccountDescriptor],
    indent: usize,
) -> fmt::Result {
    if ranges.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (index, range) in ranges.iter().enumerate() {
        let account = accounts
            .get(range.account_index as usize)
            .map(|account| account.name)
            .unwrap_or("");
        write_indent(f, indent + 1)?;
        write!(f, "{{ \"account\": ")?;
        write_json_str(f, account)?;
        write!(
            f,
            ", \"accountIndex\": {}, \"offset\": {}, \"size\": {} }}",
            range.account_index, range.offset, range.size
        )?;
        if index + 1 < ranges.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, indent)?;
    write!(f, "]")
}

fn write_compat_pair_array(f: &mut fmt::Formatter<'_>, pairs: &[CompatibilityPair]) -> fmt::Result {
    if pairs.is_empty() {
        return write!(f, "[]");
    }
    writeln!(f, "[")?;
    for (i, cp) in pairs.iter().enumerate() {
        write_indent(f, 2)?;
        writeln!(f, "{{")?;
        write_indent(f, 3)?;
        write!(f, "\"from\": ")?;
        write_json_str(f, cp.from_layout)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"fromVersion\": {},", cp.from_version)?;
        write_indent(f, 3)?;
        write!(f, "\"to\": ")?;
        write_json_str(f, cp.to_layout)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"toVersion\": {},", cp.to_version)?;
        write_indent(f, 3)?;
        let policy_name = match cp.policy {
            MigrationPolicy::NoOp => "noop",
            MigrationPolicy::AppendOnly => "append-only",
            MigrationPolicy::RequiresMigration => "requires-migration",
            MigrationPolicy::Incompatible => "incompatible",
        };
        write!(f, "\"policy\": ")?;
        write_json_str(f, policy_name)?;
        writeln!(f, ",")?;
        write_indent(f, 3)?;
        writeln!(f, "\"backwardReadable\": {}", cp.backward_readable)?;
        write_indent(f, 2)?;
        write!(f, "}}")?;
        if i + 1 < pairs.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 1)?;
    write!(f, "]")
}

/// Emit the fixed 72-byte receipt wire schema as a JSON object.
/// This describes the binary layout so tools can decode receipts
/// without linking the Hopper crate.
fn write_receipt_schema(f: &mut fmt::Formatter<'_>) -> fmt::Result {
    writeln!(f, "{{")?;
    write_indent(f, 2)?;
    writeln!(f, "\"size\": 72,")?;
    write_indent(f, 2)?;
    writeln!(f, "\"legacySize\": 64,")?;
    write_indent(f, 2)?;
    writeln!(f, "\"fields\": [")?;
    let fields: &[(&str, &str, u8, u8)] = &[
        ("layout_id", "bytes", 0, 8),
        ("changed_fields", "u64", 8, 8),
        ("changed_bytes", "u32", 16, 4),
        ("changed_regions", "u16", 20, 2),
        ("old_size", "u32", 22, 4),
        ("new_size", "u32", 26, 4),
        ("invariants_checked", "u16", 30, 2),
        ("flags", "u8", 32, 1),
        ("before_fingerprint", "bytes", 33, 8),
        ("after_fingerprint", "bytes", 41, 8),
        ("segment_changed_mask", "u16", 49, 2),
        ("policy_flags", "u32", 51, 4),
        ("journal_appends", "u16", 55, 2),
        ("cpi_count", "u8", 57, 1),
        ("phase", "u8", 58, 1),
        ("validation_bundle_id", "u16", 59, 2),
        ("compat_impact", "u8", 61, 1),
        ("migration_flags", "u8", 62, 1),
        ("failed_invariant_idx", "u8", 63, 1),
        ("failed_error_code", "u32", 64, 4),
        ("failure_stage", "u8", 68, 1),
        ("reserved", "bytes", 69, 3),
    ];
    for (i, (name, ty, offset, size)) in fields.iter().enumerate() {
        write_indent(f, 3)?;
        write!(f, "{{ \"name\": ")?;
        write_json_str(f, name)?;
        write!(f, ", \"type\": ")?;
        write_json_str(f, ty)?;
        write!(f, ", \"offset\": {}, \"size\": {} }}", offset, size)?;
        if i + 1 < fields.len() {
            writeln!(f, ",")?;
        } else {
            writeln!(f)?;
        }
    }
    write_indent(f, 2)?;
    writeln!(f, "]")?;
    write_indent(f, 1)?;
    write!(f, "}}")
}

// ---------------------------------------------------------------------------
// Projection wrappers: ProgramManifest → IDL JSON / Codama JSON
// ---------------------------------------------------------------------------

/// Projects a `ProgramManifest` to IDL-level JSON (public schema subset).
///
/// Strips internal policy logic, migration planner hints, trust internals,
/// and unsafe metadata. Retains: instructions (with args + accounts),
/// account layouts (with fields), events, and layout fingerprints.
pub struct IdlJsonFromManifest<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for IdlJsonFromManifest<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = self.0;
        writeln!(f, "{{")?;
        write!(f, "  \"name\": ")?;
        write_json_str(f, p.name)?;
        writeln!(f, ",")?;
        write!(f, "  \"version\": ")?;
        write_json_str(f, p.version)?;
        writeln!(f, ",")?;
        write!(f, "  \"description\": ")?;
        write_json_str(f, p.description)?;
        writeln!(f, ",")?;

        // Instructions (projected: drop capabilities, policy_pack, receipt_expected)
        write!(f, "  \"instructions\": ")?;
        if p.instructions.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, ix) in p.instructions.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, ix.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"tag\": {},", ix.tag)?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminatorBytes\": {:?},", ix.discriminator)?;
                write_indent(f, 3)?;
                write!(f, "\"args\": ")?;
                write_args_json(f, ix.args, 3)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                write!(f, "\"accounts\": ")?;
                write_account_entry_array(f, ix.accounts, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.instructions.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Accounts (full layout manifests)
        write!(f, "  \"accounts\": ")?;
        write_layout_array(f, p.layouts)?;
        writeln!(f, ",")?;

        // Events
        write!(f, "  \"events\": ")?;
        write_event_array(f, p.events)?;
        writeln!(f, ",")?;

        // Fingerprints (derived from layouts)
        write!(f, "  \"fingerprints\": ")?;
        if p.layouts.is_empty() {
            writeln!(f, "[]")?;
        } else {
            writeln!(f, "[")?;
            for (i, l) in p.layouts.iter().enumerate() {
                write_indent(f, 2)?;
                write!(f, "{{ \"layoutId\": ")?;
                write_hex_json(f, &l.layout_id)?;
                write!(f, ", \"name\": ")?;
                write_json_str(f, l.name)?;
                write!(f, " }}")?;
                if i + 1 < p.layouts.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ]")?;
        }

        write!(f, "}}")
    }
}

/// Projects a `ProgramManifest` to the interop subset: instructions
/// (name, discriminator, args, accounts), account types (name,
/// discriminator, size, fields) and events, under Hopper's own key names.
///
/// The Codama library does not read this. For a Codama IDL, the root node
/// its renderers generate clients from, use
/// [`CodamaIdl`](crate::codama_idl::CodamaIdl).
pub struct CodamaJsonFromManifest<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for CodamaJsonFromManifest<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = self.0;
        writeln!(f, "{{")?;
        write!(f, "  \"name\": ")?;
        write_json_str(f, p.name)?;
        writeln!(f, ",")?;
        write!(f, "  \"version\": ")?;
        write_json_str(f, p.version)?;
        writeln!(f, ",")?;

        // Preserve the legacy tag and include the complete dispatch prefix.
        write!(f, "  \"instructions\": ")?;
        if p.instructions.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, ix) in p.instructions.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, ix.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminator\": {},", ix.tag)?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminatorBytes\": {:?},", ix.discriminator)?;
                write_indent(f, 3)?;
                write!(f, "\"args\": ")?;
                write_args_json(f, ix.args, 3)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                write!(f, "\"accounts\": ")?;
                write_account_entry_array(f, ix.accounts, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.instructions.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Accounts (Codama: name, discriminator=disc, size, fields)
        write!(f, "  \"accounts\": ")?;
        if p.layouts.is_empty() {
            writeln!(f, "[],")?;
        } else {
            writeln!(f, "[")?;
            for (i, l) in p.layouts.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, l.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminator\": {},", l.disc)?;
                if l.named_by_fingerprint() {
                    // Layouts that declare seeds share the byte above. The
                    // prefix through the layout ID names the type.
                    write_indent(f, 3)?;
                    write!(f, "\"discriminatorPrefix\": [")?;
                    for (index, byte) in l.header_prefix()[..l.header_prefix_len()]
                        .iter()
                        .enumerate()
                    {
                        if index != 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{}", byte)?;
                    }
                    writeln!(f, "],")?;
                }
                write_indent(f, 3)?;
                writeln!(f, "\"size\": {},", l.total_size)?;
                write_indent(f, 3)?;
                write!(f, "\"fields\": ")?;
                write_fields_json(f, l.fields, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.layouts.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ],")?;
        }

        // Events (Codama: name, discriminator=tag, fields)
        write!(f, "  \"events\": ")?;
        if p.events.is_empty() {
            writeln!(f, "[]")?;
        } else {
            writeln!(f, "[")?;
            for (i, e) in p.events.iter().enumerate() {
                write_indent(f, 2)?;
                writeln!(f, "{{")?;
                write_indent(f, 3)?;
                write!(f, "\"name\": ")?;
                write_json_str(f, e.name)?;
                writeln!(f, ",")?;
                write_indent(f, 3)?;
                writeln!(f, "\"discriminator\": {},", e.tag)?;
                write_indent(f, 3)?;
                write!(f, "\"fields\": ")?;
                write_fields_json(f, e.fields, 3)?;
                writeln!(f)?;
                write_indent(f, 2)?;
                write!(f, "}}")?;
                if i + 1 < p.events.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            writeln!(f, "  ]")?;
        }

        write!(f, "}}")
    }
}

// ---------------------------------------------------------------------------
// DescriptorMetadata JSON -- fail-closed off-chain decode record
// ---------------------------------------------------------------------------

fn layout_kind_str(kind: LayoutKind) -> &'static str {
    match kind {
        LayoutKind::Compact => "compact",
        LayoutKind::Headered => "headered",
        LayoutKind::Bare => "bare",
    }
}

/// JSON wrapper for a single [`DescriptorMetadata`] record.
///
/// Emits exactly what a generated client embeds to fail closed before
/// zero-copy-decoding: identity (`name`/`disc`/`version`), shape
/// (`kind`/`bodyOffset`/`bodySize`/`fixedSize`/`minSize`/`hasDynamicTail`/
/// `deprecated`), the 8-byte `layoutId` and 16-byte `fingerprint` as hex, the
/// `loadedDataSizeRecommendation`, and the field wire `offsets`.
pub struct DescriptorMetadataJson<'a>(pub &'a DescriptorMetadata);

impl<'a> fmt::Display for DescriptorMetadataJson<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.0;
        let n = &m.node;
        writeln!(f, "{{")?;
        write!(f, "  \"name\": ")?;
        write_json_str(f, n.name)?;
        writeln!(f, ",")?;
        writeln!(f, "  \"disc\": {},", n.disc)?;
        writeln!(f, "  \"version\": {},", n.version)?;
        writeln!(f, "  \"kind\": \"{}\",", layout_kind_str(n.kind))?;
        if let Some(tag) = n.final_tag {
            writeln!(f, "  \"finalTag\": {tag},")?;
        }
        writeln!(f, "  \"bodyOffset\": {},", n.body_offset)?;
        writeln!(f, "  \"bodySize\": {},", n.body_size)?;
        writeln!(f, "  \"fixedSize\": {},", n.body_size)?;
        writeln!(f, "  \"minSize\": {},", n.min_size)?;
        writeln!(f, "  \"hasDynamicTail\": {},", n.has_dynamic_tail)?;
        writeln!(f, "  \"deprecated\": {},", n.deprecated)?;
        write!(f, "  \"layoutId\": ")?;
        write_hex_json(f, &n.layout_id)?;
        writeln!(f, ",")?;
        write!(f, "  \"fingerprint\": ")?;
        write_hex_json(f, &n.fingerprint.as_bytes())?;
        writeln!(f, ",")?;
        writeln!(
            f,
            "  \"loadedDataSizeRecommendation\": {},",
            m.loaded_data_size
        )?;
        write!(f, "  \"fields\": ")?;
        write_fields_json(f, m.fields, 1)?;
        writeln!(f)?;
        write!(f, "}}")
    }
}

/// JSON wrapper for a program's full descriptor-metadata set.
///
/// Emits an `accounts` array of [`DescriptorMetadataJson`] records plus two
/// transaction-builder budgets summed across the set: `minLoadedDataSize`
/// (the floor each layout's loader enforces) and `recommendedLoadedDataSize`
/// (the floor plus per-layout margins). Both are saturating; clamp to the
/// runtime maximum at the call site.
pub struct DescriptorMetadataSetJson<'a>(pub &'a [DescriptorMetadata]);

impl<'a> fmt::Display for DescriptorMetadataSetJson<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = self.0;
        let mut min_total: u64 = 0;
        let mut rec_total: u64 = 0;
        for m in set {
            min_total = min_total.saturating_add(m.node.min_size as u64);
            rec_total = rec_total.saturating_add(m.loaded_data_size);
        }
        writeln!(f, "{{")?;
        write!(f, "  \"accounts\": ")?;
        if set.is_empty() {
            write!(f, "[]")?;
        } else {
            writeln!(f, "[")?;
            for (i, m) in set.iter().enumerate() {
                write!(f, "{}", DescriptorMetadataJson(m))?;
                if i + 1 < set.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            write!(f, "  ]")?;
        }
        writeln!(f, ",")?;
        writeln!(f, "  \"minLoadedDataSize\": {},", min_total)?;
        writeln!(f, "  \"recommendedLoadedDataSize\": {}", rec_total)?;
        write!(f, "}}")
    }
}

/// Emit one descriptor's identity/shape node as a JSON object at `indent`.
fn write_group_member_json(
    f: &mut fmt::Formatter<'_>,
    member: &hopper_core::manifest::AccountDescriptor,
    indent: usize,
) -> fmt::Result {
    let n = member.idl_node();
    write_indent(f, indent)?;
    writeln!(f, "{{")?;
    write_indent(f, indent + 1)?;
    write!(f, "\"name\": ")?;
    write_json_str(f, n.name)?;
    writeln!(f, ",")?;
    write_indent(f, indent + 1)?;
    writeln!(f, "\"disc\": {},", n.disc)?;
    write_indent(f, indent + 1)?;
    writeln!(f, "\"version\": {},", n.version)?;
    write_indent(f, indent + 1)?;
    writeln!(f, "\"kind\": \"{}\",", layout_kind_str(n.kind))?;
    write_indent(f, indent + 1)?;
    writeln!(f, "\"minSize\": {},", n.min_size)?;
    write_indent(f, indent + 1)?;
    writeln!(f, "\"hasDynamicTail\": {},", n.has_dynamic_tail)?;
    write_indent(f, indent + 1)?;
    write!(f, "\"layoutId\": ")?;
    write_hex_json(f, &n.layout_id)?;
    writeln!(f, ",")?;
    write_indent(f, indent + 1)?;
    write!(f, "\"fingerprint\": ")?;
    write_hex_json(f, &n.fingerprint.as_bytes())?;
    writeln!(f)?;
    write_indent(f, indent)?;
    write!(f, "}}")
}

/// JSON wrapper for a [`DescriptorGroup`]: an ordered set of account
/// layouts validated as one unit.
///
/// Emits the group `name`, the composite `groupFingerprint` (hex) that a
/// client embeds to fail closed if the program advertises a different
/// composition, an ordered `members` array of per-layout identity nodes, and
/// the summed `minLoadedDataSize` / `recommendedLoadedDataSize` budgets for a
/// transaction that touches the whole group. The recommendation uses the same
/// default margins as [`DescriptorMetadata`].
pub struct DescriptorGroupJson<'a>(pub &'a DescriptorGroup<'a>);

impl<'a> fmt::Display for DescriptorGroupJson<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let g = self.0;
        writeln!(f, "{{")?;
        write!(f, "  \"name\": ")?;
        write_json_str(f, g.name)?;
        writeln!(f, ",")?;
        write!(f, "  \"groupFingerprint\": ")?;
        write_hex_json(f, &g.fingerprint().as_bytes())?;
        writeln!(f, ",")?;
        write!(f, "  \"members\": ")?;
        if g.members.is_empty() {
            write!(f, "[]")?;
        } else {
            writeln!(f, "[")?;
            for (i, member) in g.members.iter().enumerate() {
                write_group_member_json(f, member, 2)?;
                if i + 1 < g.members.len() {
                    writeln!(f, ",")?;
                } else {
                    writeln!(f)?;
                }
            }
            write!(f, "  ]")?;
        }
        writeln!(f, ",")?;
        writeln!(f, "  \"minLoadedDataSize\": {},", g.min_loaded_data_size())?;
        writeln!(
            f,
            "  \"recommendedLoadedDataSize\": {}",
            g.recommend_loaded_data_limit(
                DescriptorMetadata::DEFAULT_TAIL_HEADROOM,
                DescriptorMetadata::DEFAULT_MARGIN
            )
        )?;
        write!(f, "}}")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    extern crate alloc;
    use alloc::format;

    use super::*;
    use crate::{
        AccountDescriptor, CodamaAccount, CodamaInstruction, CodamaProjection, FieldIntent,
        ProgramIdl, ProgramManifest,
    };

    #[test]
    fn codama_json_empty() {
        let c = CodamaProjection::empty();
        let json = format!("{}", CodamaJson(&c));
        assert!(json.contains("\"name\": \"\""));
        assert!(json.contains("\"instructions\": []"));
        assert!(json.contains("\"accounts\": []"));
        assert!(json.contains("\"events\": []"));
    }

    #[test]
    fn idl_json_empty() {
        let idl = ProgramIdl::empty();
        let json = format!("{}", IdlJson(&idl));
        assert!(json.contains("\"name\": \"\""));
        assert!(json.contains("\"instructions\": []"));
        assert!(json.contains("\"accounts\": []"));
        assert!(json.contains("\"events\": []"));
        assert!(json.contains("\"fingerprints\": []"));
    }

    #[test]
    fn manifest_json_empty() {
        let m = ProgramManifest::empty();
        let json = format!("{}", ManifestJson(&m));
        assert!(json.contains("\"name\": \"\""));
        assert!(json.contains("\"layouts\": []"));
        assert!(json.contains("\"instructions\": []"));
        assert!(json.contains("\"events\": []"));
        assert!(json.contains("\"policies\": []"));
    }

    #[test]
    fn codama_json_with_instruction() {
        static ARGS: &[ArgDescriptor] = &[ArgDescriptor {
            name: "amount",
            canonical_type: "WireU64",
            size: 8,
            encoding: crate::ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        }];
        static ACCOUNTS: &[IdlAccountEntry] = &[IdlAccountEntry {
            name: "vault",
            writable: true,
            signer: false,
            layout_ref: "VaultState",
            pda_seeds: &[],
        }];
        static IX: &[CodamaInstruction] = &[CodamaInstruction {
            name: "deposit",
            discriminator: 1,
            args: ARGS,
            accounts: ACCOUNTS,
        }];
        let c = CodamaProjection {
            name: "test_program",
            version: "0.1.0",
            instructions: IX,
            accounts: &[],
            events: &[],
        };
        let json = format!("{}", CodamaJson(&c));
        assert!(json.contains("\"test_program\""));
        assert!(json.contains("\"deposit\""));
        assert!(json.contains("\"discriminator\": 1"));
        assert!(json.contains("\"amount\""));
        assert!(json.contains("\"vault\""));
        assert!(json.contains("\"writable\": true"));
        assert!(json.contains("\"layoutRef\": \"VaultState\""));
    }

    #[test]
    fn codama_json_with_account() {
        static FIELDS: &[FieldDescriptor] = &[FieldDescriptor {
            name: "balance",
            canonical_type: "WireU64",
            size: 8,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        }];
        static ACCTS: &[CodamaAccount] = &[CodamaAccount {
            name: "VaultState",
            discriminator: 1,
            size: 24,
            fields: FIELDS,
        }];
        let c = CodamaProjection {
            name: "test",
            version: "0.1.0",
            instructions: &[],
            accounts: ACCTS,
            events: &[],
        };
        let json = format!("{}", CodamaJson(&c));
        assert!(json.contains("\"VaultState\""));
        assert!(json.contains("\"discriminator\": 1"));
        assert!(json.contains("\"size\": 24"));
        assert!(json.contains("\"balance\""));
    }

    #[test]
    fn manifest_json_with_policy() {
        static POLICIES: &[PolicyDescriptor] = &[PolicyDescriptor {
            name: "TREASURY_WRITE",
            capabilities: &["MutatesState", "MutatesTreasury"],
            requirements: &["SignerAuthority"],
            invariants: &[],
            receipt_profile: "full",
        }];
        let m = ProgramManifest {
            errors: &[],
            name: "test",
            version: "0.1.0",
            description: "A test program",
            layouts: &[],
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: POLICIES,
            compatibility_pairs: &[],
            tooling_hints: &["show_receipt"],
            contexts: &[],
            address_recipes: &[],
        };
        let json = format!("{}", ManifestJson(&m));
        assert!(json.contains("\"TREASURY_WRITE\""));
        assert!(json.contains("\"MutatesState\""));
        assert!(json.contains("\"SignerAuthority\""));
        assert!(json.contains("\"full\""));
        assert!(json.contains("\"show_receipt\""));
    }

    #[test]
    fn json_str_escapes_special_chars() {
        static FIELDS: &[FieldDescriptor] = &[];
        static ACCTS: &[CodamaAccount] = &[CodamaAccount {
            name: "has\"quotes",
            discriminator: 1,
            size: 16,
            fields: FIELDS,
        }];
        let c = CodamaProjection {
            name: "test\\prog",
            version: "1.0",
            instructions: &[],
            accounts: ACCTS,
            events: &[],
        };
        let json = format!("{}", CodamaJson(&c));
        assert!(json.contains("\"test\\\\prog\""));
        assert!(json.contains("\"has\\\"quotes\""));
    }

    #[test]
    fn idl_from_manifest_projection() {
        static FIELDS: &[FieldDescriptor] = &[FieldDescriptor {
            name: "balance",
            canonical_type: "WireU64",
            size: 8,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        }];
        static LAYOUTS: &[LayoutManifest] = &[LayoutManifest {
            name: "Vault",
            disc: 1,
            version: 1,
            layout_id: [1, 2, 3, 4, 5, 6, 7, 8],
            total_size: 24,
            has_dynamic_tail: false,
            field_count: 1,
            fields: FIELDS,
        }];
        static ARGS: &[ArgDescriptor] = &[ArgDescriptor {
            name: "amount",
            canonical_type: "WireU64",
            size: 8,
            encoding: crate::ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        }];
        static ACCTS: &[crate::AccountEntry] = &[crate::AccountEntry {
            name: "vault",
            writable: true,
            signer: false,
            layout_ref: "Vault",
            seeds: &[],
            address: None,
            variants: &[],
        }];
        static IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 1,
            discriminator: &[1],
            args: ARGS,
            accounts: ACCTS,
            remaining_accounts: None,
            capabilities: &["MutatesState"],
            policy_pack: "TREASURY_WRITE",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        let m = ProgramManifest {
            errors: &[],
            name: "vault_prog",
            version: "1.0.0",
            description: "A vault",
            layouts: LAYOUTS,
            layout_metadata: &[],
            instructions: IX,
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        let manifest_json = format!("{}", ManifestJson(&m));
        assert!(manifest_json.contains("\"hasDynamicTail\": false"));
        let json = format!("{}", IdlJsonFromManifest(&m));
        // IDL should have instruction name+tag+args+accounts but NOT capabilities/policyPack
        assert!(json.contains("\"deposit\""));
        assert!(json.contains("\"tag\": 1"));
        assert!(json.contains("\"amount\""));
        assert!(json.contains("\"vault\""));
        assert!(!json.contains("\"capabilities\""));
        assert!(!json.contains("\"policyPack\""));
        assert!(!json.contains("\"receiptExpected\""));
        // IDL should have fingerprints derived from layouts
        assert!(json.contains("\"fingerprints\""));
        assert!(json.contains("\"Vault\""));
    }

    #[test]
    fn codama_from_manifest_projection() {
        static ARGS: &[ArgDescriptor] = &[ArgDescriptor {
            name: "amount",
            canonical_type: "WireU64",
            size: 8,
            encoding: crate::ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        }];
        static ACCTS: &[crate::AccountEntry] = &[crate::AccountEntry {
            name: "vault",
            writable: true,
            signer: false,
            layout_ref: "Vault",
            seeds: &[],
            address: None,
            variants: &[],
        }];
        static IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 1,
            discriminator: &[1],
            args: ARGS,
            accounts: ACCTS,
            remaining_accounts: None,
            capabilities: &["MutatesState"],
            policy_pack: "TREASURY_WRITE",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        static FIELDS: &[FieldDescriptor] = &[FieldDescriptor {
            name: "balance",
            canonical_type: "WireU64",
            size: 8,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        }];
        static LAYOUTS: &[LayoutManifest] = &[LayoutManifest {
            name: "Vault",
            disc: 1,
            version: 1,
            layout_id: [1, 2, 3, 4, 5, 6, 7, 8],
            total_size: 24,
            has_dynamic_tail: false,
            field_count: 1,
            fields: FIELDS,
        }];
        let m = ProgramManifest {
            errors: &[],
            name: "vault_prog",
            version: "1.0.0",
            description: "A vault",
            layouts: LAYOUTS,
            layout_metadata: &[],
            instructions: IX,
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        let json = format!("{}", CodamaJsonFromManifest(&m));
        // Codama: discriminator instead of tag
        assert!(json.contains("\"discriminator\": 1"));
        assert!(json.contains("\"deposit\""));
        assert!(json.contains("\"Vault\""));
        assert!(json.contains("\"size\": 24"));
        // Should NOT contain internal fields
        assert!(!json.contains("\"capabilities\""));
        assert!(!json.contains("\"policyPack\""));
        assert!(!json.contains("\"receiptExpected\""));
        assert!(!json.contains("\"fingerprints\""));
        assert!(!json.contains("\"toolingHints\""));
    }

    // -- DescriptorMetadata JSON --

    const VAULT_FIELDS: &[FieldDescriptor] = &[
        FieldDescriptor {
            name: "authority",
            canonical_type: "[u8;32]",
            size: 32,
            offset: 1,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "balance",
            canonical_type: "WireU64",
            size: 8,
            offset: 33,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
    ];

    fn vault_descriptor() -> AccountDescriptor {
        AccountDescriptor::compact("Vault", 1, 1, 40, [0xAB; 8])
    }

    #[test]
    fn descriptor_metadata_json_carries_fail_closed_fields() {
        let d = vault_descriptor();
        let meta = DescriptorMetadata::from_descriptor(&d, VAULT_FIELDS);
        let json = format!("{}", DescriptorMetadataJson(&meta));

        assert!(json.contains("\"name\": \"Vault\""));
        assert!(json.contains("\"disc\": 1"));
        assert!(json.contains("\"version\": 1"));
        assert!(json.contains("\"kind\": \"compact\""));
        assert!(json.contains("\"bodyOffset\": 1"));
        assert!(json.contains("\"bodySize\": 40"));
        assert!(json.contains("\"fixedSize\": 40"));
        // compact: min_size = 1 + body_size.
        assert!(json.contains("\"minSize\": 41"));
        assert!(json.contains("\"hasDynamicTail\": false"));
        assert!(json.contains("\"deprecated\": false"));
        assert!(json.contains("\"layoutId\": \"abababababababab\""));

        // Fingerprint hex matches the descriptor's own to_hex (32 ASCII chars).
        let fp_hex = meta.fingerprint_hex();
        let fp_str = core::str::from_utf8(&fp_hex).unwrap();
        assert!(json.contains(fp_str));
        assert_eq!(fp_hex.len(), 32);

        // Default recommendation: min_size + flat margin (no tail headroom).
        assert!(json.contains("\"loadedDataSizeRecommendation\": 297"));

        // Field offsets are present for client decode.
        assert!(json.contains("\"name\": \"authority\""));
        assert!(json.contains("\"offset\": 33"));
    }

    #[test]
    fn descriptor_metadata_json_headered_and_dynamic_tail() {
        // Headered layout with a dynamic tail: body offset is 16, kind is
        // "headered", and the growable flag pulls in tail headroom.
        let d = AccountDescriptor::headered("Order", 2, 3, 48, [0x11; 8]).with_dynamic_tail();
        let meta = DescriptorMetadata::from_descriptor(&d, &[]);
        let json = format!("{}", DescriptorMetadataJson(&meta));

        assert!(json.contains("\"kind\": \"headered\""));
        assert!(json.contains("\"bodyOffset\": 16"));
        assert!(json.contains("\"minSize\": 64"));
        assert!(json.contains("\"hasDynamicTail\": true"));
        // min_size 64 + tail_headroom 1024 + margin 256 = 1344.
        assert!(json.contains("\"loadedDataSizeRecommendation\": 1344"));
        assert!(json.contains("\"fields\": []"));
    }

    #[test]
    fn descriptor_metadata_set_json_sums_budgets() {
        let d = vault_descriptor();
        let meta = DescriptorMetadata::from_descriptor(&d, VAULT_FIELDS);
        let set = [meta, meta];
        let json = format!("{}", DescriptorMetadataSetJson(&set));

        assert!(json.contains("\"accounts\": ["));
        // Two 41-byte floors.
        assert!(json.contains("\"minLoadedDataSize\": 82"));
        // Two (41 + 256) recommendations.
        assert!(json.contains("\"recommendedLoadedDataSize\": 594"));
    }

    #[test]
    fn descriptor_metadata_set_json_empty() {
        let json = format!("{}", DescriptorMetadataSetJson(&[]));
        assert!(json.contains("\"accounts\": []"));
        assert!(json.contains("\"minLoadedDataSize\": 0"));
        assert!(json.contains("\"recommendedLoadedDataSize\": 0"));
    }

    // Publish strict_writes byte ranges.

    // A strict_writes `deposit`: vault (account 1) declares two exact field
    // ranges; config (account 2) is declared Sealevel-writable but has no
    // declared byte range, so it is provably read-only under the policy.
    static WR_ACCTS: &[crate::AccountEntry] = &[
        crate::AccountEntry {
            name: "authority",
            writable: false,
            signer: true,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
        crate::AccountEntry {
            name: "vault",
            writable: true,
            signer: false,
            layout_ref: "Vault",
            seeds: &[],
            address: None,
            variants: &[],
        },
        crate::AccountEntry {
            name: "config",
            writable: true,
            signer: false,
            layout_ref: "Config",
            seeds: &[],
            address: None,
            variants: &[],
        },
    ];
    // vault balance [16, 24) and nonce [24, 32), the same values the
    // strict_writes macro compiles into the enforced WritePolicy.
    static WR_RANGES: &[crate::WriteRange] = &[
        crate::WriteRange::new(1, 16, 8),
        crate::WriteRange::new(1, 24, 8),
    ];
    static WR_STRICT_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
        returns: None,
        name: "deposit",
        tag: 1,
        discriminator: &[1],
        args: &[],
        accounts: WR_ACCTS,
        remaining_accounts: None,
        capabilities: &["MutatesState"],
        policy_pack: "VAULT_WRITE",
        receipt_expected: true,
        strict_writes: true,
        write_ranges: WR_RANGES,
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
        cu_estimate: 0,
    }];
    static WR_LOOSE_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
        returns: None,
        name: "deposit",
        tag: 1,
        discriminator: &[1],
        args: &[],
        accounts: WR_ACCTS,
        remaining_accounts: None,
        capabilities: &["MutatesState"],
        policy_pack: "VAULT_WRITE",
        receipt_expected: true,
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
        cu_estimate: 0,
    }];
    // A mutation-complete deposit declares both dimensions.
    // vault (1) carries data ranges; authority (0) is a declared lamport
    // debit target (e.g. a fee payer); config (2) is declared writable
    // but appears in neither dimension, so it is provably untouched.
    static WR_COMPLETE_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
        returns: None,
        name: "deposit",
        tag: 1,
        discriminator: &[1],
        args: &[],
        accounts: WR_ACCTS,
        remaining_accounts: None,
        capabilities: &["MutatesState"],
        policy_pack: "VAULT_WRITE",
        receipt_expected: true,
        strict_writes: true,
        write_ranges: WR_RANGES,
        parametric_write_ranges: &[],
        mutation_complete: true,
        lamport_accounts: &[0],
        cu_estimate: 0,
    }];

    fn wr_manifest(instructions: &'static [InstructionDescriptor]) -> ProgramManifest {
        ProgramManifest {
            errors: &[],
            name: "vault_prog",
            version: "1.0.0",
            description: "A vault",
            layouts: &[],
            layout_metadata: &[],
            instructions,
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    #[test]
    fn manifest_emits_strict_write_ranges_byte_matching_source() {
        let m = wr_manifest(WR_STRICT_IX);
        let json = format!("{}", ManifestJson(&m));

        // The instruction is flagged strict and carries the exact byte ranges.
        assert!(json.contains("\"strictWrites\": true"));
        // vault's two declared ranges, byte-identical to WR_RANGES.
        assert!(json
            .contains("\"account\": \"vault\", \"accountIndex\": 1, \"offset\": 16, \"size\": 8"));
        assert!(json
            .contains("\"account\": \"vault\", \"accountIndex\": 1, \"offset\": 24, \"size\": 8"));
        // config (account 2) declares no range, so it must NOT appear.
        assert!(!json.contains("\"account\": \"config\""));
    }

    #[test]
    fn manifest_non_strict_instruction_emits_empty_write_ranges() {
        let m = wr_manifest(WR_LOOSE_IX);
        let json = format!("{}", ManifestJson(&m));
        assert!(json.contains("\"strictWrites\": false"));
        assert!(json.contains("\"writeRanges\": []"));
    }

    // Publish measured per-instruction CU estimates.

    #[test]
    fn manifest_emits_cu_estimate_when_published() {
        // An author-supplied measured bound is emitted verbatim as cuEstimate.
        static CU_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 1,
            discriminator: &[1],
            args: &[],
            accounts: WR_ACCTS,
            remaining_accounts: None,
            capabilities: &["MutatesState"],
            policy_pack: "VAULT_WRITE",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 4_800,
        }];
        let m = wr_manifest(CU_IX);
        let json = format!("{}", ManifestJson(&m));
        assert!(json.contains("\"cuEstimate\": 4800"));
    }

    #[test]
    fn manifest_emits_account_groups_for_the_instruction_that_takes_them() {
        static HAND: &[crate::GroupAccountDescriptor] = &[
            crate::GroupAccountDescriptor {
                name: "sheet",
                writable: true,
                signer: false,
                variants: &[],
                address: None,
            },
            crate::GroupAccountDescriptor {
                name: "foreman",
                writable: false,
                signer: true,
                variants: &[],
                address: None,
            },
        ];
        static GROUPS: &[crate::AccountGroupDescriptor] = &[
            crate::AccountGroupDescriptor {
                name: "pair",
                group: "Hand",
                accounts: HAND,
                min: 2,
                max: 2,
            },
            crate::AccountGroupDescriptor {
                name: "crew",
                group: "Hand",
                accounts: HAND,
                min: 0,
                max: 4,
            },
        ];
        static GROUPED_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "pay_crew",
            tag: 1,
            discriminator: &[1],
            args: &[],
            accounts: WR_ACCTS,
            remaining_accounts: Some(crate::RemainingAccountsDescriptor {
                max: 12,
                groups: GROUPS,
            }),
            capabilities: &[],
            policy_pack: "",
            receipt_expected: false,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        let json = format!("{}", ManifestJson(&wr_manifest(GROUPED_IX)));
        let hand =
            "\"accounts\": [{ \"name\": \"sheet\", \"writable\": true, \"signer\": false }, \
                    { \"name\": \"foreman\", \"writable\": false, \"signer\": true }] }";
        let expected = format!(
            "      \"remainingAccountsMax\": 12,\n      \"accountGroups\": [\n        \
             {{ \"name\": \"pair\", \"group\": \"Hand\", \"min\": 2, \"max\": 2, {hand},\n        \
             {{ \"name\": \"crew\", \"group\": \"Hand\", \"min\": 0, \"max\": 4, {hand}\n      ],\n"
        );
        assert!(json.contains(&expected), "{json}");

        // Every other instruction's row is what it was.
        let plain = format!("{}", ManifestJson(&wr_manifest(WR_LOOSE_IX)));
        assert!(!plain.contains("accountGroups"));
    }

    #[test]
    fn manifest_omits_cu_estimate_when_unknown() {
        // cu_estimate == 0 means "unmeasured", not "free": the key must be
        // absent so no client budgets a transaction from a fabricated zero.
        let m = wr_manifest(WR_LOOSE_IX);
        let json = format!("{}", ManifestJson(&m));
        assert!(!json.contains("cuEstimate"));
    }

    #[test]
    fn cu_budget_with_margin_pads_and_clamps() {
        // Unknown estimate publishes no budget at all.
        assert_eq!(WR_LOOSE_IX[0].cu_budget_with_margin(), None);
        // A published estimate gains a 10% margin (never shrinks)...
        let ix = InstructionDescriptor {
            returns: None,
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 10_000,
            ..WR_LOOSE_IX[0]
        };
        assert_eq!(ix.cu_budget_with_margin(), Some(11_000));
        // ...and clamps to the runtime's 1.4M CU transaction cap.
        let big = InstructionDescriptor {
            returns: None,
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 1_399_999,
            ..WR_LOOSE_IX[0]
        };
        assert_eq!(
            big.cu_budget_with_margin(),
            Some(crate::MAX_COMPUTE_UNIT_LIMIT)
        );
    }

    #[test]
    fn effective_writable_passes_through_unless_mutation_complete() {
        // Demotion based on data write-ranges alone is unsound (a WriteRange
        // is a data range; Sealevel writability also covers lamport-only
        // mutation like close/sweep recipients). A strict-but-incomplete
        // instruction therefore preserves the declared flag for every
        // account, and nothing ever promotes a read-only account.
        let ix = &WR_STRICT_IX[0];
        assert!(!ix.mutation_complete);
        assert!(!ix.effective_writable(0, false)); // read-only stays read-only
        assert!(ix.effective_writable(1, true)); // writable stays writable
        assert!(ix.effective_writable(2, true)); // NOT demoted (incomplete set)

        let loose = &WR_LOOSE_IX[0];
        assert!(loose.effective_writable(2, true));

        // account_has_declared_write still answers the raw range query for
        // schedulers/indexers independent of demotion.
        assert!(ix.account_has_declared_write(1));
        assert!(!ix.account_has_declared_write(2));
    }

    #[test]
    fn effective_writable_demotes_exactly_the_untouched_account_when_complete() {
        // Under a mutation-complete set, an account in neither
        // dimension is provably untouched and is demoted; an account in
        // either dimension survives. Read-only accounts are never promoted.
        let ix = &WR_COMPLETE_IX[0];
        assert!(ix.mutation_complete);
        // authority (0): lamport permission only, stays writable.
        assert!(ix.effective_writable(0, true));
        assert!(!ix.effective_writable(0, false)); // never promoted
                                                   // vault (1): data ranges, stays writable.
        assert!(ix.effective_writable(1, true));
        // config (2): neither dimension, demoted.
        assert!(!ix.effective_writable(2, true));
        // Out-of-range indices cannot be declared: conservative passthrough.
        assert!(ix.effective_writable(300, true));
    }

    #[test]
    fn strict_with_empty_ranges_demotes_nothing_unless_complete() {
        // A strict_writes instruction whose ranges are empty and which is
        // NOT mutation-complete means "data dimension only, nothing
        // written through Context"; but its lamport behavior is
        // undeclared, so demoting would be unsound. Every declared-writable
        // account must survive unchanged.
        static UNPOP_IX: &[InstructionDescriptor] = &[InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 1,
            discriminator: &[1],
            args: &[],
            accounts: WR_ACCTS,
            remaining_accounts: None,
            capabilities: &["MutatesState"],
            policy_pack: "VAULT_WRITE",
            receipt_expected: true,
            strict_writes: true,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        let ix = &UNPOP_IX[0];
        assert!(ix.effective_writable(1, true));
        assert!(ix.effective_writable(2, true));
        // A declared read-only account still stays read-only (never promoted).
        assert!(!ix.effective_writable(0, false));
    }

    #[test]
    fn manifest_emits_mutation_complete_and_lamport_accounts_only_when_true() {
        let m = wr_manifest(WR_COMPLETE_IX);
        let json = format!("{}", ManifestJson(&m));
        assert!(json.contains("\"mutationComplete\": true"));
        assert!(json.contains("\"lamportAccounts\": [0]"));

        // Not mutation-complete: the key must be ABSENT (never `false`),
        // so absence and older manifests read identically.
        let strict = wr_manifest(WR_STRICT_IX);
        let json = format!("{}", ManifestJson(&strict));
        assert!(!json.contains("mutationComplete"));
        assert!(!json.contains("lamportAccounts"));

        let loose = wr_manifest(WR_LOOSE_IX);
        let json = format!("{}", ManifestJson(&loose));
        assert!(!json.contains("mutationComplete"));
    }

    #[test]
    fn decode_guard_fails_closed_on_mismatch() {
        let d = vault_descriptor();
        let same = d.fingerprint();
        assert!(crate::decode_allowed(&d.fingerprint(), &same));

        // A version bump changes the wire-identity fingerprint, so a client
        // embedding the old fingerprint must refuse to decode.
        let bumped = AccountDescriptor::compact("Vault", 1, 2, 40, [0xAB; 8]);
        assert!(!crate::decode_allowed(
            &d.fingerprint(),
            &bumped.fingerprint()
        ));
    }

    // -- DescriptorGroup JSON --

    #[test]
    fn descriptor_group_json_emits_members_and_budgets() {
        let v = AccountDescriptor::compact("Vault", 1, 1, 40, [0xAB; 8]); // min 41
        let log = AccountDescriptor::headered("Log", 2, 1, 48, [0x11; 8]).with_dynamic_tail(); // min 64
        let members = [v, log];
        let group = DescriptorGroup::new("Settle", &members);
        let json = format!("{}", DescriptorGroupJson(&group));

        assert!(json.contains("\"name\": \"Settle\""));
        // Composite fingerprint hex (32 ASCII chars) is present.
        let gfp = group.fingerprint().to_hex();
        let gfp_str = core::str::from_utf8(&gfp).unwrap();
        assert!(json.contains(gfp_str));
        // Both members appear in order with their identity nodes.
        assert!(json.contains("\"members\": ["));
        assert!(json.contains("\"name\": \"Vault\""));
        assert!(json.contains("\"name\": \"Log\""));
        assert!(json.contains("\"kind\": \"compact\""));
        assert!(json.contains("\"kind\": \"headered\""));
        assert!(json.contains("\"hasDynamicTail\": true"));
        // Budgets: 41 + 64 = 105 floor; + 1024 tail headroom + 256 margin = 1385.
        assert!(json.contains("\"minLoadedDataSize\": 105"));
        assert!(json.contains("\"recommendedLoadedDataSize\": 1385"));
    }

    #[test]
    fn descriptor_group_json_empty_members() {
        let group = DescriptorGroup::new("Empty", &[]);
        let json = format!("{}", DescriptorGroupJson(&group));
        assert!(json.contains("\"name\": \"Empty\""));
        assert!(json.contains("\"members\": []"));
        assert!(json.contains("\"minLoadedDataSize\": 0"));
        // No members, but the flat default margin still applies.
        assert!(json.contains("\"recommendedLoadedDataSize\": 256"));
    }
}
