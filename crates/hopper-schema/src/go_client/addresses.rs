use super::alloc::{format, string::String, vec::Vec};
use super::{pascal_case, write_byte_list};
use crate::clientgen::{self, AddressOperand, IntegerSeed, Rendered};
use crate::placement::RecipeProgram;
use crate::roll::{Owner, Roll};
use crate::{InstructionDescriptor, ProgramManifest};
use core::fmt;

fn key_literal(bytes: &[u8]) -> String {
    format!(
        "Pubkey{{{}}}",
        Rendered(|f: &mut fmt::Formatter<'_>| write_byte_list(f, bytes))
    )
}

// Go's explicit builder accepts each wire slot as a Pubkey. An optional
// seed is the key in that slot, including the executing program for omission.
fn account_key(prog: &ProgramManifest, ix: &InstructionDescriptor, name: &str) -> String {
    if let Some(acc) = ix.accounts.iter().find(|acc| acc.name == name) {
        if !clientgen::account_is_optional(prog, ix, acc) {
            if let Some(key) = clientgen::account_fixed_address(acc) {
                return key_literal(&key.0);
            }
            if clientgen::account_is_program(prog, ix, acc) {
                return "programID".into();
            }
        }
    }
    format!("accounts.{}", pascal_case(name))
}

// Keep the public fields for callers that already fill every slot. The
// builder receives a copy, so resolving a zero key leaves the caller alone.
pub(super) fn write_fixed_keys(
    f: &mut fmt::Formatter<'_>,
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
) -> fmt::Result {
    for account in ix.accounts {
        if clientgen::account_is_optional(prog, ix, account) {
            continue;
        }
        let Some(key) = clientgen::account_fixed_address(account) else {
            continue;
        };
        let field = pascal_case(account.name);
        writeln!(f, "\t// {field} = {key}")?;
        writeln!(f, "\t{{")?;
        writeln!(f, "\t\twant := {}", key_literal(&key.0))?;
        writeln!(
            f,
            "\t\tif accounts.{field} != (Pubkey{{}}) && accounts.{field} != want {{"
        )?;
        writeln!(f, "\t\t\treturn Instruction{{}}, errors.New(\"hopper client: wrong address for {field}\")")?;
        writeln!(f, "\t\t}}")?;
        writeln!(f, "\t\taccounts.{field} = want\n\t}}")?;
    }
    Ok(())
}

fn write_integer(f: &mut fmt::Formatter<'_>, index: usize, int: &IntegerSeed<'_>) -> fmt::Result {
    let field = pascal_case(int.arg.name);
    let width = int.width;
    writeln!(f, "\tvar seed{index} [{width}]byte")?;
    if matches!(
        clientgen::canonical_wire_type(int.arg.value_type()),
        "u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "u64" | "i64"
    ) {
        if width == 1 {
            writeln!(f, "\tseed{index}[0] = byte(args.{field})")
        } else {
            let endian = if int.big_endian {
                "BigEndian"
            } else {
                "LittleEndian"
            };
            let bits = width * 8;
            writeln!(
                f,
                "\tbinary.{endian}.PutUint{bits}(seed{index}[:], uint{bits}(args.{field}))"
            )
        }
    } else if int.big_endian {
        writeln!(
            f,
            "\tfor i := range seed{index} {{ seed{index}[i] = args.{field}[{}-i] }}",
            width - 1
        )
    } else {
        writeln!(f, "\tcopy(seed{index}[:], args.{field}[:])")
    }
}

pub(super) fn write_finders(
    f: &mut fmt::Formatter<'_>,
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    names: &Roll,
    accounts_type: &str,
    args_type: Option<&str>,
) -> fmt::Result {
    let order = clientgen::find_order(prog, ix);
    if order.is_empty() {
        return Ok(());
    }
    let instruction = pascal_case(ix.name);
    let args_param = args_type
        .map(|ty| format!(", args {ty}"))
        .unwrap_or_default();
    let args_call = if args_type.is_some() { ", args" } else { "" };
    let mut required = Vec::new();
    for at in order {
        let account = &ix.accounts[at];
        let field = pascal_case(account.name);
        let finder = names.name(
            Owner::account(ix.name, account.name),
            format_args!("Find{instruction}{field}Address"),
        );
        let recipe = clientgen::account_recipe(prog, ix, account);
        let operands = clientgen::address_operands(ix, account, recipe).ok_or(fmt::Error)?;
        writeln!(f, "func {finder}(programID Pubkey, accounts {accounts_type}{args_param}) (Pubkey, byte, error) {{")?;
        let mut seeds = String::new();
        for (i, operand) in operands.into_iter().enumerate() {
            match operand {
                AddressOperand::Bytes(bytes) => {
                    seeds.push_str(&format!(
                        ", []byte{{{}}}",
                        Rendered(|f: &mut fmt::Formatter<'_>| write_byte_list(f, &bytes))
                    ));
                }
                AddressOperand::Account(name) => {
                    writeln!(f, "\tseed{i} := {}", account_key(prog, ix, name))?;
                    seeds.push_str(&format!(", seed{i}[:]"));
                }
                AddressOperand::Integer(int) => {
                    write_integer(f, i, &int)?;
                    seeds.push_str(&format!(", seed{i}[:]"));
                }
            }
        }
        let under = match recipe
            .map(|r| r.program)
            .unwrap_or(RecipeProgram::Executing)
        {
            RecipeProgram::Executing => "programID".into(),
            RecipeProgram::Address(address) => key_literal(&address),
            RecipeProgram::Account(name) => account_key(prog, ix, name),
        };
        writeln!(f, "\treturn findProgramAddress({under}{seeds})\n}}\n")?;
        if !clientgen::account_is_optional(prog, ix, account) {
            required.push((field, finder));
        }
    }
    let resolver = names.name(
        Owner::instruction(ix.name),
        format_args!("Resolve{instruction}Accounts"),
    );
    writeln!(f, "func {resolver}(programID Pubkey, accounts {accounts_type}{args_param}) ({accounts_type}, error) {{")?;
    let bumps_type = if required.is_empty() {
        None
    } else {
        let with_bumps = names.name(
            Owner::instruction(ix.name),
            format_args!("Resolve{instruction}AccountsWithBumps"),
        );
        let bumps = names.name(
            Owner::instruction(ix.name),
            format_args!("{instruction}Bumps"),
        );
        writeln!(f, "\taccounts, _, err := {with_bumps}(programID, accounts{args_call})\n\treturn accounts, err\n}}\n")?;
        writeln!(f, "type {bumps} struct {{")?;
        for (field, _) in &required {
            writeln!(f, "\t{field} byte")?;
        }
        writeln!(f, "}}\n")?;
        writeln!(
            f,
            "// {with_bumps} returns required PDA addresses and their canonical bumps in one pass."
        )?;
        writeln!(f, "func {with_bumps}(programID Pubkey, accounts {accounts_type}{args_param}) ({accounts_type}, {bumps}, error) {{")?;
        Some(bumps)
    };
    for account in ix.accounts.iter().filter(|acc| {
        !clientgen::account_is_optional(prog, ix, acc)
            && clientgen::account_fixed(prog, ix, acc).is_some()
    }) {
        writeln!(
            f,
            "\taccounts.{} = {}",
            pascal_case(account.name),
            account_key(prog, ix, account.name)
        )?;
    }
    if let Some(bumps) = bumps_type {
        writeln!(f, "\tvar bumps {bumps}\n\tvar err error")?;
        for (field, finder) in required {
            writeln!(
                f,
                "\taccounts.{field}, bumps.{field}, err = {finder}(programID, accounts{args_call})"
            )?;
            writeln!(
                f,
                "\tif err != nil {{ return {accounts_type}{{}}, {bumps}{{}}, err }}"
            )?;
        }
        writeln!(f, "\treturn accounts, bumps, nil\n}}\n")?;
    } else {
        writeln!(f, "\treturn accounts, nil\n}}\n")?;
    }
    let builder = names.name(
        Owner::instruction(ix.name),
        format_args!("Build{instruction}Instruction"),
    );
    let resolved = names.name(
        Owner::instruction(ix.name),
        format_args!("BuildResolved{instruction}Instruction"),
    );
    writeln!(f, "func {resolved}(programID Pubkey, accounts {accounts_type}{args_param}) (Instruction, error) {{")?;
    writeln!(
        f,
        "\taccounts, err := {resolver}(programID, accounts{args_call})"
    )?;
    writeln!(f, "\tif err != nil {{ return Instruction{{}}, err }}")?;
    writeln!(
        f,
        "\treturn {builder}(programID, accounts{args_call})\n}}\n"
    )
}
