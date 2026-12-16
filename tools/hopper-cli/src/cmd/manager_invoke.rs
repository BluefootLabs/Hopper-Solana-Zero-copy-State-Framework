//! `hopper manager invoke` and `hopper manager crank` subcommands.
//!
//! Both read a program's manifest, from a file or from the
//! application-provisioned legacy manifest PDA, and build instructions
//! from its rows.
//!
//! - `invoke` builds one instruction and sends it. The row gives the
//!   whole discriminator, how each argument is encoded, the order and
//!   flags of the accounts, the seeds of the accounts that can be
//!   derived, the account groups and how many remaining accounts the
//!   handler takes. The row's context says which accounts a call can
//!   leave out. A flag the row has no place for is refused before a
//!   transaction exists. `--print` stops once the instruction is built:
//!   no RPC call and no keypair.
//!
//! - `crank` lists the instructions whose `capabilities` contain
//!   `"Crank"` and runs them in a polling loop. That marker is the
//!   extension point; an indexer that wants to show which cranks a
//!   program has filters on the same string.
//!
//! `hopper manager invoke ...` and `hopper manager crank ...` route
//! through this file from `main.rs`.
//!
//! ## Out of scope
//!
//! - Versioned transactions and lookup tables. `invoke` sends a legacy
//!   transaction and refuses one that does not fit.
//! - Crank leader election. Running the loop from two machines against
//!   the same program is the user's call; there is no locking.

use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::{Duration, Instant};

use hopper_schema::{
    classify_seed, seed_hex_bytes, seed_is_big_endian, AccountEntry, ArgDescriptor, ArgEncoding,
    InstructionDescriptor, ProgramManifest, Scalar, SeedPart,
};
use solana_keypair::{read_keypair_file, Keypair};
use solana_signer::Signer;

pub fn cmd_manager_invoke(args: &[String]) {
    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        print_invoke_usage();
        return;
    }
    let opts = parse_invoke_args(args).unwrap_or_else(|e| {
        eprintln!("hopper manager invoke: {e}");
        process::exit(1);
    });
    if let Err(e) = run_invoke(&opts) {
        eprintln!("hopper manager invoke failed: {e}");
        process::exit(1);
    }
}

pub fn cmd_manager_crank(args: &[String]) {
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h") {
        print_crank_usage();
        return;
    }
    match args[0].as_str() {
        "list" => cmd_crank_list(&args[1..]),
        "run" => cmd_crank_run(&args[1..]),
        other => {
            eprintln!("unknown crank subcommand: {other}");
            print_crank_usage();
            process::exit(1);
        }
    }
}

// ----------------------------------------------------------------------------
// invoke: the command line
// ----------------------------------------------------------------------------

#[derive(Default)]
struct InvokeOpts {
    program_id: String,
    instruction: String,
    accounts: Vec<(String, String)>,
    groups: Vec<(String, String)>,
    remaining: Vec<String>,
    args_raw: Vec<(String, String)>,
    signers: Vec<PathBuf>,
    rpc: Option<String>,
    dry_run: bool,
    print: bool,
    priority_fee_micro_lamports: Option<u64>,
    manifest_path: Option<PathBuf>,
}

/// The value after the flag at `*i`.
fn flag_value<'a>(argv: &'a [String], i: &mut usize, needs: &str) -> Result<&'a str, String> {
    *i += 1;
    argv.get(*i)
        .map(String::as_str)
        .ok_or_else(|| needs.to_string())
}

/// `name=value`, split at the first `=`.
fn named(text: &str, expects: &str) -> Result<(String, String), String> {
    let (name, value) = text.split_once('=').ok_or_else(|| expects.to_string())?;
    Ok((name.to_string(), value.to_string()))
}

fn parse_invoke_args(argv: &[String]) -> Result<InvokeOpts, String> {
    let mut opts = InvokeOpts::default();
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--account" => {
                let v = flag_value(argv, &mut i, "`--account` requires `name=address`")?;
                opts.accounts
                    .push(named(v, "`--account` expects name=address")?);
            }
            "--group" => {
                let v = flag_value(argv, &mut i, "`--group` requires `field=name:address,..`")?;
                opts.groups
                    .push(named(v, "`--group` expects field=name:address,..")?);
            }
            "--remaining" => {
                let v = flag_value(argv, &mut i, "`--remaining` requires an address")?;
                opts.remaining.push(v.to_string());
            }
            "--arg" => {
                let v = flag_value(argv, &mut i, "`--arg` requires `name=value`")?;
                opts.args_raw.push(named(v, "`--arg` expects name=value")?);
            }
            "--signer" => {
                let v = flag_value(argv, &mut i, "`--signer` requires a path")?;
                opts.signers.push(PathBuf::from(v));
            }
            "--rpc" => {
                let v = flag_value(argv, &mut i, "`--rpc` requires a URL")?;
                opts.rpc = Some(v.to_string());
            }
            "--print" => opts.print = true,
            "--dry-run" | "--simulate" => opts.dry_run = true,
            "--manifest" => {
                let v = flag_value(argv, &mut i, "`--manifest` requires a path")?;
                opts.manifest_path = Some(PathBuf::from(v));
            }
            "--priority-fee" => {
                let v = flag_value(
                    argv,
                    &mut i,
                    "`--priority-fee` requires a u64 micro-lamport value",
                )?;
                opts.priority_fee_micro_lamports = Some(
                    v.parse()
                        .map_err(|e| format!("`--priority-fee` parse: {e}"))?,
                );
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown flag: {other}"));
            }
            _ => positional.push(argv[i].clone()),
        }
        i += 1;
    }
    if positional.len() < 2 {
        return Err("expected `<program-id> <instruction-name>` positional arguments".into());
    }
    opts.program_id = positional.remove(0);
    opts.instruction = positional.remove(0);
    Ok(opts)
}

/// `address`, `address:w`, `address:s` or `address:ws`: one remaining
/// account, whether it is passed writable and whether it signs.
fn remaining_flags(text: &str) -> (&str, bool, bool) {
    if let Some((address, flags)) = text.rsplit_once(':') {
        if !flags.is_empty() && flags.chars().all(|flag| matches!(flag, 'w' | 's')) {
            return (address, flags.contains('w'), flags.contains('s'));
        }
    }
    (text, false, false)
}

// ----------------------------------------------------------------------------
// invoke: one call, built from the manifest row
// ----------------------------------------------------------------------------

/// An address from the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GivenKey {
    key: [u8; 32],
    /// It was given as a keypair file, so it signs.
    signs: bool,
}

/// One remaining account, with the flags the caller gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RemainingKey {
    key: [u8; 32],
    writable: bool,
    signer: bool,
}

/// One group of an account-group field: its accounts by name.
type GroupEntry = Vec<(String, GivenKey)>;

/// What the flags of one `invoke` ask for, with every address read.
#[derive(Default)]
struct CallInput {
    accounts: Vec<(String, GivenKey)>,
    /// The accounts the caller leaves out by name: `--account name=none`.
    left_out: Vec<String>,
    /// Each group with the field it belongs to, in the order given.
    groups: Vec<(String, GroupEntry)>,
    remaining: Vec<RemainingKey>,
    args: Vec<(String, String)>,
}

/// One account of the built instruction.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CallMeta {
    /// Where it sits: `vault`, `titles[1].author`, `remaining[0]`.
    label: String,
    key: [u8; 32],
    writable: bool,
    signer: bool,
    origin: Origin,
}

/// Where an account's address came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    /// The caller passed it.
    Given,
    /// Seeds derive it: the row's, or the ones an address recipe of the
    /// manifest gives, under the program the recipe names.
    Seeds,
    /// The program takes one address there, and the manifest says which.
    Fixed,
    /// The call leaves it out, so it is the program's own address.
    LeftOut,
}

/// One instruction, ready to sign.
struct BuiltCall {
    data: Vec<u8>,
    metas: Vec<CallMeta>,
    /// Things the caller should see that do not stop the call.
    notes: Vec<String>,
}

/// The keypairs one call signs with. The first one pays the fee.
#[derive(Default)]
struct Signers {
    pairs: Vec<Keypair>,
}

impl Signers {
    /// Read a keypair file and hold it. A keypair already held is not
    /// held twice.
    fn add_file(&mut self, path: &Path) -> Result<[u8; 32], String> {
        let pair =
            read_keypair_file(path).map_err(|e| format!("read keypair {}: {e}", path.display()))?;
        let key = pair.pubkey().to_bytes();
        if !self.holds(&key) {
            self.pairs.push(pair);
        }
        Ok(key)
    }

    fn holds(&self, key: &[u8; 32]) -> bool {
        self.pairs
            .iter()
            .any(|pair| pair.pubkey().to_bytes() == *key)
    }

    /// Read an address: base58, or `@keypair.json` for the address of a
    /// keypair that signs the transaction.
    fn address(&mut self, text: &str, what: &str) -> Result<GivenKey, String> {
        if let Some(path) = text.strip_prefix('@') {
            let key = self.add_file(Path::new(path))?;
            return Ok(GivenKey { key, signs: true });
        }
        let key = crate::rpc::decode_pubkey(text)
            .map_err(|_| format!("{what}: `{text}` is not an address"))?;
        Ok(GivenKey { key, signs: false })
    }
}

/// Read every address the flags give. A keypair file among them is added
/// to `signers`.
fn read_call_input(opts: &InvokeOpts, signers: &mut Signers) -> Result<CallInput, String> {
    let mut input = CallInput {
        args: opts.args_raw.clone(),
        ..CallInput::default()
    };
    for (name, text) in &opts.accounts {
        // `none` is no address. It leaves an optional account out.
        if text == "none" {
            input.left_out.push(name.clone());
            continue;
        }
        let key = signers.address(text, &format!("--account {name}"))?;
        input.accounts.push((name.clone(), key));
    }
    for (field, text) in &opts.groups {
        let mut entry = GroupEntry::new();
        for part in text.split(',') {
            let (name, address) = part
                .split_once(':')
                .ok_or_else(|| format!("--group {field}: `{part}` is not name:address"))?;
            let name = name.trim();
            let key = signers.address(address.trim(), &format!("--group {field}, {name}"))?;
            entry.push((name.to_string(), key));
        }
        input.groups.push((field.clone(), entry));
    }
    for text in &opts.remaining {
        let (address, writable, signer) = remaining_flags(text);
        let given = signers.address(address, "--remaining")?;
        input.remaining.push(RemainingKey {
            key: given.key,
            writable,
            signer: signer || given.signs,
        });
    }
    Ok(input)
}

/// Build the instruction a manifest row describes from what the caller
/// gave: the discriminator and the arguments, then the row's own accounts,
/// its account groups and the remaining accounts, in the order the program
/// takes them.
fn build_call(
    program: &ProgramManifest,
    ix: &InstructionDescriptor,
    program_id: &[u8; 32],
    input: &CallInput,
) -> Result<BuiltCall, String> {
    let args = encode_args(ix, &input.args)?;
    let mut data = ix.discriminator_bytes().to_vec();
    for bytes in &args {
        data.extend_from_slice(bytes);
    }
    let mut notes = Vec::new();
    let optional = optional_accounts(program, ix);
    let mut metas = own_accounts(program, ix, program_id, &optional, input, &args, &mut notes)?;
    group_accounts(ix, &input.groups, &mut metas, &mut notes)?;
    remaining_accounts(ix, &input.remaining, &mut metas)?;
    Ok(BuiltCall { data, metas, notes })
}

// -- arguments ---------------------------------------------------------------

/// The bytes of every argument, in the row's order.
fn encode_args(
    ix: &InstructionDescriptor,
    given: &[(String, String)],
) -> Result<Vec<Vec<u8>>, String> {
    // A name the row does not have is a typo, and a typo must not send.
    for (index, (name, _)) in given.iter().enumerate() {
        if !ix.args.iter().any(|arg| arg.name == name) {
            let known: Vec<&str> = ix.args.iter().map(|arg| arg.name).collect();
            return Err(format!(
                "`{}` has no argument `{name}`. it takes: {}",
                ix.name,
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            ));
        }
        if given[..index].iter().any(|(earlier, _)| earlier == name) {
            return Err(format!("--arg {name} is given twice"));
        }
    }
    let mut out = Vec::with_capacity(ix.args.len());
    for arg in ix.args {
        let text = given
            .iter()
            .find(|(name, _)| name == arg.name)
            .map(|(_, text)| text.as_str());
        out.push(match text {
            Some(text) => encode_arg(arg, text).map_err(|e| format!("--arg {}: {e}", arg.name))?,
            None => absent_arg(arg)
                .ok_or_else(|| format!("missing --arg {} ({})", arg.name, arg.canonical_type))?,
        });
    }
    Ok(out)
}

/// The bytes of an argument the caller left out, when leaving it out says
/// something: an option that is not set, or a rest of the data that is
/// empty.
fn absent_arg(arg: &ArgDescriptor) -> Option<Vec<u8>> {
    match arg.encoding {
        ArgEncoding::Rest => Some(Vec::new()),
        ArgEncoding::Fixed if arg.size == 0 || arg.optional_value_type().is_some() => {
            Some(vec![0u8; usize::from(arg.size)])
        }
        _ => None,
    }
}

/// One argument's bytes from its text, read by what the row says it is.
fn encode_arg(arg: &ArgDescriptor, text: &str) -> Result<Vec<u8>, String> {
    match arg.encoding {
        ArgEncoding::Fixed => encode_fixed(arg, text),
        ArgEncoding::BoundedString { max_len } => {
            if text.len() > usize::from(max_len) {
                return Err(format!(
                    "{} bytes of text, and the program takes at most {max_len}",
                    text.len()
                ));
            }
            let mut out = (text.len() as u16).to_le_bytes().to_vec();
            out.extend_from_slice(text.as_bytes());
            Ok(out)
        }
        ArgEncoding::BoundedVec {
            max_len,
            element_size,
        } => {
            let element = arg
                .element_type()
                .and_then(Scalar::spelled)
                .filter(|scalar| scalar.size() == element_size);
            // The elements written as one run of bytes, which is how a
            // vector of bytes is usually at hand: `hex:0a0b0c`.
            let one_run = match element {
                Some(_) if !text.contains(',') => raw_bytes(text)?,
                _ => None,
            };
            if let Some(bytes) = one_run {
                let width = usize::from(element_size);
                if !bytes.len().is_multiple_of(width) {
                    return Err(format!(
                        "{} bytes do not divide into elements of {width}",
                        bytes.len()
                    ));
                }
                let count = bytes.len() / width;
                if count > usize::from(max_len) {
                    return Err(format!(
                        "{count} elements, and the program takes at most {max_len}"
                    ));
                }
                let mut out = (count as u16).to_le_bytes().to_vec();
                out.extend_from_slice(&bytes);
                return Ok(out);
            }
            let items: Vec<&str> = if text.trim().is_empty() {
                Vec::new()
            } else {
                text.split(',').map(str::trim).collect()
            };
            if items.len() > usize::from(max_len) {
                return Err(format!(
                    "{} elements, and the program takes at most {max_len}",
                    items.len()
                ));
            }
            let mut out = (items.len() as u16).to_le_bytes().to_vec();
            for item in items {
                let bytes = match element {
                    Some(scalar) => encode_value(item, usize::from(element_size), Some(scalar))?,
                    // An element the row gives only a ceiling for.
                    None => {
                        let bytes = raw_bytes(item)?.ok_or_else(|| {
                            format!("element `{item}`: give its bytes as hex:.. or base58:..")
                        })?;
                        if bytes.len() > usize::from(element_size) {
                            return Err(format!(
                                "element `{item}` is {} bytes, and one takes at most {element_size}",
                                bytes.len()
                            ));
                        }
                        bytes
                    }
                };
                out.extend_from_slice(&bytes);
            }
            Ok(out)
        }
        ArgEncoding::Rest => raw_bytes(text)?.ok_or_else(|| {
            "it is the rest of the data: give it as hex:.., base58:.., base64:.. or utf8:.."
                .to_string()
        }),
    }
}

/// A fixed argument: an option, a scalar, or bytes of the row's size.
fn encode_fixed(arg: &ArgDescriptor, text: &str) -> Result<Vec<u8>, String> {
    let size = usize::from(arg.size);
    if let Some(value_type) = arg.optional_value_type() {
        // An option keeps its size when it is not set.
        if text == "none" {
            return Ok(vec![0u8; size]);
        }
        let value =
            Scalar::spelled(value_type).filter(|scalar| usize::from(scalar.size()) + 1 == size);
        let mut out = vec![1u8];
        out.extend_from_slice(&encode_value(text, size - 1, value)?);
        return Ok(out);
    }
    if size == 0 && text.is_empty() {
        return Ok(Vec::new());
    }
    encode_value(text, size, arg.scalar())
}

/// A value of `size` bytes. `declared` is the scalar the row says it is.
fn encode_value(text: &str, size: usize, declared: Option<Scalar>) -> Result<Vec<u8>, String> {
    if let Some(bytes) = raw_bytes(text)? {
        if bytes.len() != size {
            return Err(format!(
                "`{text}` is {} bytes, and the value takes {size}",
                bytes.len()
            ));
        }
        return Ok(bytes);
    }
    if let Some((scalar, rest)) = typed_prefix(text) {
        if usize::from(scalar.size()) != size {
            return Err(format!(
                "`{text}` is a {}, and the value takes {size} bytes",
                scalar.name()
            ));
        }
        return scalar_bytes(scalar, rest);
    }
    match declared {
        Some(scalar) => scalar_bytes(scalar, text),
        // A type the row gives only a size for. It reads as an integer
        // when the size is one an integer has.
        None if matches!(size, 1 | 2 | 4 | 8 | 16) => {
            integer_bytes(text, size, text.starts_with('-')).map_err(|e| {
                format!("{e}. its {size} bytes can be given as hex:.., base58:.. or base64:..")
            })
        }
        None => Err(format!(
            "give its {size} bytes as hex:.., base58:.. or base64:.."
        )),
    }
}

/// Bytes written as bytes: `hex:`, `base58:`, `base64:` or `utf8:`.
/// `None` is a text with none of these in front.
fn raw_bytes(text: &str) -> Result<Option<Vec<u8>>, String> {
    if let Some(rest) = text.strip_prefix("hex:") {
        return decode_hex(rest.strip_prefix("0x").unwrap_or(rest)).map(Some);
    }
    if let Some(rest) = text.strip_prefix("base58:") {
        return bs58::decode(rest)
            .into_vec()
            .map(Some)
            .map_err(|e| format!("invalid base58: {e}"));
    }
    if let Some(rest) = text.strip_prefix("base64:") {
        use base64::Engine as _;
        return base64::engine::general_purpose::STANDARD
            .decode(rest)
            .map(Some)
            .map_err(|e| format!("invalid base64: {e}"));
    }
    if let Some(rest) = text.strip_prefix("utf8:") {
        return Ok(Some(rest.as_bytes().to_vec()));
    }
    Ok(None)
}

/// A value written with its type in front: `u64:5`, `i32:-1`, `bool:true`.
fn typed_prefix(text: &str) -> Option<(Scalar, &str)> {
    let (prefix, rest) = text.split_once(':')?;
    let scalar = Scalar::from_name(prefix)?;
    (scalar != Scalar::Address).then_some((scalar, rest))
}

/// A scalar's bytes on the wire.
fn scalar_bytes(scalar: Scalar, text: &str) -> Result<Vec<u8>, String> {
    match scalar {
        Scalar::Bool => match text {
            "true" => Ok(vec![1]),
            "false" => Ok(vec![0]),
            _ => Err(format!("`{text}` is not true or false")),
        },
        Scalar::Address => crate::rpc::decode_pubkey(text)
            .map(|key| key.to_vec())
            .map_err(|_| format!("`{text}` is not an address")),
        integer => integer_bytes(text, usize::from(integer.size()), integer.is_signed()),
    }
}

/// An integer's little-endian bytes. Decimal, or hexadecimal after `0x`,
/// with `_` allowed between digits. A value the width cannot hold is
/// refused: cutting it down would send a different number.
fn integer_bytes(text: &str, size: usize, signed: bool) -> Result<Vec<u8>, String> {
    let bits = (size * 8) as u32;
    let name = format!("{}{bits}", if signed { "i" } else { "u" });
    let digits: String = text.chars().filter(|c| *c != '_').collect();
    let (negative, magnitude) = match digits.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, digits.as_str()),
    };
    let magnitude = match magnitude.strip_prefix("0x") {
        Some(hex) => u128::from_str_radix(hex, 16),
        None => magnitude.parse::<u128>(),
    }
    .map_err(|_| format!("`{text}` is not an integer"))?;
    let too_wide = || format!("`{text}` does not fit in a {name}");
    let value = if signed {
        // Two's complement holds one more below zero than above.
        let limit = 1u128 << (bits - 1);
        if magnitude > limit || (!negative && magnitude == limit) {
            return Err(too_wide());
        }
        if negative {
            magnitude.wrapping_neg()
        } else {
            magnitude
        }
    } else {
        if (negative && magnitude != 0) || (bits < 128 && magnitude >> bits != 0) {
            return Err(too_wide());
        }
        magnitude
    };
    Ok(value.to_le_bytes()[..size].to_vec())
}

// -- accounts ----------------------------------------------------------------

/// What one seed of a manifest row is made of.
enum Seed {
    Bytes(Vec<u8>),
    /// The address of the row's account at this index.
    Account(usize),
    /// The integer argument at this index, and whether its big end comes
    /// first.
    Arg(usize, bool),
}

/// Read one seed of a row. These are the seeds a generated client derives
/// from. `None` is a seed whose bytes the manifest does not give.
fn read_seed(ix: &InstructionDescriptor, seed: &str) -> Option<Seed> {
    match classify_seed(seed) {
        // The text keeps an escape as it was written, so its bytes are
        // not the seed's.
        SeedPart::Literal(text) if !text.contains('\\') => {
            Some(Seed::Bytes(text.as_bytes().to_vec()))
        }
        SeedPart::Literal(_) | SeedPart::Unknown(_) => None,
        SeedPart::Bytes(digits) => Some(Seed::Bytes(seed_hex_bytes(digits).collect())),
        SeedPart::Account(name) => ix
            .accounts
            .iter()
            .position(|account| account.name == name)
            .map(Seed::Account),
        SeedPart::Arg(name) => {
            if ix.accounts.iter().any(|account| account.name == name) {
                return None;
            }
            let at = ix.args.iter().position(|arg| arg.name == name)?;
            ix.args[at].scalar().filter(|scalar| scalar.is_integer())?;
            Some(Seed::Arg(at, seed_is_big_endian(seed)))
        }
    }
}

/// The address an account's seeds derive, when every seed is one this
/// command reads and every account among them has its address.
fn derive_account(
    ix: &InstructionDescriptor,
    account: &AccountEntry,
    program_id: &[u8; 32],
    keys: &[Option<GivenKey>],
    args: &[Vec<u8>],
) -> Option<[u8; 32]> {
    if !account.is_pda() {
        return None;
    }
    let mut seeds: Vec<Vec<u8>> = Vec::with_capacity(account.seeds.len());
    for seed in account.seeds {
        seeds.push(match read_seed(ix, seed)? {
            Seed::Bytes(bytes) => bytes,
            Seed::Account(at) => (*keys.get(at)?)?.key.to_vec(),
            Seed::Arg(at, big_endian) => {
                let mut bytes = args.get(at)?.clone();
                if big_endian {
                    bytes.reverse();
                }
                bytes
            }
        });
    }
    let slices: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
    crate::rpc::find_program_address(&slices, program_id).map(|(address, _bump)| address)
}

/// The address an address recipe of the manifest finds for the account at
/// `index`: a wallet's token account, an address under another program.
/// `None` for an account no recipe places, or while an account the recipe
/// names has no address yet.
///
/// The manifest has the rule for which recipes are followed
/// ([`ProgramManifest::account_placement`]), the one the generated clients
/// keep to, so this command and a generated client ask for the same
/// accounts.
fn recipe_account(
    program: &ProgramManifest,
    ix: &InstructionDescriptor,
    index: usize,
    program_id: &[u8; 32],
    keys: &[Option<GivenKey>],
    args: &[Vec<u8>],
) -> Option<[u8; 32]> {
    if !placed_by_recipe(program, ix, index) {
        return None;
    }
    let known: Vec<Option<[u8; 32]>> = keys.iter().map(|key| key.map(|key| key.key)).collect();
    let arguments: Vec<&[u8]> = args.iter().map(Vec::as_slice).collect();
    program
        .derive_account(ix, index, program_id, &known, &arguments)
        .ok()
}

/// Whether the account at `index` is one the row leaves to the caller and
/// an address recipe of the manifest finds.
fn placed_by_recipe(program: &ProgramManifest, ix: &InstructionDescriptor, index: usize) -> bool {
    use hopper_schema::placement::AccountPlacement;
    ix.account_placement(index) != AccountPlacement::Derived
        && program.account_placement(ix, index) == AccountPlacement::Derived
}

/// Which of the row's own accounts a call may leave out, in the row's
/// order. The instruction's context says so, and a row with no context
/// has none.
fn optional_accounts(program: &ProgramManifest, ix: &InstructionDescriptor) -> Vec<bool> {
    match program.instruction_context(ix) {
        Some(context) => context
            .accounts
            .iter()
            .map(|account| account.optional)
            .collect(),
        None => vec![false; ix.accounts.len()],
    }
}

/// The address of each of the row's own accounts, in order: the one
/// given, the one the manifest fixes, the one the account's seeds or an
/// address recipe derive, or the program's own for an account the call
/// leaves out, with which of the four it was. `Err` names the accounts
/// that have none.
///
/// An optional account is left out when `left_out` names it, when it is
/// given as the program's address, which is what it is on the wire, and
/// when nothing is said of it and its row has nothing to find it by. The
/// program reads its own address in that slot, so that is what an account
/// seeded by it derives from.
fn own_keys(
    program: &ProgramManifest,
    ix: &InstructionDescriptor,
    program_id: &[u8; 32],
    optional: &[bool],
    given: &[(String, GivenKey)],
    left_out: &[String],
    args: &[Vec<u8>],
) -> Result<Vec<(GivenKey, Origin)>, Vec<&'static str>> {
    let mut keys: Vec<Option<GivenKey>> = ix
        .accounts
        .iter()
        .map(|account| {
            given
                .iter()
                .find(|(name, _)| name == account.name)
                .map(|(_, key)| *key)
        })
        .collect();
    let mut origins = vec![Origin::Given; keys.len()];
    // What is left out goes first: it can be a seed of another account.
    for (index, account) in ix.accounts.iter().enumerate() {
        if !optional.get(index).copied().unwrap_or(false) {
            continue;
        }
        let named = left_out.iter().any(|name| name == account.name);
        let unsaid = match keys[index] {
            Some(given) => given.key == *program_id,
            None => account.address.is_none() && !account.is_pda(),
        };
        if named || unsaid {
            keys[index] = Some(GivenKey {
                key: *program_id,
                signs: false,
            });
            origins[index] = Origin::LeftOut;
        }
    }
    // Then a fixed address, for the same reason.
    for (index, account) in ix.accounts.iter().enumerate() {
        if let (None, Some(key)) = (keys[index], account.address) {
            keys[index] = Some(GivenKey { key, signs: false });
            origins[index] = Origin::Fixed;
        }
    }
    // A seed can be an account that is itself derived, so this goes round
    // until a pass adds nothing. The row's seeds first, then a recipe.
    loop {
        let mut added = false;
        for index in 0..keys.len() {
            if keys[index].is_some() {
                continue;
            }
            let derived = derive_account(ix, &ix.accounts[index], program_id, &keys, args)
                .or_else(|| recipe_account(program, ix, index, program_id, &keys, args));
            if let Some(key) = derived {
                keys[index] = Some(GivenKey { key, signs: false });
                origins[index] = Origin::Seeds;
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    let missing: Vec<&'static str> = ix
        .accounts
        .iter()
        .zip(&keys)
        .filter(|(_, key)| key.is_none())
        .map(|(account, _)| account.name)
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    Ok(keys.into_iter().flatten().zip(origins).collect())
}

/// Say which accounts the caller still has to pass. An account that only
/// waits on another missing one is not named: passing that one derives
/// it. An optional account is asked for only when it has a seed this
/// command cannot read, and the caller hears that `none` leaves it out.
fn missing_accounts(
    program: &ProgramManifest,
    ix: &InstructionDescriptor,
    optional: &[bool],
    missing: &[&'static str],
) -> String {
    let mut asked = Vec::new();
    for (index, account) in ix
        .accounts
        .iter()
        .enumerate()
        .filter(|(_, account)| missing.contains(&account.name))
    {
        // A recipe places this one. It is missing only because an account
        // the recipe names is.
        if placed_by_recipe(program, ix, index) {
            continue;
        }
        let unread = account
            .seeds
            .iter()
            .find(|seed| read_seed(ix, seed).is_none());
        let or_none = match optional.get(index) {
            Some(true) => format!(", and --account {}=none leaves it out", account.name),
            _ => String::new(),
        };
        match unread {
            Some(seed) => asked.push(format!(
                "{} (its seed `{seed}` is not one this command can read{or_none})",
                account.name
            )),
            None if !account.is_pda() => asked.push(account.name.to_string()),
            None => {}
        }
    }
    // Seeds that only lead to each other.
    if asked.is_empty() {
        asked = missing.iter().map(|name| name.to_string()).collect();
    }
    format!("`{}` needs --account for: {}", ix.name, asked.join(", "))
}

/// The row's own accounts as they go out, from the address each one has.
/// The flags are the row's, with the two things every generated client
/// does to them. An account the call leaves out is read-only and signs
/// nothing. An account the row declares writable is read-only when the
/// instruction's write set is whole and never touches it.
///
/// An account given as a keypair signs whatever the row says, which is
/// how a field that takes one of several account kinds is passed in its
/// signing form.
fn own_metas(ix: &InstructionDescriptor, keys: &[(GivenKey, Origin)]) -> Vec<CallMeta> {
    let mut metas = Vec::with_capacity(keys.len());
    for (index, (account, (key, origin))) in ix.accounts.iter().zip(keys).enumerate() {
        let there = *origin != Origin::LeftOut;
        metas.push(CallMeta {
            label: account.name.to_string(),
            key: key.key,
            writable: there && ix.effective_writable(index, account.writable),
            signer: there && (account.signer || key.signs),
            origin: *origin,
        });
    }
    metas
}

/// The row's own accounts, from what the caller gave and left out.
/// `optional` says which of them a call can do without.
fn own_accounts(
    program: &ProgramManifest,
    ix: &InstructionDescriptor,
    program_id: &[u8; 32],
    optional: &[bool],
    input: &CallInput,
    args: &[Vec<u8>],
    notes: &mut Vec<String>,
) -> Result<Vec<CallMeta>, String> {
    let given = &input.accounts;
    let named: Vec<&str> = given
        .iter()
        .map(|(name, _)| name.as_str())
        .chain(input.left_out.iter().map(String::as_str))
        .collect();
    for (index, name) in named.iter().enumerate() {
        if !ix.accounts.iter().any(|account| account.name == *name) {
            let hint = if ix.typed_groups().iter().any(|group| group.name == *name) {
                ". it is an account group: pass each group with --group"
            } else {
                ""
            };
            return Err(format!("`{}` has no account `{name}`{hint}", ix.name));
        }
        if named[..index].contains(name) {
            return Err(format!("--account {name} is given twice"));
        }
    }
    for name in &input.left_out {
        let at = ix.accounts.iter().position(|account| account.name == name);
        if !at.is_some_and(|at| optional.get(at).copied().unwrap_or(false)) {
            return Err(format!(
                "--account {name}=none: the manifest does not make `{name}` optional in `{}`",
                ix.name
            ));
        }
    }
    let keys = own_keys(
        program,
        ix,
        program_id,
        optional,
        given,
        &input.left_out,
        args,
    )
    .map_err(|missing| missing_accounts(program, ix, optional, &missing))?;
    let resolved: Vec<Option<GivenKey>> = keys.iter().map(|(key, _)| Some(*key)).collect();
    for (index, (account, (key, origin))) in ix.accounts.iter().zip(&keys).enumerate() {
        // A given address goes out as given. When the seeds derive a
        // different one, or the program takes only another, the caller
        // hears it, since that is usually a mistake and sometimes the point
        // of the call.
        if *origin == Origin::Given {
            let expected = derive_account(ix, account, program_id, &resolved, args)
                .or_else(|| recipe_account(program, ix, index, program_id, &resolved, args));
            if let Some(expected) = expected {
                if expected != key.key {
                    notes.push(format!(
                        "--account {} is {}, and its seeds derive {}",
                        account.name,
                        crate::rpc::encode_pubkey(&key.key),
                        crate::rpc::encode_pubkey(&expected)
                    ));
                }
            }
            if let Some(expected) = account.address.filter(|expected| *expected != key.key) {
                notes.push(format!(
                    "--account {} is {}, and the program takes only {} there",
                    account.name,
                    crate::rpc::encode_pubkey(&key.key),
                    crate::rpc::encode_pubkey(&expected)
                ));
            }
        }
    }
    Ok(own_metas(ix, &keys))
}

/// How many groups a field takes, in words.
fn count_words(min: u16, max: u16) -> String {
    if min == max {
        format!("exactly {max}")
    } else {
        format!("{min} to {max}")
    }
}

/// The accounts of the row's account groups, after its own: each group in
/// the order given, each account with the flags its group declares. A
/// count the program would refuse is refused here.
fn group_accounts(
    ix: &InstructionDescriptor,
    given: &[(String, GroupEntry)],
    metas: &mut Vec<CallMeta>,
    notes: &mut Vec<String>,
) -> Result<(), String> {
    let groups = ix.typed_groups();
    for (field, _) in given {
        if groups.iter().any(|group| group.name == field) {
            continue;
        }
        let unnamed = ix
            .remaining_accounts
            .is_some_and(|remaining| !remaining.groups.is_empty());
        return Err(if groups.is_empty() && unnamed {
            format!(
                "the manifest does not name the accounts of `{}`'s groups: pass them one by one with --remaining",
                ix.name
            )
        } else {
            format!("`{}` has no account group `{field}`", ix.name)
        });
    }
    for group in groups {
        let entries: Vec<&GroupEntry> = given
            .iter()
            .filter(|(field, _)| field == group.name)
            .map(|(_, entry)| entry)
            .collect();
        let count = entries.len();
        if count < usize::from(group.min) || count > usize::from(group.max) {
            return Err(format!(
                "`{}` takes {} groups of `{}`, got {count}",
                ix.name,
                count_words(group.min, group.max),
                group.name
            ));
        }
        for (at, entry) in entries.iter().enumerate() {
            let place = format!("--group {}, group {}", group.name, at + 1);
            for (index, (name, _)) in entry.iter().enumerate() {
                if !group.accounts.iter().any(|account| account.name == name) {
                    return Err(format!("{place}: the group has no account `{name}`"));
                }
                if entry[..index].iter().any(|(earlier, _)| earlier == name) {
                    return Err(format!("{place}: `{name}` is given twice"));
                }
            }
            for account in group.accounts {
                let label = format!("{}[{at}].{}", group.name, account.name);
                let passed = entry.iter().find(|(name, _)| name == account.name);
                // An account the group fixes the address of is filled in
                // when the group leaves it out. A given address goes out
                // as given, and the caller hears when the program takes
                // only another.
                let fixed = group.fixed_address(account);
                let (key, origin) = match (passed, fixed) {
                    (Some((_, key)), _) => (*key, Origin::Given),
                    (None, Some(address)) => (
                        GivenKey {
                            key: address,
                            signs: false,
                        },
                        Origin::Fixed,
                    ),
                    (None, None) => return Err(format!("{place}: no `{}`", account.name)),
                };
                if let Some(expected) = account.address.filter(|expected| *expected != key.key) {
                    notes.push(format!(
                        "{place}: `{}` is {}, and the program takes only {} there",
                        account.name,
                        crate::rpc::encode_pubkey(&key.key),
                        crate::rpc::encode_pubkey(&expected)
                    ));
                }
                metas.push(CallMeta {
                    label,
                    key: key.key,
                    writable: account.writable,
                    signer: account.signer || key.signs,
                    origin,
                });
            }
        }
    }
    Ok(())
}

/// The remaining accounts the handler leaves to the caller, after the
/// groups, bounded by what the groups leave.
fn remaining_accounts(
    ix: &InstructionDescriptor,
    given: &[RemainingKey],
    metas: &mut Vec<CallMeta>,
) -> Result<(), String> {
    let most = match ix.free_remaining() {
        Some(most) => usize::from(most),
        None if given.is_empty() => return Ok(()),
        None if ix.remaining_accounts.is_some() => {
            return Err(format!(
                "`{}` has no room for remaining accounts after its account groups",
                ix.name
            ));
        }
        None => return Err(format!("`{}` takes no remaining accounts", ix.name)),
    };
    if given.len() > most {
        return Err(format!(
            "`{}` takes at most {most} remaining accounts, got {}",
            ix.name,
            given.len()
        ));
    }
    for (at, account) in given.iter().enumerate() {
        metas.push(CallMeta {
            label: format!("remaining[{at}]"),
            key: account.key,
            writable: account.writable,
            signer: account.signer,
            origin: Origin::Given,
        });
    }
    Ok(())
}

// ----------------------------------------------------------------------------
// invoke: read the manifest, print, sign, send
// ----------------------------------------------------------------------------

/// Read a manifest the way the client generators do: every instruction
/// row whole, with a constant seed written out as its bytes.
fn read_manifest(json: &str) -> Result<ProgramManifest, String> {
    crate::indexed_manifest::ManifestDocument::parse(json)
        .map(|document| document.client_program())
        .map_err(|e| format!("manifest: {e}"))
}

/// Find an instruction by name, or by its tag written as a number. Two
/// instructions can start with the same byte, and a tag that names both
/// names neither.
fn find_instruction(
    program: &ProgramManifest,
    needle: &str,
) -> Result<&'static InstructionDescriptor, String> {
    if let Some(ix) = program.instructions.iter().find(|ix| ix.name == needle) {
        return Ok(ix);
    }
    if let Ok(tag) = needle.parse::<u8>() {
        let tagged: Vec<&'static InstructionDescriptor> = program
            .instructions
            .iter()
            .filter(|ix| ix.tag == tag)
            .collect();
        match tagged.as_slice() {
            [ix] => return Ok(ix),
            [] => {}
            several => {
                let names: Vec<&str> = several.iter().map(|ix| ix.name).collect();
                return Err(format!(
                    "{} instructions start with tag {tag}: {}. name the one to call",
                    several.len(),
                    names.join(", ")
                ));
            }
        }
    }
    let names: Vec<&str> = program.instructions.iter().map(|ix| ix.name).collect();
    Err(format!(
        "instruction `{needle}` not found in manifest. it has: {}",
        names.join(", ")
    ))
}

/// `tag 9` for a one-byte discriminator, the bytes for a longer one.
fn discriminator_label(discriminator: &[u8]) -> String {
    match discriminator {
        [tag] => format!("tag {tag}"),
        bytes => format!("discriminator 0x{}", hex(bytes)),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The endpoint as it is printed: scheme and host. A provider's key sits
/// in the path, the query or the user part, and none of those belong in a
/// terminal log.
fn endpoint_label(url: &str) -> String {
    let (scheme, rest) = match url.find("://") {
        Some(at) => url.split_at(at + 3),
        None => ("", url),
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    format!("{scheme}{host}")
}

fn print_call(opts: &InvokeOpts, ix: &InstructionDescriptor, call: &BuiltCall, rpc: Option<&str>) {
    println!("-- hopper manager invoke --");
    if let Some(rpc) = rpc {
        println!("rpc           : {}", endpoint_label(rpc));
    }
    println!("program id    : {}", opts.program_id);
    println!(
        "instruction   : {} ({})",
        ix.name,
        discriminator_label(ix.discriminator_bytes())
    );
    println!("accounts      : {} metas", call.metas.len());
    for (i, meta) in call.metas.iter().enumerate() {
        println!(
            "  [{}] {:<24} writable={} signer={} {}{}",
            i,
            meta.label,
            meta.writable,
            meta.signer,
            crate::rpc::encode_pubkey(&meta.key),
            match meta.origin {
                Origin::Given => "",
                Origin::Seeds => " (derived)",
                Origin::Fixed => " (fixed)",
                Origin::LeftOut => " (left out)",
            }
        );
    }
    println!("instruction data: {} bytes", call.data.len());
    println!("  hex         : {}", hex(&call.data));
    if let Some(fee) = opts.priority_fee_micro_lamports {
        println!("priority-fee  : {} micro-lamports / CU", fee);
    }
    if rpc.is_some() {
        println!("dry-run       : {}", opts.dry_run);
    }
    for note in &call.notes {
        eprintln!("note: {note}");
    }
}

fn run_invoke(opts: &InvokeOpts) -> Result<(), String> {
    use solana_client::rpc_client::RpcClient;
    use solana_client::rpc_config::RpcSimulateTransactionConfig;
    use solana_commitment_config::CommitmentConfig;
    use solana_compute_budget_interface::ComputeBudgetInstruction;
    use solana_instruction::{AccountMeta, Instruction};
    use solana_pubkey::Pubkey;
    use solana_transaction::Transaction;

    let program_id = crate::rpc::decode_pubkey(&opts.program_id)
        .map_err(|_| format!("program id `{}` is not an address", opts.program_id))?;

    // `--print` with a manifest file touches no network, so the endpoint
    // is resolved only by what needs it.
    let resolve_rpc = || {
        opts.rpc
            .clone()
            .unwrap_or_else(|| crate::rpc::resolve_rpc_url(None))
    };

    // An explicit `--manifest` path wins; otherwise the manifest comes
    // from the program's legacy PDA.
    let manifest_json = match &opts.manifest_path {
        Some(p) => fs::read_to_string(p).map_err(|e| format!("read {}: {e}", p.display()))?,
        None => fetch_on_chain_manifest(&resolve_rpc(), &opts.program_id)?,
    };
    // An account that is the program itself is at the id being called.
    let program = read_manifest(&manifest_json)?.with_program_accounts(program_id);
    let ix = find_instruction(&program, &opts.instruction)?;

    // The first keypair pays the fee: the first `--signer`, or the Solana
    // CLI's default keypair when there is none. Printing needs neither.
    let mut signers = Signers::default();
    for path in &opts.signers {
        signers.add_file(path)?;
    }
    if signers.pairs.is_empty() && !opts.print {
        if let Some(path) = default_signer_path() {
            signers.add_file(&path)?;
        }
    }

    let input = read_call_input(opts, &mut signers)?;
    let call = build_call(&program, ix, &program_id, &input)?;
    policy_precheck(&program, ix)?;

    let rpc_url = (!opts.print).then(resolve_rpc);
    print_call(opts, ix, &call, rpc_url.as_deref());
    let Some(rpc_url) = rpc_url else {
        return Ok(());
    };

    let payer = signers.pairs.first().ok_or_else(|| {
        "no --signer supplied and no default keypair at ~/.config/solana/id.json".to_string()
    })?;
    let payer_key = payer.pubkey();
    // Every account that signs needs its keypair before anything is sent.
    for meta in call.metas.iter().filter(|meta| meta.signer) {
        if !signers.holds(&meta.key) {
            return Err(format!(
                "account `{}` signs, and there is no keypair for {}. pass --signer <keypair.json>, or write the account as @<keypair.json>",
                meta.label,
                crate::rpc::encode_pubkey(&meta.key)
            ));
        }
    }
    // A transaction is signed by exactly the keys its message names.
    let mut signing: Vec<&Keypair> = Vec::new();
    for (at, pair) in signers.pairs.iter().enumerate() {
        let key = pair.pubkey().to_bytes();
        if at == 0 || call.metas.iter().any(|meta| meta.signer && meta.key == key) {
            signing.push(pair);
        } else {
            eprintln!(
                "note: the keypair {} signs for no account of this call and is left out. write an account as @<keypair.json> to make it sign",
                pair.pubkey()
            );
        }
    }

    let instruction = Instruction {
        program_id: Pubkey::new_from_array(program_id),
        accounts: call
            .metas
            .iter()
            .map(|meta| AccountMeta {
                pubkey: Pubkey::new_from_array(meta.key),
                is_signer: meta.signer,
                is_writable: meta.writable,
            })
            .collect(),
        data: call.data,
    };

    // Priority fee goes in as a ComputeBudget prefix instruction when
    // requested.
    let mut instructions: Vec<Instruction> = Vec::with_capacity(2);
    if let Some(fee) = opts.priority_fee_micro_lamports {
        instructions.push(ComputeBudgetInstruction::set_compute_unit_price(fee));
    }
    instructions.push(instruction);

    let rpc = RpcClient::new_with_commitment(rpc_url, CommitmentConfig::confirmed());
    let recent = rpc
        .get_latest_blockhash()
        .map_err(|e| format!("get_latest_blockhash: {e}"))?;
    let mut tx = Transaction::new_with_payer(&instructions, Some(&payer_key));
    tx.try_sign(&signing, recent)
        .map_err(|e| format!("sign: {e}"))?;
    super::transaction_limits::ensure_legacy_transaction_size(&tx, "hopper manager invoke")?;

    if opts.dry_run {
        // Simulation round-trip: hit simulateTransaction, print the
        // logs and any returned error. The user sees what the cluster
        // would emit without burning a slot.
        let sim_config = RpcSimulateTransactionConfig {
            sig_verify: false,
            replace_recent_blockhash: true,
            commitment: Some(CommitmentConfig::processed()),
            ..Default::default()
        };
        let result = rpc
            .simulate_transaction_with_config(&tx, sim_config)
            .map_err(|e| format!("simulate_transaction: {e}"))?;
        println!();
        if let Some(err) = result.value.err {
            println!("simulation failed: {err:?}");
        } else {
            println!("simulation succeeded.");
        }
        if let Some(units) = result.value.units_consumed {
            println!("units consumed : {units}");
        }
        if let Some(logs) = result.value.logs {
            println!("logs:");
            for log in logs {
                println!("  {log}");
            }
        }
        return Ok(());
    }

    // Live submission.
    let sig = rpc
        .send_and_confirm_transaction(&tx)
        .map_err(|e| format!("send_and_confirm_transaction: {e}"))?;
    println!();
    println!("signature     : {sig}");
    println!("status        : confirmed");
    Ok(())
}

/// Public alias used by `hopper tx explain` when decoding an
/// instruction pulled from a confirmed transaction. Same wire path,
/// just exposed so sibling commands do not need to re-implement it.
pub fn try_fetch_manifest(rpc_url: &str, program_id: &str) -> Result<String, String> {
    fetch_on_chain_manifest(rpc_url, program_id)
}

/// The discriminator a manifest's instruction row declares: its
/// `discriminatorBytes`, or its one-byte tag in a manifest written before
/// that key.
fn row_discriminator(ix: &serde_json::Value) -> Option<Vec<u8>> {
    for key in ["discriminatorBytes", "discriminator_bytes"] {
        let Some(bytes) = ix.get(key).and_then(|v| v.as_array()) else {
            continue;
        };
        let bytes: Option<Vec<u8>> = bytes
            .iter()
            .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
            .collect();
        match bytes {
            Some(bytes) if !bytes.is_empty() => return Some(bytes),
            _ => {}
        }
    }
    let tag = ix.get("tag").and_then(|v| v.as_u64())?;
    u8::try_from(tag).ok().map(|tag| vec![tag])
}

/// Look up the instruction a transaction's data calls in a program's
/// manifest JSON: the row whose discriminator the data starts with, and
/// the longest one when two rows share a first byte. Returns a
/// human-readable one-liner describing the instruction, or `None` when no
/// row matches. Exposed for `hopper tx explain`.
pub fn lookup_instruction_by_data(manifest_json: &str, data: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(manifest_json).ok()?;
    let ixs = value.get("instructions")?.as_array()?;
    let mut matched: Option<(&serde_json::Value, Vec<u8>)> = None;
    for ix in ixs {
        let Some(discriminator) = row_discriminator(ix) else {
            continue;
        };
        if !data.starts_with(&discriminator) {
            continue;
        }
        if matched
            .as_ref()
            .is_none_or(|(_, held)| discriminator.len() > held.len())
        {
            matched = Some((ix, discriminator));
        }
    }
    let (ix, discriminator) = matched?;
    let name = ix.get("name").and_then(|v| v.as_str()).unwrap_or("?");
    let args: Vec<String> = ix
        .get("args")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let n = a.get("name").and_then(|v| v.as_str())?;
                    let s = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                    Some(format!("{}: {}B", n, s))
                })
                .collect()
        })
        .unwrap_or_default();
    let policy = ["policyPack", "policy_pack"]
        .iter()
        .find_map(|key| ix.get(*key).and_then(|v| v.as_str()))
        .unwrap_or("");
    let rcpt = ["receiptExpected", "receipt_expected"]
        .iter()
        .find_map(|key| ix.get(*key).and_then(|v| v.as_bool()))
        .unwrap_or(false);
    Some(format!(
        "{} ({}) args=[{}] policy={} receipt={}",
        name,
        discriminator_label(&discriminator),
        args.join(", "),
        if policy.is_empty() { "-" } else { policy },
        rcpt
    ))
}

/// Fetch a program's application-provisioned legacy `MANIFEST_SEED` PDA and
/// return the decoded JSON payload. Same path as `hopper manager fetch`; this
/// does not discover Program Metadata and Hopper ships no generic publisher.
fn fetch_on_chain_manifest(rpc_url: &str, program_id: &str) -> Result<String, String> {
    let program_bytes = crate::rpc::decode_pubkey(program_id)?;
    let (manifest_pda, _bump) =
        crate::rpc::find_program_address(&[hopper_schema::MANIFEST_SEED], &program_bytes)
            .ok_or("could not derive manifest PDA")?;
    let manifest_pubkey = crate::rpc::encode_pubkey(&manifest_pda);
    let info = crate::rpc::get_account_info(rpc_url, &manifest_pubkey)
        .map_err(|e| format!("get_account_info: {e}"))?
        .ok_or_else(|| {
            format!(
                "no manifest account at {} for program {}",
                manifest_pubkey, program_id
            )
        })?;
    let decoded = crate::rpc::decode_manifest_account(&info.data)?;
    Ok(decoded.json)
}

/// Resolve the solana-cli default keypair location. Matches
/// `solana config get` behaviour so users who already set up their
/// environment do not need to pass `--signer`.
fn default_signer_path() -> Option<PathBuf> {
    let home = std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())?;
    let path = PathBuf::from(home)
        .join(".config")
        .join("solana")
        .join("id.json");
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

/// Cross-check the instruction against the policy pack its row names,
/// before the transaction leaves the client. An instruction that names no
/// pack, which is every instruction the program macro writes today, has
/// nothing to check.
///
/// 1. A pack the manifest's `policies` do not declare is a manifest that
///    contradicts itself, and it is refused.
/// 2. A pack that requires `WritableAuthority` needs an account the row
///    declares both writable and a signer.
/// 3. A pack that requires `ReadOnlyProgramId` is noted when the row has
///    no read-only program account, and goes on.
///
/// Requirement names are free-form strings, so a new policy needs no
/// schema change. One this command has no check for is left alone.
fn policy_precheck(program: &ProgramManifest, ix: &InstructionDescriptor) -> Result<(), String> {
    if ix.policy_pack.is_empty() || program.policies.is_empty() {
        return Ok(());
    }
    let Some(policy) = program
        .policies
        .iter()
        .find(|policy| policy.name == ix.policy_pack)
    else {
        return Err(format!(
            "policy precheck: instruction `{}` references policy `{}` but the manifest has no such policy declared",
            ix.name, ix.policy_pack
        ));
    };
    for requirement in policy.requirements {
        match *requirement {
            "WritableAuthority" => {
                let has_writable_authority = ix.accounts.iter().any(|a| a.signer && a.writable);
                if !has_writable_authority {
                    return Err(format!(
                        "policy precheck: policy `{}` requires a writable+signer authority; none declared in the instruction's accounts",
                        ix.policy_pack
                    ));
                }
            }
            "ReadOnlyProgramId" => {
                let has_readonly_pid = ix
                    .accounts
                    .iter()
                    .any(|a| !a.writable && !a.signer && a.name.contains("program"));
                if !has_readonly_pid {
                    // Most programs imply a program id through the
                    // `program_id` field on `Instruction` and not a
                    // separate account. No error.
                    eprintln!(
                        "policy precheck: policy `{}` wants a read-only `program_id` account; not seen. assuming implicit.",
                        ix.policy_pack
                    );
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn print_invoke_usage() {
    eprintln!("Usage: hopper manager invoke <program-id> <instruction> [options]");
    eprintln!();
    eprintln!("Build one instruction from a program's manifest and send it.");
    eprintln!("The manifest gives the discriminator, how each argument is encoded,");
    eprintln!("the order and flags of the accounts, and the seeds of the accounts");
    eprintln!("this command derives when you do not pass them.");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --manifest <path>        Read the manifest from a file instead of the");
    eprintln!("                           legacy MANIFEST_SEED PDA");
    eprintln!("  --account name=<address> One of the instruction's own accounts");
    eprintln!("                           (repeatable). name=none leaves out an");
    eprintln!("                           account the program can do without.");
    eprintln!("  --group field=a:<address>,b:<address>");
    eprintln!("                           One group of an account-group field. Repeat");
    eprintln!("                           it once for each group, in order.");
    eprintln!("  --remaining <address>[:w|:s|:ws]");
    eprintln!("                           One remaining account, in order. `w` passes");
    eprintln!("                           it writable, `s` as a signer.");
    eprintln!("  --arg name=value         One argument, read by its type: 42, -7, 0x2a,");
    eprintln!("                           true, an address, text for a string, a,b,c for");
    eprintln!("                           a vector, none for an option that is not set.");
    eprintln!("                           Bytes are hex:.., base58:.., base64:.. or");
    eprintln!("                           utf8:.. (repeatable)");
    eprintln!("  --signer <path>          A keypair that signs (repeatable). The first");
    eprintln!("                           one pays the fee.");
    eprintln!("  --rpc <url>              RPC endpoint (default: from `hopper config`)");
    eprintln!("  --print                  Print the instruction and stop: no RPC call");
    eprintln!("                           and no keypair");
    eprintln!("  --dry-run                Simulate the transaction and print its logs");
    eprintln!("  --priority-fee <u>       Priority fee in micro-lamports per CU");
    eprintln!();
    eprintln!("An address written @<keypair.json> is that keypair's address, and the");
    eprintln!("keypair signs.");
}

// ----------------------------------------------------------------------------
// crank
// ----------------------------------------------------------------------------

/// The instructions a program marks as cranks: the ones whose
/// `capabilities` contain `"Crank"`.
fn cranks(program: &ProgramManifest) -> Vec<&'static InstructionDescriptor> {
    program
        .instructions
        .iter()
        .filter(|ix| ix.capabilities.contains(&"Crank"))
        .collect()
}

fn cmd_crank_list(args: &[String]) {
    let manifest_path = args.first().map(PathBuf::from).unwrap_or_else(|| {
        eprintln!("Usage: hopper manager crank list <manifest.json>");
        process::exit(1);
    });
    let text = fs::read_to_string(&manifest_path).unwrap_or_else(|e| {
        eprintln!("read {}: {e}", manifest_path.display());
        process::exit(1);
    });
    let program = read_manifest(&text).unwrap_or_else(|e| {
        eprintln!("parse manifest: {e}");
        process::exit(1);
    });
    let cranks = cranks(&program);
    if cranks.is_empty() {
        println!("no crank-tagged instructions found.");
        println!(
            "tag an instruction as a crank by adding `\"Crank\"` to its `capabilities` array."
        );
        return;
    }
    println!("cranks for this program:");
    for c in &cranks {
        println!(
            "  - {:<28} tag={:<3}  policy={}  receipt={}",
            c.name, c.tag, c.policy_pack, c.receipt_expected
        );
    }
}

fn cmd_crank_run(args: &[String]) {
    let mut manifest_path: Option<PathBuf> = None;
    let mut program_id: Option<String> = None;
    let mut rpc: Option<String> = None;
    let mut interval = Duration::from_secs(30);
    let mut once = false;
    let mut filter: Option<String> = None;
    let mut signer: Option<PathBuf> = None;
    let mut priority_fee: Option<u64> = None;
    let mut max_failures: u32 = 5;
    let mut dry_run = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--manifest" => {
                i += 1;
                manifest_path = args.get(i).map(PathBuf::from);
            }
            "--program-id" => {
                i += 1;
                program_id = args.get(i).cloned();
            }
            "--rpc" => {
                i += 1;
                rpc = args.get(i).cloned();
            }
            "--interval" => {
                i += 1;
                let s: u64 = args.get(i).and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    eprintln!("`--interval` requires a u64 seconds value");
                    process::exit(1);
                });
                interval = Duration::from_secs(s);
            }
            "--once" => once = true,
            "--filter" => {
                i += 1;
                filter = args.get(i).cloned();
            }
            "--signer" => {
                i += 1;
                signer = args.get(i).map(PathBuf::from);
            }
            "--priority-fee" => {
                i += 1;
                priority_fee = args.get(i).and_then(|v| v.parse().ok());
            }
            "--max-failures" => {
                i += 1;
                max_failures = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(5);
            }
            "--dry-run" => dry_run = true,
            other if !other.starts_with("--") => {
                manifest_path = Some(PathBuf::from(other));
            }
            other => {
                eprintln!("unknown flag: {other}");
                process::exit(1);
            }
        }
        i += 1;
    }

    // Resolve manifest source: explicit file or fetched from the
    // on-chain PDA when the caller passed `--program-id`.
    let rpc_url = rpc.unwrap_or_else(|| crate::rpc::resolve_rpc_url(None));
    let manifest_json = match (manifest_path.as_ref(), program_id.as_ref()) {
        (Some(p), _) => fs::read_to_string(p).unwrap_or_else(|e| {
            eprintln!("read {}: {e}", p.display());
            process::exit(1);
        }),
        (None, Some(pid)) => fetch_on_chain_manifest(&rpc_url, pid).unwrap_or_else(|e| {
            eprintln!("fetch manifest: {e}");
            process::exit(1);
        }),
        (None, None) => {
            eprintln!(
                "Usage: hopper manager crank run [<manifest.json> | --program-id <id>] [options]"
            );
            process::exit(1);
        }
    };

    let program = read_manifest(&manifest_json).unwrap_or_else(|e| {
        eprintln!("parse manifest: {e}");
        process::exit(1);
    });
    let cranks = cranks(&program);
    if cranks.is_empty() {
        println!("no cranks to run. tag an instruction with \"Crank\" in its `capabilities` array to make it invokable from this loop.");
        return;
    }
    let targets: Vec<&'static InstructionDescriptor> = cranks
        .into_iter()
        .filter(|c| match &filter {
            Some(f) => c.name.contains(f.as_str()),
            None => true,
        })
        .collect();
    if targets.is_empty() {
        println!("no cranks match `--filter {}`", filter.unwrap_or_default());
        return;
    }

    println!("-- hopper manager crank run --");
    println!("rpc        : {}", endpoint_label(&rpc_url));
    println!("interval   : {}s", interval.as_secs());
    println!(
        "cranks     : {}",
        targets
            .iter()
            .map(|c| c.name)
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!("max failures per crank: {max_failures}");
    println!("dry-run    : {dry_run}");
    println!();

    let start = Instant::now();
    let mut tick_index: u64 = 0;
    let mut failures: std::collections::HashMap<&'static str, u32> =
        std::collections::HashMap::new();

    loop {
        tick_index += 1;
        let tick_elapsed = start.elapsed().as_secs();
        for c in &targets {
            let fail_count = *failures.get(c.name).unwrap_or(&0);
            if fail_count >= max_failures {
                // Crank has exhausted its budget; skip silently.
                continue;
            }
            let label = format!("tick#{tick_index} +{tick_elapsed}s {}", c.name);
            let outcome = crank_tick(
                &rpc_url,
                program_id.as_deref(),
                &manifest_json,
                c,
                signer.as_deref(),
                priority_fee,
                dry_run,
            );
            match outcome {
                Ok(CrankOutcome::DryRun(units)) => {
                    println!(
                        "  [sim ] {label}: would submit (CU budget {})",
                        units.map(|n| n.to_string()).unwrap_or_else(|| "?".into())
                    );
                }
                Ok(CrankOutcome::Submitted(sig)) => {
                    failures.insert(c.name, 0);
                    println!("  [ok  ] {label}: {sig}");
                }
                Err(e) => {
                    let next = fail_count + 1;
                    failures.insert(c.name, next);
                    println!("  [fail] {label}: {e} (failure {}/{})", next, max_failures);
                }
            }
        }
        if once {
            println!();
            println!("single-pass complete.");
            return;
        }
        thread::sleep(interval);
    }
}

enum CrankOutcome {
    DryRun(Option<u64>),
    Submitted(String),
}

/// Execute a single crank tick. Handles account resolution, optional
/// simulate-first, and the real `sendAndConfirm`. Returns a structured
/// `CrankOutcome` so the driver can update its failure tallies and log
/// cleanly.
fn crank_tick(
    rpc_url: &str,
    program_id_cli: Option<&str>,
    manifest_json: &str,
    crank: &InstructionDescriptor,
    signer_path: Option<&Path>,
    priority_fee: Option<u64>,
    dry_run: bool,
) -> Result<CrankOutcome, String> {
    use solana_client::rpc_client::RpcClient;
    use solana_client::rpc_config::RpcSimulateTransactionConfig;
    use solana_commitment_config::CommitmentConfig;
    use solana_compute_budget_interface::ComputeBudgetInstruction;
    use solana_instruction::{AccountMeta, Instruction};
    use solana_pubkey::Pubkey;
    use solana_transaction::Transaction;

    let program_id_str = program_id_cli
        .map(String::from)
        .or_else(|| program_id_from_manifest(manifest_json))
        .ok_or_else(|| {
            "no program id available: pass --program-id or embed `program_id` in the manifest"
                .to_string()
        })?;
    let program_pubkey: Pubkey = program_id_str
        .parse()
        .map_err(|e| format!("program id parse: {e}"))?;

    let signer_path_resolved: PathBuf = signer_path
        .map(PathBuf::from)
        .or_else(default_signer_path)
        .ok_or_else(|| {
            "no --signer supplied and no default keypair at ~/.config/solana/id.json".to_string()
        })?;
    let payer = read_keypair_file(&signer_path_resolved)
        .map_err(|e| format!("read signer {}: {e}", signer_path_resolved.display()))?;

    // An account that is the program itself is at the id being called.
    let placed = read_manifest(manifest_json)?.with_program_accounts(program_pubkey.to_bytes());
    let crank = placed
        .instructions
        .iter()
        .find(|ix| ix.name == crank.name)
        .unwrap_or(crank);

    // Cranks are invoked with zero user-supplied args; every declared
    // arg must be zero-length or the crank is not autonomous.
    for arg in crank.args {
        if arg.size != 0 {
            return Err(format!(
                "crank `{}` declares arg `{}` of {} bytes; autonomous cranks cannot take args. use `hopper manager invoke` for arg-bearing instructions.",
                crank.name, arg.name, arg.size
            ));
        }
    }

    let meta_list: Vec<AccountMeta> = crank_accounts(
        &placed,
        crank,
        manifest_json,
        &program_pubkey.to_bytes(),
        &payer.pubkey().to_bytes(),
    )?
    .iter()
    .map(|meta| AccountMeta {
        pubkey: Pubkey::new_from_array(meta.key),
        is_signer: meta.signer,
        is_writable: meta.writable,
    })
    .collect();

    let ix = Instruction {
        program_id: program_pubkey,
        accounts: meta_list,
        data: crank.discriminator_bytes().to_vec(),
    };
    let mut instructions: Vec<Instruction> = Vec::with_capacity(2);
    if let Some(fee) = priority_fee {
        instructions.push(ComputeBudgetInstruction::set_compute_unit_price(fee));
    }
    instructions.push(ix);

    let rpc = RpcClient::new_with_commitment(rpc_url.to_string(), CommitmentConfig::confirmed());
    let recent = rpc
        .get_latest_blockhash()
        .map_err(|e| format!("get_latest_blockhash: {e}"))?;
    let mut tx = Transaction::new_with_payer(&instructions, Some(&payer.pubkey()));
    tx.try_sign(&[&payer], recent)
        .map_err(|e| format!("sign: {e}"))?;
    super::transaction_limits::ensure_legacy_transaction_size(&tx, "hopper manager crank")?;

    if dry_run {
        let sim_config = RpcSimulateTransactionConfig {
            sig_verify: false,
            replace_recent_blockhash: true,
            commitment: Some(CommitmentConfig::processed()),
            ..Default::default()
        };
        let result = rpc
            .simulate_transaction_with_config(&tx, sim_config)
            .map_err(|e| format!("simulate: {e}"))?;
        if let Some(err) = result.value.err {
            return Err(format!("simulation failed: {err:?}"));
        }
        return Ok(CrankOutcome::DryRun(result.value.units_consumed));
    }

    let sig = rpc
        .send_and_confirm_transaction(&tx)
        .map_err(|e| format!("send_and_confirm: {e}"))?;
    Ok(CrankOutcome::Submitted(sig.to_string()))
}

/// The accounts of one crank call, with the flags `invoke` gives them.
///
/// An account named `payer`, `fee_payer` or `authority` is the signer,
/// and one with a `seeds_hint` entry in the manifest is derived from
/// that. What is left is derived from the seeds its own manifest row
/// gives, and an optional account none of these reach is left out.
/// Anything still missing is a hard error, so the loop does not submit a
/// malformed tx.
fn crank_accounts(
    program: &ProgramManifest,
    crank: &InstructionDescriptor,
    manifest_json: &str,
    program_id: &[u8; 32],
    payer: &[u8; 32],
) -> Result<Vec<CallMeta>, String> {
    use solana_pubkey::Pubkey;

    let program_pubkey = Pubkey::new_from_array(*program_id);
    let payer_pubkey = Pubkey::new_from_array(*payer);
    let mut given: Vec<(String, GivenKey)> = Vec::new();
    for declared in crank.accounts {
        if let Some(key) =
            resolve_crank_account(declared.name, manifest_json, &program_pubkey, &payer_pubkey)
        {
            given.push((
                declared.name.to_string(),
                GivenKey {
                    key: key.to_bytes(),
                    signs: false,
                },
            ));
        }
    }
    let optional = optional_accounts(program, crank);
    let keys = own_keys(program, crank, program_id, &optional, &given, &[], &[]).map_err(|missing| {
        format!(
            "crank `{}` could not auto-resolve account `{}`. add a `seeds_hint` entry to the manifest or name the field `payer` / `authority`.",
            crank.name,
            missing.join("`, `")
        )
    })?;
    let metas = own_metas(crank, &keys);
    // The loop signs with one keypair.
    if let Some(meta) = metas.iter().find(|meta| meta.signer && meta.key != *payer) {
        return Err(format!(
            "crank `{}` needs `{}` to sign, and the loop signs with one keypair. use `hopper manager invoke` with --signer for it.",
            crank.name, meta.label
        ));
    }
    Ok(metas)
}

/// Pull `program_id` out of the manifest when it is embedded there
/// (Hopper's manifest serializer writes it as a top-level string).
/// Cranks prefer `--program-id` on the CLI but fall back to this so
/// a manifest json path alone is a sufficient driver.
fn program_id_from_manifest(manifest_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(manifest_json).ok()?;
    value
        .get("program_id")
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// Resolve a declared account to an on-chain pubkey for a crank.
///
/// Rules, in priority order:
///
/// 1. The account name `payer` or `fee_payer` resolves to the
///    signer's own pubkey.
/// 2. The account name `authority` resolves to the signer's pubkey.
/// 3. The manifest carries a top-level `seeds_hint` object keyed by
///    account name whose value is an array of seed byte expressions
///    (strings that either start with `b"..."` for UTF-8 literals or
///    are raw base58 pubkeys); in that case we derive the PDA and
///    return the result.
/// 4. Otherwise, `None`, and the caller tries the seeds the account's
///    own manifest row gives.
///
/// A crank with an account none of these reach drops to
/// `hopper manager invoke` with explicit `--account` flags.
fn resolve_crank_account(
    name: &str,
    manifest_json: &str,
    program_pubkey: &solana_pubkey::Pubkey,
    payer_pubkey: &solana_pubkey::Pubkey,
) -> Option<solana_pubkey::Pubkey> {
    match name {
        "payer" | "fee_payer" | "authority" => return Some(*payer_pubkey),
        _ => {}
    }
    let value: serde_json::Value = serde_json::from_str(manifest_json).ok()?;
    let hints = value.get("seeds_hint").and_then(|v| v.as_object())?;
    let seeds = hints.get(name).and_then(|v| v.as_array())?;
    let mut bytes_list: Vec<Vec<u8>> = Vec::with_capacity(seeds.len());
    for seed in seeds {
        let s = seed.as_str()?;
        if let Some(lit) = s.strip_prefix("b\"") {
            let lit = lit.strip_suffix('"')?;
            bytes_list.push(lit.as_bytes().to_vec());
        } else if let Ok(pk_bytes) = bs58::decode(s).into_vec() {
            if pk_bytes.len() == 32 {
                bytes_list.push(pk_bytes);
            } else {
                return None;
            }
        } else {
            return None;
        }
    }
    let seed_slices: Vec<&[u8]> = bytes_list.iter().map(|v| v.as_slice()).collect();
    let (pda, _bump) = solana_pubkey::Pubkey::find_program_address(&seed_slices, program_pubkey);
    Some(pda)
}

fn print_crank_usage() {
    eprintln!("Usage: hopper manager crank <subcommand>");
    eprintln!();
    eprintln!("Subcommands:");
    eprintln!("  list <manifest.json>       List every crank-tagged instruction");
    eprintln!("  run <manifest.json>        Run cranks in a polling loop");
    eprintln!();
    eprintln!("`run` options:");
    eprintln!("  --interval <seconds>       Sleep between ticks (default 30)");
    eprintln!("  --once                     Exit after one pass");
    eprintln!("  --filter <substring>       Only run cranks whose name matches");
    eprintln!();
    eprintln!("Mark an instruction as a crank by adding `\"Crank\"` to its");
    eprintln!("`capabilities` array in the manifest.");
}

fn decode_hex(s: &str) -> Result<Vec<u8>, String> {
    if !s.len().is_multiple_of(2) {
        return Err("hex string must have even length".into());
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(s.len() / 2);
    for c in bytes.as_chunks::<2>().0 {
        let hi = from_hex(c[0])?;
        let lo = from_hex(c[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn from_hex(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("not a hex digit: {}", b as char)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program with every shape `invoke` reads: a discriminator of
    /// three bytes, a second instruction that shares its first byte, every
    /// argument encoding, accounts derived from a literal, an account and
    /// an argument, an account derived from a derived account, a seed the
    /// manifest cannot give, an account group and room after it.
    const PRESS: &str = r#"{
      "name": "press", "version": "0.1.0", "layouts": [],
      "instructions": [
        {
          "name": "pay", "tag": 9, "discriminatorBytes": [9, 200, 3],
          "args": [
            {"name": "round", "type": "u64", "size": 8},
            {"name": "cap", "type": "Option<u64>", "size": 9},
            {"name": "memo", "type": "BoundedString<16>", "size": 18,
             "encoding": "boundedString", "maxLen": 16},
            {"name": "pages", "type": "Pages", "size": 10, "encoding": "boundedVec",
             "maxLen": 4, "elementSize": 2, "resolved": "BoundedVec<u16,4>"},
            {"name": "tail", "type": "&[u8]", "size": 0, "encoding": "rest"}
          ],
          "accounts": [
            {"name": "publisher", "writable": true, "signer": true},
            {"name": "ledger", "writable": false, "signer": false,
             "seeds": ["b\"ledger\"", "press"]},
            {"name": "press", "writable": true, "signer": false,
             "seeds": ["b\"press\"", "publisher", "round.to_le_bytes()"]}
          ],
          "remainingAccountsMax": 14,
          "accountGroups": [
            {"name": "titles", "group": "Title", "min": 1, "max": 6,
             "accounts": [
               {"name": "book", "writable": true, "signer": false},
               {"name": "author", "writable": false, "signer": false}
             ]}
          ],
          "policyPack": "PRINT", "receiptExpected": true
        },
        {"name": "reprint", "tag": 9, "discriminatorBytes": [9, 201],
         "args": [], "accounts": [], "capabilities": ["Crank"]},
        {
          "name": "tally", "tag": 12,
          "args": [
            {"name": "delta", "type": "Delta", "size": 4, "resolved": "i32"},
            {"name": "salt", "type": "[u8;4]", "size": 4}
          ],
          "accounts": [{"name": "press", "writable": true, "signer": false}]
        },
        {
          "name": "mark", "tag": 13,
          "args": [
            {"name": "level", "type": "u8", "size": 1},
            {"name": "on", "type": "bool", "size": 1},
            {"name": "who", "type": "Address", "size": 32},
            {"name": "ids", "type": "BoundedVec<[u8;3],2>", "size": 8,
             "encoding": "boundedVec", "maxLen": 2, "elementSize": 3},
            {"name": "era", "type": "u16", "size": 2}
          ],
          "accounts": [
            {"name": "board", "writable": true, "signer": false,
             "seeds": ["b\"board\"", "SERIES.to_be_bytes()"]},
            {"name": "shelf", "writable": false, "signer": false,
             "seeds": ["0x7368656c66", "era.to_be_bytes()"]}
          ],
          "remainingAccountsMax": 3
        }
      ]
    }"#;

    const PROGRAM: [u8; 32] = [7; 32];

    fn press_program() -> ProgramManifest {
        read_manifest(PRESS).expect("the test manifest reads")
    }

    fn ix(name: &str) -> &'static InstructionDescriptor {
        find_instruction(&press_program(), name).expect("the instruction is in the manifest")
    }

    fn key(byte: u8) -> GivenKey {
        GivenKey {
            key: [byte; 32],
            signs: false,
        }
    }

    fn pairs(given: &[(&str, &str)]) -> Vec<(String, String)> {
        given
            .iter()
            .map(|(name, text)| (name.to_string(), text.to_string()))
            .collect()
    }

    /// One argument of an instruction, encoded on its own.
    fn one(instruction: &str, name: &str, text: &str) -> Result<Vec<u8>, String> {
        let row = ix(instruction);
        let arg = row
            .args
            .iter()
            .find(|arg| arg.name == name)
            .expect("the argument is in the row");
        encode_arg(arg, text)
    }

    fn title(book: u8, author: u8) -> (String, GroupEntry) {
        (
            "titles".to_string(),
            vec![
                ("author".to_string(), key(author)),
                ("book".to_string(), key(book)),
            ],
        )
    }

    #[test]
    fn the_data_is_the_whole_discriminator_and_each_argument_by_its_type() {
        let input = CallInput {
            accounts: vec![("publisher".to_string(), key(1))],
            groups: vec![title(20, 21)],
            args: pairs(&[
                ("tail", "hex:ff00"),
                ("pages", "1, 0x0200"),
                ("memo", "hello"),
                ("cap", "1_000"),
                ("round", "7"),
            ]),
            ..CallInput::default()
        };
        let call =
            build_call(&press_program(), ix("pay"), &PROGRAM, &input).expect("the call builds");

        let mut expected = vec![9, 200, 3];
        expected.extend_from_slice(&7u64.to_le_bytes());
        expected.push(1);
        expected.extend_from_slice(&1000u64.to_le_bytes());
        expected.extend_from_slice(&[5, 0]);
        expected.extend_from_slice(b"hello");
        expected.extend_from_slice(&[2, 0, 1, 0, 0, 2]);
        expected.extend_from_slice(&[0xff, 0x00]);
        assert_eq!(call.data, expected);
    }

    #[test]
    fn an_option_and_a_rest_can_be_left_out_and_nothing_else() {
        let row = ix("pay");
        let given = pairs(&[("round", "7"), ("memo", ""), ("pages", "")]);
        let args = encode_args(row, &given).expect("cap and tail may be left out");
        // An option that is not set keeps its nine bytes.
        assert_eq!(args[1], vec![0u8; 9]);
        assert_eq!(args[2], vec![0, 0]);
        assert_eq!(args[3], vec![0, 0]);
        assert!(args[4].is_empty());
        assert_eq!(one("pay", "cap", "none").unwrap(), vec![0u8; 9]);

        let error = encode_args(row, &pairs(&[("memo", ""), ("pages", "")])).unwrap_err();
        assert_eq!(error, "missing --arg round (u64)");
        let error = encode_args(row, &pairs(&[("rounds", "7")])).unwrap_err();
        assert!(error.contains("has no argument `rounds`"), "{error}");
        assert!(error.contains("round, cap, memo, pages, tail"), "{error}");
        let error = encode_args(row, &pairs(&[("round", "7"), ("round", "8")])).unwrap_err();
        assert_eq!(error, "--arg round is given twice");
    }

    #[test]
    fn a_value_is_read_by_the_type_the_row_resolves_to() {
        // `Delta` is an alias the row resolves to `i32`.
        assert_eq!(one("tally", "delta", "-3").unwrap(), (-3i32).to_le_bytes());
        assert_eq!(one("tally", "delta", "0x10").unwrap(), 16i32.to_le_bytes());
        assert_eq!(
            one("tally", "delta", "-2147483648").unwrap(),
            i32::MIN.to_le_bytes()
        );
        assert_eq!(one("mark", "on", "true").unwrap(), vec![1]);
        assert_eq!(one("mark", "on", "false").unwrap(), vec![0]);
        let who = crate::rpc::encode_pubkey(&[5; 32]);
        assert_eq!(one("mark", "who", &who).unwrap(), vec![5; 32]);
        // A type the row gives only a size for is bytes, or an integer of
        // that size.
        assert_eq!(one("tally", "salt", "hex:01020304").unwrap(), [1, 2, 3, 4]);
        assert_eq!(one("tally", "salt", "utf8:abcd").unwrap(), b"abcd");
        assert_eq!(
            one("tally", "salt", "base64:AQIDBA==").unwrap(),
            [1, 2, 3, 4]
        );
        assert_eq!(one("tally", "salt", "7").unwrap(), [7, 0, 0, 0]);
        // The forms with a type in front still read.
        assert_eq!(one("tally", "delta", "i32:5").unwrap(), 5i32.to_le_bytes());
        assert_eq!(one("tally", "delta", "u32:4294967295").unwrap(), [0xff; 4]);
        assert_eq!(one("mark", "on", "bool:true").unwrap(), vec![1]);
        // Elements the row gives only a ceiling for are bytes each.
        assert_eq!(
            one("mark", "ids", "hex:010203,hex:0405").unwrap(),
            [2, 0, 1, 2, 3, 4, 5]
        );
        assert_eq!(one("pay", "tail", "utf8:hi").unwrap(), b"hi");
        // A vector of scalars can be one run of bytes.
        assert_eq!(
            one("pay", "pages", "hex:01000002").unwrap(),
            [2, 0, 1, 0, 0, 2]
        );
        assert_eq!(one("pay", "pages", "hex:").unwrap(), [0, 0]);
    }

    #[test]
    fn a_value_the_type_cannot_hold_is_refused() {
        for (instruction, name, text, says) in [
            ("mark", "level", "300", "does not fit in a u8"),
            ("mark", "level", "-1", "does not fit in a u8"),
            ("tally", "delta", "2147483648", "does not fit in a i32"),
            ("tally", "delta", "-2147483649", "does not fit in a i32"),
            ("tally", "delta", "five", "is not an integer"),
            ("tally", "delta", "u64:5", "the value takes 4 bytes"),
            (
                "tally",
                "salt",
                "hex:0102",
                "is 2 bytes, and the value takes 4",
            ),
            ("mark", "on", "yes", "is not true or false"),
            ("mark", "who", "not-an-address", "is not an address"),
            ("mark", "ids", "1,2", "give its bytes as hex"),
            ("mark", "ids", "hex:01020304", "one takes at most 3"),
            ("mark", "ids", "hex:01,hex:02,hex:03", "takes at most 2"),
            ("pay", "pages", "1,2,3,4,5", "takes at most 4"),
            ("pay", "pages", "70000", "does not fit in a u16"),
            (
                "pay",
                "pages",
                "hex:010203",
                "do not divide into elements of 2",
            ),
            (
                "pay",
                "pages",
                "hex:01020304050607080910",
                "takes at most 4",
            ),
            ("pay", "memo", "seventeen letters", "takes at most 16"),
            ("pay", "tail", "plain", "it is the rest of the data"),
            ("pay", "cap", "hex:01", "the value takes 8"),
        ] {
            let error = one(instruction, name, text).unwrap_err();
            assert!(error.contains(says), "{name}={text}: {error}");
        }
    }

    #[test]
    fn an_account_the_seeds_give_is_derived_and_one_they_cannot_give_is_asked_for() {
        let input = CallInput {
            accounts: vec![("publisher".to_string(), key(1))],
            groups: vec![title(20, 21)],
            args: pairs(&[("round", "7"), ("memo", ""), ("pages", "")]),
            ..CallInput::default()
        };
        let call =
            build_call(&press_program(), ix("pay"), &PROGRAM, &input).expect("the call builds");

        let (press, _) = crate::rpc::find_program_address(
            &[b"press", &[1u8; 32], &7u64.to_le_bytes()],
            &PROGRAM,
        )
        .unwrap();
        // The ledger's seed is the press, which is itself derived and
        // comes after it in the row.
        let (ledger, _) = crate::rpc::find_program_address(&[b"ledger", &press], &PROGRAM).unwrap();
        assert_eq!(call.metas[0].key, [1; 32]);
        assert_eq!(call.metas[0].origin, Origin::Given);
        assert!(call.metas[0].signer && call.metas[0].writable);
        assert_eq!(
            (call.metas[1].key, call.metas[1].origin),
            (ledger, Origin::Seeds)
        );
        assert!(!call.metas[1].writable);
        assert_eq!(
            (call.metas[2].key, call.metas[2].origin),
            (press, Origin::Seeds)
        );
        assert!(call.notes.is_empty());

        // Without the publisher nothing can be derived, and the publisher
        // is the only account to ask for.
        let input = CallInput {
            groups: vec![title(20, 21)],
            args: pairs(&[("round", "7"), ("memo", ""), ("pages", "")]),
            ..CallInput::default()
        };
        let error = build_call(&press_program(), ix("pay"), &PROGRAM, &input)
            .err()
            .unwrap();
        assert_eq!(error, "`pay` needs --account for: publisher");
    }

    #[test]
    fn a_seed_can_be_bytes_or_the_big_end_of_an_argument() {
        let who = crate::rpc::encode_pubkey(&[5; 32]);
        let args = pairs(&[
            ("level", "1"),
            ("on", "true"),
            ("who", who.as_str()),
            ("ids", ""),
            ("era", "258"),
        ]);
        // The board's seed is a constant the manifest names and does not
        // give, so the caller passes the board. The shelf is derived.
        let input = CallInput {
            accounts: vec![("board".to_string(), key(3))],
            args: args.clone(),
            ..CallInput::default()
        };
        let call =
            build_call(&press_program(), ix("mark"), &PROGRAM, &input).expect("the call builds");
        let (shelf, _) = crate::rpc::find_program_address(&[b"shelf", &[1, 2]], &PROGRAM).unwrap();
        assert_eq!(
            (call.metas[1].key, call.metas[1].origin),
            (shelf, Origin::Seeds)
        );

        let input = CallInput {
            args,
            ..CallInput::default()
        };
        let error = build_call(&press_program(), ix("mark"), &PROGRAM, &input)
            .err()
            .unwrap();
        assert_eq!(
            error,
            "`mark` needs --account for: board (its seed `SERIES.to_be_bytes()` is not one this command can read)"
        );
    }

    #[test]
    fn a_given_address_the_seeds_do_not_give_is_sent_and_said() {
        let input = CallInput {
            accounts: vec![
                ("publisher".to_string(), key(1)),
                ("press".to_string(), key(2)),
            ],
            groups: vec![title(20, 21)],
            args: pairs(&[("round", "7"), ("memo", ""), ("pages", "")]),
            ..CallInput::default()
        };
        let call =
            build_call(&press_program(), ix("pay"), &PROGRAM, &input).expect("the call builds");
        assert_eq!(
            (call.metas[2].key, call.metas[2].origin),
            ([2; 32], Origin::Given)
        );
        // The ledger follows the press that was given.
        let (ledger, _) =
            crate::rpc::find_program_address(&[b"ledger", &[2u8; 32]], &PROGRAM).unwrap();
        assert_eq!(call.metas[1].key, ledger);
        assert_eq!(call.notes.len(), 1);
        assert!(
            call.notes[0].starts_with("--account press is "),
            "{}",
            call.notes[0]
        );

        let mut input = input;
        input.accounts.push(("titles".to_string(), key(9)));
        let error = build_call(&press_program(), ix("pay"), &PROGRAM, &input)
            .err()
            .unwrap();
        assert!(error.contains("pass each group with --group"), "{error}");
        input.accounts.pop();
        input.accounts.push(("press".to_string(), key(9)));
        let error = build_call(&press_program(), ix("pay"), &PROGRAM, &input)
            .err()
            .unwrap();
        assert_eq!(error, "--account press is given twice");
    }

    #[test]
    fn groups_go_after_the_rows_accounts_in_order_with_their_flags() {
        let args = pairs(&[("round", "7"), ("memo", ""), ("pages", "")]);
        let build = |groups: Vec<(String, GroupEntry)>| {
            let input = CallInput {
                accounts: vec![("publisher".to_string(), key(1))],
                groups,
                args: args.clone(),
                ..CallInput::default()
            };
            build_call(&press_program(), ix("pay"), &PROGRAM, &input)
        };

        let call = build(vec![title(20, 21), title(30, 31)]).expect("two titles");
        let groups: Vec<(&str, [u8; 32], bool, bool)> = call.metas[3..]
            .iter()
            .map(|meta| (meta.label.as_str(), meta.key, meta.writable, meta.signer))
            .collect();
        // Each group is written in the order its accounts are declared,
        // whatever order the flag gave them in.
        assert_eq!(
            groups,
            [
                ("titles[0].book", [20; 32], true, false),
                ("titles[0].author", [21; 32], false, false),
                ("titles[1].book", [30; 32], true, false),
                ("titles[1].author", [31; 32], false, false),
            ]
        );

        let error = build(Vec::new()).err().unwrap();
        assert_eq!(error, "`pay` takes 1 to 6 groups of `titles`, got 0");
        let error = build((0..7).map(|at| title(at, at)).collect())
            .err()
            .unwrap();
        assert_eq!(error, "`pay` takes 1 to 6 groups of `titles`, got 7");

        let lone = |entry: &[(&str, u8)]| {
            let entry = entry
                .iter()
                .map(|(name, byte)| (name.to_string(), key(*byte)))
                .collect();
            build(vec![title(20, 21), ("titles".to_string(), entry)])
                .err()
                .unwrap()
        };
        assert_eq!(lone(&[("book", 1)]), "--group titles, group 2: no `author`");
        assert_eq!(
            lone(&[("book", 1), ("editor", 2)]),
            "--group titles, group 2: the group has no account `editor`"
        );
        assert_eq!(
            lone(&[("book", 1), ("book", 2)]),
            "--group titles, group 2: `book` is given twice"
        );
        let error = build(vec![title(20, 21), ("shelves".to_string(), Vec::new())])
            .err()
            .unwrap();
        assert_eq!(error, "`pay` has no account group `shelves`");
    }

    #[test]
    fn remaining_accounts_are_bounded_by_what_the_groups_leave() {
        let args = pairs(&[("round", "7"), ("memo", ""), ("pages", "")]);
        let rest = |count: u8| -> Vec<RemainingKey> {
            (0..count)
                .map(|at| RemainingKey {
                    key: [40 + at; 32],
                    writable: at == 0,
                    signer: at == 1,
                })
                .collect()
        };
        let build = |remaining: Vec<RemainingKey>| {
            let input = CallInput {
                accounts: vec![("publisher".to_string(), key(1))],
                groups: vec![title(20, 21)],
                remaining,
                args: args.clone(),
                ..CallInput::default()
            };
            build_call(&press_program(), ix("pay"), &PROGRAM, &input)
        };

        // Fourteen remaining accounts, twelve of them for six titles.
        let call = build(rest(2)).expect("two fit");
        let last: Vec<(&str, bool, bool)> = call.metas[5..]
            .iter()
            .map(|meta| (meta.label.as_str(), meta.writable, meta.signer))
            .collect();
        assert_eq!(
            last,
            [("remaining[0]", true, false), ("remaining[1]", false, true)]
        );
        let error = build(rest(3)).err().unwrap();
        assert_eq!(error, "`pay` takes at most 2 remaining accounts, got 3");

        // An instruction that declares none takes none.
        let input = CallInput {
            accounts: vec![("press".to_string(), key(2))],
            remaining: rest(1),
            args: pairs(&[("delta", "1"), ("salt", "0")]),
            ..CallInput::default()
        };
        let error = build_call(&press_program(), ix("tally"), &PROGRAM, &input)
            .err()
            .unwrap();
        assert_eq!(error, "`tally` takes no remaining accounts");
    }

    #[test]
    fn an_address_given_as_a_keypair_file_signs() {
        let pair = Keypair::new();
        let path = std::env::temp_dir().join(format!(
            "hopper-invoke-test-{}-{}.json",
            process::id(),
            pair.pubkey()
        ));
        solana_keypair::write_keypair_file(&pair, &path).expect("the keypair is written");

        let mut signers = Signers::default();
        let as_keypair = format!("@{}", path.display());
        let opts = InvokeOpts {
            accounts: pairs(&[("press", as_keypair.as_str())]),
            remaining: vec![
                format!("{}:w", crate::rpc::encode_pubkey(&[8; 32])),
                as_keypair.clone(),
            ],
            args_raw: pairs(&[("delta", "1"), ("salt", "0")]),
            ..InvokeOpts::default()
        };
        let input = read_call_input(&opts, &mut signers).expect("the flags read");
        let _ = fs::remove_file(&path);

        // One keypair, held once, however often it is named.
        assert_eq!(signers.pairs.len(), 1);
        assert!(signers.holds(&pair.pubkey().to_bytes()));
        assert_eq!(
            input.accounts[0].1,
            GivenKey {
                key: pair.pubkey().to_bytes(),
                signs: true
            }
        );
        assert_eq!(
            input.remaining,
            [
                RemainingKey {
                    key: [8; 32],
                    writable: true,
                    signer: false
                },
                RemainingKey {
                    key: pair.pubkey().to_bytes(),
                    writable: false,
                    signer: true
                },
            ]
        );

        // The row does not say the press signs. Given as a keypair, it
        // does.
        let input = CallInput {
            remaining: Vec::new(),
            ..input
        };
        let call =
            build_call(&press_program(), ix("tally"), &PROGRAM, &input).expect("the call builds");
        assert!(call.metas[0].signer);

        let error = signers.address("11111", "--account press").unwrap_err();
        assert_eq!(error, "--account press: `11111` is not an address");
    }

    #[test]
    fn the_flags_read_as_written() {
        let argv: Vec<String> = [
            "Prog",
            "pay",
            "--account",
            "publisher=A",
            "--group",
            "titles=book:B,author:C",
            "--group",
            "titles=book:D,author:E",
            "--remaining",
            "F:ws",
            "--arg",
            "memo=a=b",
            "--signer",
            "one.json",
            "--signer",
            "two.json",
            "--print",
        ]
        .iter()
        .map(|text| text.to_string())
        .collect();
        let opts = parse_invoke_args(&argv).expect("the flags parse");
        assert_eq!(
            (opts.program_id.as_str(), opts.instruction.as_str()),
            ("Prog", "pay")
        );
        assert_eq!(opts.accounts, pairs(&[("publisher", "A")]));
        assert_eq!(
            opts.groups,
            pairs(&[("titles", "book:B,author:C"), ("titles", "book:D,author:E")])
        );
        assert_eq!(opts.remaining, ["F:ws"]);
        // A value keeps every `=` after the first.
        assert_eq!(opts.args_raw, pairs(&[("memo", "a=b")]));
        assert_eq!(opts.signers.len(), 2);
        assert!(opts.print && !opts.dry_run);

        assert_eq!(remaining_flags("Addr"), ("Addr", false, false));
        assert_eq!(remaining_flags("Addr:w"), ("Addr", true, false));
        assert_eq!(remaining_flags("Addr:s"), ("Addr", false, true));
        assert_eq!(remaining_flags("Addr:sw"), ("Addr", true, true));
        // A drive letter is not a flag.
        assert_eq!(
            remaining_flags("@C:\\keys\\a.json"),
            ("@C:\\keys\\a.json", false, false)
        );
        assert_eq!(
            remaining_flags("@C:\\keys\\a.json:w"),
            ("@C:\\keys\\a.json", true, false)
        );

        let error = parse_invoke_args(&argv[..3]).err().unwrap();
        assert_eq!(error, "`--account` requires `name=address`");
    }

    #[test]
    fn an_instruction_is_found_by_name_and_a_tag_two_rows_share_is_refused() {
        let program = read_manifest(PRESS).unwrap();
        assert_eq!(
            find_instruction(&program, "reprint").unwrap().name,
            "reprint"
        );
        assert_eq!(find_instruction(&program, "12").unwrap().name, "tally");
        let error = find_instruction(&program, "9").err().unwrap();
        assert_eq!(
            error,
            "2 instructions start with tag 9: pay, reprint. name the one to call"
        );
        let error = find_instruction(&program, "burn").err().unwrap();
        assert_eq!(
            error,
            "instruction `burn` not found in manifest. it has: pay, reprint, tally, mark"
        );
        assert_eq!(discriminator_label(&[9]), "tag 9");
        assert_eq!(discriminator_label(&[9, 200, 3]), "discriminator 0x09c803");
    }

    #[test]
    fn explain_matches_the_longest_discriminator_the_data_starts_with() {
        assert_eq!(
            lookup_instruction_by_data(PRESS, &[9, 201]).unwrap(),
            "reprint (discriminator 0x09c9) args=[] policy=- receipt=false"
        );
        let line = lookup_instruction_by_data(PRESS, &[9, 200, 3, 7, 0]).unwrap();
        assert!(
            line.starts_with("pay (discriminator 0x09c803) args=[round: 8B, cap: 9B"),
            "{line}"
        );
        // The row's keys are read as the manifest writes them.
        assert!(line.ends_with("policy=PRINT receipt=true"), "{line}");
        assert_eq!(
            lookup_instruction_by_data(PRESS, &[12, 1, 0, 0, 0]).unwrap(),
            "tally (tag 12) args=[delta: 4B, salt: 4B] policy=- receipt=false"
        );
        // The first byte alone names neither of the two that share it.
        assert_eq!(lookup_instruction_by_data(PRESS, &[9, 7]), None);
        assert_eq!(lookup_instruction_by_data(PRESS, &[]), None);

        // A manifest from before `discriminatorBytes`, with its keys in
        // snake case.
        let old = r#"{"instructions": [
            {"name": "sweep", "tag": 4, "policy_pack": "TREASURY", "receipt_expected": true}
        ]}"#;
        assert_eq!(
            lookup_instruction_by_data(old, &[4, 1]).unwrap(),
            "sweep (tag 4) args=[] policy=TREASURY receipt=true"
        );
    }

    #[test]
    fn a_crank_is_an_instruction_whose_capabilities_say_so() {
        let program = read_manifest(PRESS).unwrap();
        let names: Vec<&str> = cranks(&program).iter().map(|ix| ix.name).collect();
        assert_eq!(names, ["reprint"]);
    }

    #[test]
    fn a_policy_the_manifest_does_not_declare_is_refused() {
        // No policies in the manifest: nothing to check against.
        let program = read_manifest(PRESS).unwrap();
        assert_eq!(policy_precheck(&program, ix("pay")), Ok(()));

        let with = |policies: &str| {
            let json = PRESS.replacen(
                "\"layouts\": [],",
                &format!("\"layouts\": [], \"policies\": [{policies}],"),
                1,
            );
            let program = read_manifest(&json).expect("the manifest reads");
            let pay = find_instruction(&program, "pay").unwrap();
            policy_precheck(&program, pay)
        };
        assert_eq!(
            with(r#"{"name": "PRINT", "requirements": ["WritableAuthority", "SnapshotCommit"]}"#),
            Ok(())
        );
        let error = with(r#"{"name": "OTHER", "requirements": []}"#).unwrap_err();
        assert!(error.contains("references policy `PRINT`"), "{error}");
    }

    #[test]
    fn the_endpoint_is_printed_without_what_can_hold_a_key() {
        assert_eq!(
            endpoint_label("https://api.devnet.solana.com"),
            "https://api.devnet.solana.com"
        );
        assert_eq!(
            endpoint_label("https://rpc.example.com/?api-key=secret"),
            "https://rpc.example.com"
        );
        assert_eq!(
            endpoint_label("https://rpc.example.com/v2/secret"),
            "https://rpc.example.com"
        );
        assert_eq!(
            endpoint_label("https://user:secret@rpc.example.com:8899/x"),
            "https://rpc.example.com:8899"
        );
        assert_eq!(endpoint_label("localhost:8899"), "localhost:8899");
    }

    #[test]
    fn an_account_the_manifest_fixes_is_filled_in() {
        let manifest = r#"{"name":"till","version":"1","layouts":[],"instructions":[
            {"name":"open","tag":4,"args":[],"accounts":[
                {"name":"payer","signer":true,"writable":true},
                {"name":"vault","writable":true,"seeds":["b\"vault\"","system_program"]},
                {"name":"system_program","address":"11111111111111111111111111111111"}]}]}"#;
        let program = read_manifest(manifest).expect("the manifest reads");
        let open = find_instruction(&program, "open").expect("open is in the manifest");
        let input = CallInput {
            accounts: vec![("payer".to_string(), key(1))],
            ..CallInput::default()
        };
        let call = build_call(&program, open, &PROGRAM, &input).expect("the call builds");
        // The fixed address goes in first, so the vault it seeds derives.
        let (vault, _) =
            crate::rpc::find_program_address(&[b"vault", &[0u8; 32]], &PROGRAM).unwrap();
        assert_eq!(
            (call.metas[1].key, call.metas[1].origin),
            (vault, Origin::Seeds)
        );
        assert_eq!(
            (call.metas[2].key, call.metas[2].origin),
            ([0; 32], Origin::Fixed)
        );
        assert!(!call.metas[2].writable && !call.metas[2].signer);
        assert!(call.notes.is_empty(), "{:?}", call.notes);

        // Another address is sent as given, and the caller hears what the
        // program takes there.
        let input = CallInput {
            accounts: vec![
                ("payer".to_string(), key(1)),
                ("system_program".to_string(), key(9)),
            ],
            ..CallInput::default()
        };
        let call = build_call(&program, open, &PROGRAM, &input).expect("the call builds");
        assert_eq!(
            (call.metas[2].key, call.metas[2].origin),
            ([9; 32], Origin::Given)
        );
        assert_eq!(call.notes.len(), 1, "{:?}", call.notes);
        assert!(
            call.notes[0].contains("the program takes only 11111111111111111111111111111111 there"),
            "{:?}",
            call.notes
        );
    }

    #[test]
    fn an_account_a_group_fixes_is_filled_in_for_every_group() {
        // A print run: each job is its plate, and the hall every job is
        // printed in.
        const HALL: &str = "SysvarC1ock11111111111111111111111111111111";
        let manifest = r#"{"name":"shop","version":"1","layouts":[],"instructions":[
            {"name":"run","tag":2,"args":[],"accounts":[
                {"name":"printer","signer":true,"writable":true}],
             "remainingAccountsMax":6,
             "accountGroups":[
                {"name":"jobs","group":"Job","min":1,"max":3,"accounts":[
                    {"name":"plate","writable":true,"signer":false},
                    {"name":"hall","writable":false,"signer":false,
                     "address":"SysvarC1ock11111111111111111111111111111111"}]}]}]}"#;
        let program = read_manifest(manifest).expect("the manifest reads");
        let run = find_instruction(&program, "run").expect("run is in the manifest");
        let hall = crate::rpc::decode_pubkey(HALL).unwrap();
        let job = |entry: &[(&str, u8)]| {
            let entry: GroupEntry = entry
                .iter()
                .map(|(name, byte)| (name.to_string(), key(*byte)))
                .collect();
            ("jobs".to_string(), entry)
        };
        let build = |groups: Vec<(String, GroupEntry)>| {
            let input = CallInput {
                accounts: vec![("printer".to_string(), key(1))],
                groups,
                ..CallInput::default()
            };
            build_call(&program, run, &PROGRAM, &input)
        };

        // The plate is all a job names. The hall goes in after each one.
        let call = build(vec![job(&[("plate", 20)]), job(&[("plate", 30)])]).expect("two jobs");
        let jobs: Vec<(&str, [u8; 32], bool, Origin)> = call.metas[1..]
            .iter()
            .map(|meta| (meta.label.as_str(), meta.key, meta.writable, meta.origin))
            .collect();
        assert_eq!(
            jobs,
            [
                ("jobs[0].plate", [20; 32], true, Origin::Given),
                ("jobs[0].hall", hall, false, Origin::Fixed),
                ("jobs[1].plate", [30; 32], true, Origin::Given),
                ("jobs[1].hall", hall, false, Origin::Fixed),
            ]
        );
        assert!(call.notes.is_empty(), "{:?}", call.notes);

        // A hall that is given goes out as given, and the caller hears
        // which one the program takes.
        let call = build(vec![job(&[("plate", 20), ("hall", 9)])]).expect("one job");
        assert_eq!(
            (call.metas[2].key, call.metas[2].origin),
            ([9; 32], Origin::Given)
        );
        assert_eq!(call.notes.len(), 1, "{:?}", call.notes);
        assert!(
            call.notes[0].starts_with("--group jobs, group 1: `hall` is ")
                && call.notes[0].ends_with(&format!("the program takes only {HALL} there")),
            "{:?}",
            call.notes
        );

        // The plate is still the caller's to name.
        let error = build(vec![job(&[])]).err().unwrap();
        assert_eq!(error, "--group jobs, group 1: no `plate`");
    }

    /// A canal lock with every account a call can do without: a pilot who
    /// may sign, a log that is written when there is one, a pass at an
    /// address the chamber gives it, a toll seeded by the pilot and a berth
    /// seeded by the pass. The gauge is declared writable, and the write
    /// set of `fill` never touches it. The pennant of `hoist` has a seed
    /// the manifest cannot give, and `sluice` is a crank.
    const LOCK: &str = r#"{
      "name": "lock", "version": "0.1.0", "layouts": [],
      "instructions": [
        {
          "name": "fill", "tag": 2, "args": [],
          "accounts": [
            {"name": "keeper", "writable": false, "signer": true},
            {"name": "chamber", "writable": true, "signer": false},
            {"name": "pilot", "writable": false, "signer": true},
            {"name": "log", "writable": true, "signer": false},
            {"name": "pass", "writable": true, "signer": false,
             "seeds": ["b\"pass\"", "chamber"]},
            {"name": "toll", "writable": false, "signer": false,
             "seeds": ["b\"toll\"", "pilot"]},
            {"name": "berth", "writable": false, "signer": false,
             "seeds": ["b\"berth\"", "pass"]},
            {"name": "gauge", "writable": true, "signer": false}
          ],
          "strictWrites": true, "mutationComplete": true,
          "lamportAccounts": [3, 4],
          "writeRanges": [{"accountIndex": 1, "offset": 16, "size": 8}]
        },
        {
          "name": "hoist", "tag": 3, "args": [],
          "accounts": [
            {"name": "keeper", "writable": false, "signer": true},
            {"name": "pennant", "writable": false, "signer": false,
             "seeds": ["b\"pennant\"", "COLOUR.as_ref()"]}
          ]
        },
        {
          "name": "sluice", "tag": 4, "args": [], "capabilities": ["Crank"],
          "accounts": [
            {"name": "payer", "writable": true, "signer": true},
            {"name": "weir", "writable": true, "signer": false, "seeds": ["b\"weir\""]},
            {"name": "watch", "writable": false, "signer": true},
            {"name": "spill", "writable": true, "signer": false,
             "seeds": ["b\"spill\"", "watch"]}
          ],
          "strictWrites": true, "mutationComplete": true,
          "lamportAccounts": [0],
          "writeRanges": [{"accountIndex": 1, "offset": 16, "size": 8}]
        }
      ],
      "contexts": [
        {"name": "Fill", "instructions": ["fill"], "accounts": [
          {"name": "keeper", "kind": "Signer", "signer": true},
          {"name": "chamber", "kind": "HopperAccount", "writable": true},
          {"name": "pilot", "kind": "Signer", "signer": true, "optional": true},
          {"name": "log", "kind": "UncheckedAccount", "writable": true, "optional": true},
          {"name": "pass", "kind": "UncheckedAccount", "writable": true, "optional": true,
           "seeds": ["b\"pass\"", "chamber"]},
          {"name": "toll", "kind": "UncheckedAccount", "seeds": ["b\"toll\"", "pilot"]},
          {"name": "berth", "kind": "UncheckedAccount", "seeds": ["b\"berth\"", "pass"]},
          {"name": "gauge", "kind": "UncheckedAccount", "writable": true}
        ]},
        {"name": "Hoist", "instructions": ["hoist"], "accounts": [
          {"name": "keeper", "kind": "Signer", "signer": true},
          {"name": "pennant", "kind": "UncheckedAccount", "optional": true,
           "seeds": ["b\"pennant\"", "COLOUR.as_ref()"]}
        ]},
        {"name": "Sluice", "instructions": ["sluice"], "accounts": [
          {"name": "payer", "kind": "Signer", "signer": true, "writable": true},
          {"name": "weir", "kind": "HopperAccount", "writable": true,
           "seeds": ["b\"weir\""]},
          {"name": "watch", "kind": "Signer", "signer": true, "optional": true},
          {"name": "spill", "kind": "UncheckedAccount", "writable": true,
           "seeds": ["b\"spill\"", "watch"]}
        ]}
      ]
    }"#;

    fn canal() -> ProgramManifest {
        read_manifest(LOCK).expect("the lock's manifest reads")
    }

    /// Build one call of the lock from the addresses given and the
    /// accounts left out by name.
    fn lock_call(
        instruction: &str,
        given: &[(&str, [u8; 32])],
        left_out: &[&str],
    ) -> Result<BuiltCall, String> {
        let program = canal();
        let row = find_instruction(&program, instruction).expect("the instruction is there");
        let input = CallInput {
            accounts: given
                .iter()
                .map(|(name, key)| {
                    let key = GivenKey {
                        key: *key,
                        signs: false,
                    };
                    (name.to_string(), key)
                })
                .collect(),
            left_out: left_out.iter().map(|name| name.to_string()).collect(),
            ..CallInput::default()
        };
        build_call(&program, row, &PROGRAM, &input)
    }

    /// One account of a built call: address, writable, signer, origin.
    fn sent(call: &BuiltCall, label: &str) -> ([u8; 32], bool, bool, Origin) {
        let meta = call
            .metas
            .iter()
            .find(|meta| meta.label == label)
            .expect("the account is in the call");
        (meta.key, meta.writable, meta.signer, meta.origin)
    }

    fn found(seeds: &[&[u8]]) -> [u8; 32] {
        crate::rpc::find_program_address(seeds, &PROGRAM)
            .expect("the seeds have an address")
            .0
    }

    #[test]
    fn an_optional_account_nothing_is_said_of_is_left_out_or_found() {
        let error = lock_call("fill", &[("keeper", [1; 32]), ("chamber", [2; 32])], &[])
            .err()
            .unwrap();
        // The gauge is not optional, so it is still asked for.
        assert_eq!(error, "`fill` needs --account for: gauge");

        let given = [
            ("keeper", [1; 32]),
            ("chamber", [2; 32]),
            ("gauge", [6; 32]),
        ];
        let call = lock_call("fill", &given, &[]).expect("the call builds");
        // The pilot and the log have nothing to find them by: they are
        // the program's address, and they neither sign nor are written.
        assert_eq!(
            sent(&call, "pilot"),
            (PROGRAM, false, false, Origin::LeftOut)
        );
        assert_eq!(sent(&call, "log"), (PROGRAM, false, false, Origin::LeftOut));
        // The pass has seeds, so it is found and passed.
        let pass = found(&[b"pass", &[2; 32]]);
        assert_eq!(sent(&call, "pass"), (pass, true, false, Origin::Seeds));
        // With no pilot the program reads its own address in that slot,
        // and that is what seeds the toll.
        let toll = found(&[b"toll", &PROGRAM]);
        assert_eq!(sent(&call, "toll"), (toll, false, false, Origin::Seeds));
        let berth = found(&[b"berth", &pass]);
        assert_eq!(sent(&call, "berth"), (berth, false, false, Origin::Seeds));
        assert!(call.notes.is_empty(), "{:?}", call.notes);

        // Passed, each goes out with the flags its row declares.
        let all = [
            ("keeper", [1; 32]),
            ("chamber", [2; 32]),
            ("gauge", [6; 32]),
            ("pilot", [3; 32]),
            ("log", [4; 32]),
        ];
        let call = lock_call("fill", &all, &[]).expect("the call builds");
        assert_eq!(sent(&call, "pilot"), ([3; 32], false, true, Origin::Given));
        assert_eq!(sent(&call, "log"), ([4; 32], true, false, Origin::Given));
        let toll = found(&[b"toll", &[3; 32]]);
        assert_eq!(sent(&call, "toll"), (toll, false, false, Origin::Seeds));
    }

    #[test]
    fn none_leaves_an_optional_account_out_and_its_seed_is_the_program() {
        let given = [
            ("keeper", [1; 32]),
            ("chamber", [2; 32]),
            ("gauge", [6; 32]),
        ];
        let call = lock_call("fill", &given, &["pass", "pilot"]).expect("the call builds");
        assert_eq!(
            sent(&call, "pass"),
            (PROGRAM, false, false, Origin::LeftOut)
        );
        assert_eq!(
            sent(&call, "pilot"),
            (PROGRAM, false, false, Origin::LeftOut)
        );
        // The berth follows the slot, not the address the pass would have.
        let berth = found(&[b"berth", &PROGRAM]);
        assert_eq!(sent(&call, "berth"), (berth, false, false, Origin::Seeds));
        assert!(call.notes.is_empty(), "{:?}", call.notes);

        // The program's own address is the same account on the wire, so
        // an optional account given it is left out, with nothing to say.
        let with_program = [
            ("keeper", [1; 32]),
            ("chamber", [2; 32]),
            ("gauge", [6; 32]),
            ("pass", PROGRAM),
            ("pilot", PROGRAM),
        ];
        let same = lock_call("fill", &with_program, &[]).expect("the call builds");
        assert_eq!(same.metas, call.metas);
        assert!(same.notes.is_empty(), "{:?}", same.notes);

        // An account the program takes on every call cannot go.
        let no_chamber = [("keeper", [1; 32]), ("gauge", [6; 32])];
        let error = lock_call("fill", &no_chamber, &["chamber"]).err().unwrap();
        assert_eq!(
            error,
            "--account chamber=none: the manifest does not make `chamber` optional in `fill`"
        );
        let error = lock_call("fill", &given, &["toll"]).err().unwrap();
        assert_eq!(
            error,
            "--account toll=none: the manifest does not make `toll` optional in `fill`"
        );
        let error = lock_call("fill", &given, &["gauge"]).err().unwrap();
        assert_eq!(error, "--account gauge is given twice");
        let error = lock_call("fill", &given, &["lantern"]).err().unwrap();
        assert_eq!(error, "`fill` has no account `lantern`");
    }

    #[test]
    fn an_optional_account_with_a_seed_that_cannot_be_read_is_asked_for() {
        let keeper = [("keeper", [1; 32])];
        let error = lock_call("hoist", &keeper, &[]).err().unwrap();
        assert_eq!(
            error,
            "`hoist` needs --account for: pennant (its seed `COLOUR.as_ref()` is not one this command can read, and --account pennant=none leaves it out)"
        );
        let call = lock_call("hoist", &keeper, &["pennant"]).expect("the call builds");
        assert_eq!(
            sent(&call, "pennant"),
            (PROGRAM, false, false, Origin::LeftOut)
        );
        let call = lock_call("hoist", &[("keeper", [1; 32]), ("pennant", [5; 32])], &[])
            .expect("the call builds");
        assert_eq!(
            sent(&call, "pennant"),
            ([5; 32], false, false, Origin::Given)
        );
    }

    #[test]
    fn an_account_the_write_set_never_touches_goes_out_read_only() {
        let given = [
            ("keeper", [1; 32]),
            ("chamber", [2; 32]),
            ("gauge", [6; 32]),
            ("log", [4; 32]),
        ];
        let call = lock_call("fill", &given, &[]).expect("the call builds");
        // The chamber has a range and the log may take lamports.
        assert!(sent(&call, "chamber").1);
        assert!(sent(&call, "log").1);
        assert!(sent(&call, "pass").1);
        // The row says the gauge is writable. Nothing `fill` declares
        // writes it, and every generated client sends it read-only.
        let program = canal();
        let fill = find_instruction(&program, "fill").unwrap();
        assert!(fill.accounts[7].writable);
        assert_eq!(sent(&call, "gauge"), ([6; 32], false, false, Origin::Given));

        // A row with no proven write set keeps what it declares.
        let call = build_call(
            &press_program(),
            ix("tally"),
            &PROGRAM,
            &CallInput {
                accounts: vec![("press".to_string(), key(2))],
                args: pairs(&[("delta", "1"), ("salt", "0")]),
                ..CallInput::default()
            },
        )
        .expect("the call builds");
        assert!(call.metas[0].writable);
    }

    #[test]
    fn none_on_the_command_line_is_an_account_left_out() {
        let mut signers = Signers::default();
        let chamber = crate::rpc::encode_pubkey(&[2; 32]);
        let opts = InvokeOpts {
            accounts: pairs(&[("chamber", chamber.as_str()), ("pilot", "none")]),
            ..InvokeOpts::default()
        };
        let input = read_call_input(&opts, &mut signers).expect("the flags read");
        assert_eq!(input.accounts, [("chamber".to_string(), key(2))]);
        assert_eq!(input.left_out, ["pilot"]);
        assert!(signers.pairs.is_empty());
    }

    #[test]
    fn a_crank_leaves_out_what_it_can_do_without() {
        let program = canal().with_program_accounts(PROGRAM);
        let sluice = find_instruction(&program, "sluice").unwrap();
        let payer = [9; 32];
        let metas =
            crank_accounts(&program, sluice, LOCK, &PROGRAM, &payer).expect("the crank resolves");
        let sent: Vec<(&str, [u8; 32], bool, bool, Origin)> = metas
            .iter()
            .map(|meta| {
                (
                    meta.label.as_str(),
                    meta.key,
                    meta.writable,
                    meta.signer,
                    meta.origin,
                )
            })
            .collect();
        assert_eq!(
            sent,
            [
                ("payer", payer, true, true, Origin::Given),
                ("weir", found(&[b"weir"]), true, false, Origin::Seeds),
                // Nothing finds the watch, and the loop goes on without it.
                ("watch", PROGRAM, false, false, Origin::LeftOut),
                // Declared writable and never written.
                (
                    "spill",
                    found(&[b"spill", &PROGRAM]),
                    false,
                    false,
                    Origin::Seeds
                ),
            ]
        );
    }

    /// A mill whose manifest has address recipes: the miller's token
    /// account for the grain, a chute under the guild's program, and a
    /// stamp whose second seed is a constant the row only names. The bin's
    /// own seeds name the sack, which a recipe finds.
    const GRANARY: &str = r#"{
      "name": "granary", "version": "0.1.0", "layouts": [],
      "instructions": [
        {
          "name": "mill", "tag": 4, "discriminatorBytes": [4],
          "args": [{"name": "lot", "type": "u16", "size": 2}],
          "accounts": [
            {"name": "miller", "signer": true},
            {"name": "grain"},
            {"name": "bin", "writable": true, "seeds": ["b\"bin\"", "sack"]},
            {"name": "sack", "writable": true},
            {"name": "guild"},
            {"name": "chute", "writable": true},
            {"name": "stamp", "seeds": ["b\"stamp\"", "WARDEN.as_ref()"]}
          ]
        }
      ],
      "addressRecipes": {
        "schema": "hopper.address-recipes.v1",
        "entries": [
          {"instruction": "mill", "pda": {
            "role": "sack",
            "program": {"address": "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"},
            "seeds": [
              {"account": "miller"},
              {"address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"},
              {"account": "grain"}
            ]}},
          {"instruction": "mill", "pda": {
            "role": "chute",
            "program": {"account": "guild"},
            "seeds": [
              {"bytes": [99, 104, 117, 116, 101]},
              {"account": "miller"},
              {"argument": 0, "type": "u16", "endian": "be"}
            ]}},
          {"instruction": "mill", "pda": {
            "role": "stamp",
            "program": {"executingProgram": true},
            "seeds": [
              {"bytes": [115, 116, 97, 109, 112]},
              {"address": "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr"}
            ]}}
        ]
      }
    }"#;

    /// Build one call of the mill for lot 513 from the addresses given.
    fn mill_call(given: &[(&str, [u8; 32])]) -> Result<BuiltCall, String> {
        let program = read_manifest(GRANARY).expect("the granary's manifest reads");
        let row = find_instruction(&program, "mill").expect("the instruction is there");
        let input = CallInput {
            accounts: given
                .iter()
                .map(|(name, key)| {
                    let key = GivenKey {
                        key: *key,
                        signs: false,
                    };
                    (name.to_string(), key)
                })
                .collect(),
            args: pairs(&[("lot", "513")]),
            ..CallInput::default()
        };
        build_call(&program, row, &PROGRAM, &input)
    }

    #[test]
    fn an_account_an_address_recipe_places_is_found() {
        let token_accounts =
            crate::rpc::decode_pubkey("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL").unwrap();
        let token =
            crate::rpc::decode_pubkey("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA").unwrap();
        let warden =
            crate::rpc::decode_pubkey("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr").unwrap();
        let (miller, grain, guild) = ([1; 32], [2; 32], [3; 32]);
        let under = |seeds: &[&[u8]], program: &[u8; 32]| {
            crate::rpc::find_program_address(seeds, program)
                .expect("the seeds have an address")
                .0
        };
        let sack = under(&[&miller, &token, &grain], &token_accounts);
        let chute = under(&[b"chute", &miller, &513u16.to_be_bytes()], &guild);
        let stamp = found(&[b"stamp", &warden]);

        // The caller passes the three accounts nothing places.
        let call = mill_call(&[("miller", miller), ("grain", grain), ("guild", guild)])
            .expect("the call builds");
        let went: Vec<(&str, [u8; 32], bool, Origin)> = call
            .metas
            .iter()
            .map(|meta| (meta.label.as_str(), meta.key, meta.writable, meta.origin))
            .collect();
        assert_eq!(
            went,
            [
                ("miller", miller, false, Origin::Given),
                ("grain", grain, false, Origin::Given),
                // The row's own seeds, and one of them is the sack.
                ("bin", found(&[b"bin", &sack]), true, Origin::Seeds),
                ("sack", sack, true, Origin::Seeds),
                ("guild", guild, false, Origin::Given),
                ("chute", chute, true, Origin::Seeds),
                ("stamp", stamp, false, Origin::Seeds),
            ]
        );
        assert!(call.notes.is_empty());
        assert_eq!(call.data, [4, 1, 2]);

        // A recipe under another program waits for that program, and only
        // the program is asked for.
        let error = mill_call(&[("miller", miller), ("grain", grain)])
            .err()
            .unwrap();
        assert_eq!(error, "`mill` needs --account for: guild");
        let error = mill_call(&[("grain", grain), ("guild", guild)])
            .err()
            .unwrap();
        assert_eq!(error, "`mill` needs --account for: miller");

        // A sack the recipe does not find goes out as given, the caller
        // hears it, and the bin follows the sack that was sent.
        let other = [8; 32];
        let call = mill_call(&[
            ("miller", miller),
            ("grain", grain),
            ("guild", guild),
            ("sack", other),
        ])
        .expect("the call builds");
        assert_eq!(sent(&call, "sack"), (other, true, false, Origin::Given));
        assert_eq!(sent(&call, "bin").0, found(&[b"bin", &other]));
        assert_eq!(
            call.notes,
            [format!(
                "--account sack is {}, and its seeds derive {}",
                crate::rpc::encode_pubkey(&other),
                crate::rpc::encode_pubkey(&sack)
            )]
        );
    }
}
