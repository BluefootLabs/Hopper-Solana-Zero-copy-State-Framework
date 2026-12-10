use super::alloc::{format, string::String, vec::Vec};
use super::{pascal_case, write_byte_list};
use crate::clientgen::{group_asked_variants, group_keys_are_new, group_keys_name_parts, Rendered};
use crate::roll::{Owner, Roll};
use crate::{AccountGroupDescriptor, InstructionDescriptor, ProgramManifest};
use core::fmt;

pub(super) struct AccountTail {
    groups: Vec<(&'static AccountGroupDescriptor, String)>,
    remaining: Option<(u16, String)>,
}

fn group_type(
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    group: &AccountGroupDescriptor,
    names: &Roll,
) -> String {
    let (first, second) = group_keys_name_parts(prog, ix, group);
    names.name(
        Owner::group(first, second),
        format_args!("{}{}Keys", pascal_case(first), pascal_case(second)),
    )
}

impl AccountTail {
    pub(super) fn new(ix: &InstructionDescriptor) -> Self {
        let mut used: Vec<String> = ix.accounts.iter().map(|a| pascal_case(a.name)).collect();
        let mut field = |mut name: String| {
            while used.contains(&name) {
                name.push('_');
            }
            used.push(name.clone());
            name
        };
        let groups = ix
            .typed_groups()
            .iter()
            .map(|group| (group, field(pascal_case(group.name))))
            .collect();
        let remaining = ix
            .free_remaining()
            .map(|max| (max, field("RemainingAccounts".into())));
        Self { groups, remaining }
    }

    pub(super) fn write_types(
        &self,
        f: &mut fmt::Formatter<'_>,
        prog: &ProgramManifest,
        ix: &InstructionDescriptor,
        names: &Roll,
    ) -> fmt::Result {
        for (group, _) in &self.groups {
            if !group_keys_are_new(prog, ix, group) {
                continue;
            }
            writeln!(f, "type {} struct {{", group_type(prog, ix, group, names))?;
            for account in group.accounts {
                if group.fixed_address(account).is_none() {
                    writeln!(f, "\t{} Pubkey", pascal_case(account.name))?;
                }
                if !group_asked_variants(group, account).is_empty() {
                    writeln!(f, "\t{}As string", pascal_case(account.name))?;
                }
            }
            writeln!(f, "}}\n")?;
        }
        Ok(())
    }

    pub(super) fn write_fields(
        &self,
        f: &mut fmt::Formatter<'_>,
        prog: &ProgramManifest,
        ix: &InstructionDescriptor,
        names: &Roll,
    ) -> fmt::Result {
        for (group, field) in &self.groups {
            writeln!(f, "\t{field} []{}", group_type(prog, ix, group, names))?;
        }
        if let Some((_, field)) = &self.remaining {
            writeln!(f, "\t{field} []AccountMeta")?;
        }
        Ok(())
    }

    pub(super) fn write_count_checks(
        &self,
        f: &mut fmt::Formatter<'_>,
        ix: &InstructionDescriptor,
    ) -> fmt::Result {
        for (group, field) in &self.groups {
            let (min, max) = (group.min, group.max);
            let count = format!("len(accounts.{field})");
            let test = if min == max {
                format!("{count} != {min}")
            } else if min == 0 {
                format!("{count} > {max}")
            } else {
                format!("{count} < {min} || {count} > {max}")
            };
            writeln!(f, "\tif {test} {{ return Instruction{{}}, fmt.Errorf(\"{}.{} expects {min}..{max} groups, got %d\", {count}) }}", ix.name, group.name)?;
        }
        if let Some((max, field)) = &self.remaining {
            writeln!(f, "\tif len(accounts.{field}) > {max} {{ return Instruction{{}}, fmt.Errorf(\"{} accepts at most {max} remaining accounts, got %d\", len(accounts.{field})) }}", ix.name)?;
        }
        Ok(())
    }

    pub(super) fn write_metas(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (group, field) in &self.groups {
            writeln!(f, "\tfor _, group := range accounts.{field} {{")?;
            for account in group.accounts {
                let member = pascal_case(account.name);
                let key = match group.fixed_address(account) {
                    Some(bytes) => format!(
                        "Pubkey{{{}}}",
                        Rendered(|f: &mut fmt::Formatter<'_>| write_byte_list(f, &bytes))
                    ),
                    None => format!("group.{member}"),
                };
                let variants = group_asked_variants(group, account);
                let signer = if variants.is_empty() {
                    format!("{}", account.signer)
                } else {
                    super::write_variant_signer(f, "group", &member, variants, None)?;
                    format!("signs{member}")
                };
                writeln!(f, "\t\tmetas = append(metas, AccountMeta{{Pubkey: {key}, IsSigner: {signer}, IsWritable: {}}})", account.writable)?;
            }
            writeln!(f, "\t}}")?;
        }
        if let Some((_, field)) = &self.remaining {
            writeln!(f, "\tmetas = append(metas, accounts.{field}...)")?;
        }
        Ok(())
    }
}
