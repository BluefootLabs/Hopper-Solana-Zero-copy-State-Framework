//! Names a client language keeps for itself.
//!
//! A program names its fields, arguments and accounts as Rust lets it, and
//! every generated client spells those names again in its own language.
//! `from` is a fine account name in Rust and a keyword in Python. `data` is
//! a fine field name anywhere, and it is also what a generated decoder
//! calls the bytes it reads.
//!
//! A client spells a name one of two ways:
//!
//! - as a **member**: a field of a struct, a property, a parameter passed
//!   by name. It sits in a declaration or behind a dot, so only the
//!   language's own words are in its way.
//! - as a **local**: a variable of a function the generator writes. That
//!   function's own variables are in its way too.
//!
//! A name with nothing in its way is written as it is, so the client of a
//! program with ordinary names is the text it always was. One that is in
//! the way gets the language's own escape where it has one (`r#type` in
//! Rust, `` `object` `` in Kotlin) and an underscore after it where it
//! does not (`from_`).
//!
//! A local is told its siblings, the other names bound in the same
//! function, and takes underscores until it is none of them: two locals
//! of one name would compile and decode the wrong bytes. A member is not:
//! a program with both `class` and `class_` in one struct gets two
//! members of one name, and the client's compiler names them.

extern crate alloc;

use alloc::format;
use alloc::string::String;

/// Every word Rust reserves in any edition. A raw identifier is legal in
/// all of them, so one table serves a client included from any crate.
const RUST_WORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// The words of [`RUST_WORDS`] that have no raw form.
const RUST_NEVER_RAW: &[&str] = &["crate", "self", "super"];

/// What the generated Rust functions call their own parameters and
/// variables, at the level a decoded field or a placed account is bound.
const RUST_LOCALS: &[&str] = &[
    "account_metas",
    "accounts",
    "args",
    "data",
    "group",
    "offset",
    "program_id",
    "remaining_accounts",
];

/// What the generated Rust module names at its top level whatever the
/// program is: what it imports, what it defines for itself, and the types
/// and traits of the standard prelude, which its text uses bare. A name
/// spelled from the program's that comes out as one of these takes an
/// underscore: see [`crate::roll`].
pub(crate) const RUST_KEPT: &[&str] = &[
    // Imported.
    "AccountMeta",
    "Instruction",
    "Pubkey",
    // The client's own.
    "COMPUTE_BUDGET_PROGRAM_ID",
    "ClientError",
    "HOPPER_HEADER_SIZE",
    "LAYOUT_ID_LENGTH",
    "LAYOUT_ID_OFFSET",
    "V1Limits",
    "read_layout_id",
    "set_compute_unit_limit_ix",
    "v1_limits",
    // The standard prelude.
    "AsMut",
    "AsRef",
    "Box",
    "Clone",
    "Copy",
    "Default",
    "DoubleEndedIterator",
    "Drop",
    "Eq",
    "ExactSizeIterator",
    "Extend",
    "Fn",
    "FnMut",
    "FnOnce",
    "From",
    "FromIterator",
    "Future",
    "Into",
    "IntoFuture",
    "IntoIterator",
    "Iterator",
    "Option",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Result",
    "Send",
    "Sized",
    "String",
    "Sync",
    "ToOwned",
    "ToString",
    "TryFrom",
    "TryInto",
    "Unpin",
    "Vec",
];

/// What the generated C header names whatever the program is. Each name
/// it spells from the program's starts `Hopper`, `HOPPER_` or `hopper_`,
/// so only the header's own names can be in the way: an instruction
/// called `client` wants `HOPPER_CLIENT_ACCOUNT_COUNT`, which is one of
/// the errors.
pub(crate) const C_KEPT: &[&str] = &[
    "HOPPER_CLIENT_ACCOUNT_COUNT",
    "HOPPER_CLIENT_ARGUMENT_TOO_LONG",
    "HOPPER_CLIENT_BUFFER_TOO_SMALL",
    "HOPPER_CLIENT_INVALID_UTF8",
    "HOPPER_CLIENT_LAYOUT_MISMATCH",
    "HOPPER_CLIENT_NO_ADDRESS",
    "HOPPER_CLIENT_OK",
    "HOPPER_CLIENT_RETURN_LENGTH",
    "HOPPER_CLIENT_TAG_MISMATCH",
    "HOPPER_CLIENT_UNSUPPORTED_ENCODING",
    "HOPPER_HEADER_SIZE",
    "HOPPER_LAYOUT_ID_LENGTH",
    "HOPPER_LAYOUT_ID_OFFSET",
    "HopperAccountMeta",
    "HopperClientError",
    "HopperPubkey",
    "hopper_assert_layout_id",
    "hopper_field_is_square",
    "hopper_field_mul",
    "hopper_field_reduce",
    "hopper_find_program_address",
    "hopper_on_curve",
    "hopper_read_le_u16",
    "hopper_read_le_u32",
    "hopper_read_le_u64",
    "hopper_sha256",
    "hopper_sha256_block",
    "hopper_utf8_valid",
    "hopper_write_le_u16",
    "hopper_write_le_u32",
    "hopper_write_le_u64",
];

/// What the generated Go file names whatever the program is, and the
/// packages it imports. Every name it spells from the program's starts
/// with a capital, so only the capitals here can be in the way: a layout
/// called `Instruction` wants the name of the type every builder returns.
pub(crate) const GO_KEPT: &[&str] = &[
    "AccountMeta",
    "ErrArgumentTooLong",
    "ErrBufferTooSmall",
    "ErrCompactSizeMismatch",
    "ErrDiscriminatorMismatch",
    "ErrInvalidString",
    "ErrTagMismatch",
    "HeaderSize",
    "Instruction",
    "LayoutIDLength",
    "LayoutIDOffset",
    "LayoutMismatchError",
    "Pubkey",
    "assertLayoutID",
    "big",
    "binary",
    "errors",
    "fmt",
    "findProgramAddress",
    "pdaCurveD",
    "pdaField",
    "pdaOnCurve",
    "readLayoutID",
    "sha256",
    "utf8",
];

/// The words of C through C23 and of C++ through C++23, since the header
/// is read by both, and the lowercase macros of headers a host program
/// commonly has above it: `stdbool.h`, `stddef.h`, `errno.h`, `stdio.h`,
/// the Windows headers, and GCC's own `unix` and `linux`.
const C_WORDS: &[&str] = &[
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "auto",
    "bitand",
    "bitor",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "char16_t",
    "char32_t",
    "char8_t",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "compl",
    "concept",
    "const",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "errno",
    "explicit",
    "export",
    "extern",
    "false",
    "far",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "interface",
    "linux",
    "long",
    "mutable",
    "namespace",
    "near",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "offsetof",
    "operator",
    "or",
    "or_eq",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "requires",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "small",
    "static",
    "static_assert",
    "static_cast",
    "stderr",
    "stdin",
    "stdout",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "typeof",
    "typeof_unqual",
    "union",
    "unix",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "wchar_t",
    "while",
    "xor",
    "xor_eq",
];

/// Python's keywords. `match`, `case` and `type` are keywords only where
/// a statement starts, and are names everywhere a client writes one.
const PYTHON_WORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
    "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with", "yield",
];

/// What a generated dataclass defines beside its fields.
const PYTHON_CLASS_MEMBERS: &[&str] = &["decode"];

/// What the generated Python module binds at its top level whatever the
/// program is, and the words of Python its text uses bare that a class
/// can be called: `True`, `False`, `None` and the exceptions it raises.
/// Python takes a second binding of a name without a word, so a class
/// spelled as one of these would replace it: see [`crate::roll`].
pub(crate) const PYTHON_KEPT: &[&str] = &[
    // Imported.
    "ClassVar",
    "_hopper_builtins",
    "_hopper_hashlib",
    "dataclass",
    "struct",
    // The module's own.
    "DISCRIMINATORS",
    "EVENT_DECODERS",
    "HEADER_LEN",
    "HopperHeader",
    "LAYOUT_ID_LENGTH",
    "LAYOUT_ID_OFFSET",
    "_HOPPER_BASE58",
    "_HOPPER_D",
    "_HOPPER_P",
    "_hopper_address_bytes",
    "_hopper_on_curve",
    "_hopper_passed_as",
    "_hopper_seed_account",
    "account_metas",
    "assert_layout_id",
    "find_account",
    "find_program_address",
    // Python's.
    "False",
    "KeyError",
    "None",
    "True",
    "ValueError",
];

/// What a generated `decode` reads before and between its fields: its
/// parameters, the module it unpacks with and the builtins it calls. A
/// local of one of these names would make the name local to the whole
/// function, and the first read of it would fail.
const PYTHON_LOCALS: &[&str] = &[
    "actual_id",
    "bool",
    "buf",
    "bytes",
    "cls",
    "int",
    "len",
    "struct",
];

/// Kotlin's hard keywords. The soft ones and the modifiers are names
/// wherever a client writes one.
const KOTLIN_WORDS: &[&str] = &[
    "as",
    "break",
    "class",
    "continue",
    "do",
    "else",
    "false",
    "for",
    "fun",
    "if",
    "in",
    "interface",
    "is",
    "null",
    "object",
    "package",
    "return",
    "super",
    "this",
    "throw",
    "true",
    "try",
    "typealias",
    "typeof",
    "val",
    "var",
    "when",
    "while",
];

/// What the four generated Kotlin files name whatever the program is,
/// and the types their text uses bare: the ones they import and the ones
/// Kotlin gives every file. The files are one package, and a class of
/// the package comes before Kotlin's own of its name, so a layout called
/// `String` would be the type of every `String` the files write: see
/// [`crate::roll`].
pub(crate) const KOTLIN_KEPT: &[&str] = &[
    // Imported.
    "AccountMeta",
    "BaseInstruction",
    "ByteBuffer",
    "ByteOrder",
    "Instruction",
    "PublicKey",
    // The package's own.
    "AccountEncoding",
    "COMPACT_BODY_OFFSET",
    "Discriminators",
    "HEADER_SIZE",
    "HopperHeader",
    "LAYOUT_ID_LENGTH",
    "LAYOUT_ID_OFFSET",
    "LayoutIdentity",
    "LayoutMismatchException",
    "TYPES_HEADER_SIZE",
    "TYPES_LAYOUT_ID_LENGTH",
    "TYPES_LAYOUT_ID_OFFSET",
    "assertCompactLayout",
    "assertLayoutId",
    "decodeHeader",
    "layoutFingerprint",
    // Kotlin's.
    "Boolean",
    "Byte",
    "ByteArray",
    "Charsets",
    "Int",
    "List",
    "Long",
    "RuntimeException",
    "Short",
    "String",
    "StringBuilder",
    "UByte",
    "UInt",
    "ULong",
    "UShort",
];

/// What the generated Kotlin functions call their own parameters,
/// variables and lambda parameters.
const KOTLIN_LOCALS: &[&str] = &[
    "accounts",
    "args",
    "data",
    "element",
    "group",
    "index",
    "keys",
    "offset",
    "present",
    "programId",
    "remainingAccounts",
];

/// What TypeScript and its runtime give every module, of the names the
/// generated clients write bare. A type of the module comes before the
/// global of its name, so a layout called `Promise` would be what every
/// `Promise<..>` the client writes means.
macro_rules! typescript_globals {
    ($($own:literal),* $(,)?) => {
        &[
            $($own,)*
            // TypeScript's.
            "Array",
            "BigInt",
            "DataView",
            "Error",
            "Map",
            "Math",
            "Number",
            "Object",
            "Omit",
            "Parameters",
            "Partial",
            "Pick",
            "Promise",
            "RangeError",
            "Readonly",
            "Record",
            "ReturnType",
            "Set",
            "String",
            "TextEncoder",
            "Uint8Array",
        ]
    };
}

/// What the generated web3.js modules name whatever the program is.
/// `index.ts` exports the names of `types.ts`, `accounts.ts`,
/// `instructions.ts` and `events.ts` from one place, beside two of its
/// own and the ones it takes from `transactions.ts`, so the modules are
/// one list of names: see [`crate::roll`]. What the index imports or
/// declares and does not export is no part of that list.
pub(crate) const TYPESCRIPT_KEPT: &[&str] = typescript_globals![
    // Imported by the four modules.
    "AccountMeta",
    "Buffer",
    "PublicKey",
    "TransactionInstruction",
    // The four modules' own.
    "AccountEncoding",
    "COMPACT_BODY_OFFSET",
    "Discriminators",
    "HEADER_SIZE",
    "HOPPER_TOUCH_MAP_MAGIC",
    "HOPPER_TOUCH_MAP_VERSION",
    "HopperHeader",
    "HopperTouchMap",
    "HopperTouchRecord",
    "LAYOUT_ID_LENGTH",
    "LAYOUT_ID_OFFSET",
    "LayoutIdentity",
    "ProgramErrors",
    "V1Limits",
    "assertCompactLayout",
    "assertLayoutId",
    "buildAccountPlans",
    "decodeHeader",
    "decodeHopperTouchMap",
    "describeError",
    "layoutFingerprint",
    "v1Limits",
    // What `index.ts` exports of its own and from `transactions.ts`, and
    // the name it gives `intents.ts` as a whole.
    "hopperIntents",
    "TransactionPlanRequest",
    "compareTransactionPlans",
    "AccountFactBinding",
    "AccountFactBodyLayout",
    "AccountFactExpectation",
    "AccountFactStep",
    "AccountFactTree",
    "AccountFactTreeBinding",
    "TransactionScheduleInput",
    "bindAccountFact",
    "findAccountFact",
    "linkAccountFacts",
    "planAccountTable",
    "scheduleTransactions",
];

/// What the generated Kit client names whatever the program is. It is
/// one file.
pub(crate) const KIT_KEPT: &[&str] = typescript_globals![
    // Imported.
    "AccountMeta",
    "AccountRole",
    "Address",
    "Blockhash",
    "FetchAccountConfig",
    "FetchAccountsConfig",
    "GetAccountInfoApi",
    "GetMultipleAccountsApi",
    "Instruction",
    "MaybeEncodedAccount",
    "Rpc",
    "SolanaRpcApi",
    "TransactionSigner",
    "address",
    "appendTransactionMessageInstructions",
    "compileTransaction",
    "createTransactionMessage",
    "fetchEncodedAccount",
    "fetchEncodedAccounts",
    "getAddressDecoder",
    "getAddressEncoder",
    "getBase64EncodedWireTransaction",
    "getCompiledTransactionMessageDecoder",
    "getProgramDerivedAddress",
    "getTransactionEncoder",
    "setTransactionMessageConfig",
    "setTransactionMessageFeePayer",
    "setTransactionMessageFeePayerSigner",
    "setTransactionMessageLifetimeUsingBlockhash",
    // The client's own.
    "AccountEncoding",
    "COMPACT_BODY_OFFSET",
    "Grant",
    "HEADER_SIZE",
    "KitAccountInput",
    "KitPdaOperand",
    "KitPdaRecipe",
    "LAYOUT_ID_LENGTH",
    "LAYOUT_ID_OFFSET",
    "LayoutIdentity",
    "V1EstimateOptions",
    "V1Lifetime",
    "V1PlanRequest",
    "V1ResourceConfig",
    "assertCompactLayout",
    "assertLayoutId",
    "checkedConfig",
    "checkedMargin",
    "compareV1TransactionPlans",
    "createV1Message",
    "decodeOwnedKitAccount",
    "encodeKitAddress",
    "fetchKitAccount",
    "fetchKitAccounts",
    "fetchMaybeKitAccount",
    "kitAccountMeta",
    "kitIntegerSeed",
    "layoutFingerprint",
    "measuredResource",
    "prepareEstimatedV1Transaction",
    "prepareV1Transaction",
    "resolveKitAccounts",
    "sizeV1ResourceLimits",
    "strictlyFewerGrants",
];

/// The words a module in strict mode cannot bind. A property may be any
/// of them, so a TypeScript member is never escaped.
const TYPESCRIPT_WORDS: &[&str] = &[
    "arguments",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "eval",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// What the generated TypeScript functions call their own parameters and
/// variables: the builders, and the wrappers that resolve addresses
/// before they call one.
const TYPESCRIPT_LOCALS: &[&str] = &[
    "accounts",
    "args",
    "data",
    "group",
    "groups",
    "inputAccounts",
    "keys",
    "offset",
    "optionalMeta",
    "own",
    "programId",
    "remainingAccounts",
    "remainingSnapshot",
    "resolved",
    "snapshot",
    "value",
    "view",
];

fn listed(words: &[&str], name: &str) -> bool {
    words.contains(&name)
}

/// `name` with an underscore after it.
fn underscored(name: &str) -> String {
    format!("{name}_")
}

/// `name` with underscores after it until it is none of `siblings`.
fn set_apart(name: &str, siblings: &[String]) -> String {
    let mut out = underscored(name);
    while siblings.contains(&out) {
        out.push('_');
    }
    out
}

/// A member of generated Rust: a struct field, and the same field behind
/// a dot or in a struct literal. `name` is in snake case.
pub(crate) fn rust_member(name: &str) -> String {
    if listed(RUST_NEVER_RAW, name) {
        underscored(name)
    } else if listed(RUST_WORDS, name) {
        format!("r#{name}")
    } else {
        String::from(name)
    }
}

/// A local of a generated Rust function, among `siblings`: the snake-case
/// names of everything else the function binds for the program.
///
/// A keyword is spelled as the member is, so a struct literal can still
/// name the two at once.
pub(crate) fn rust_local(name: &str, siblings: &[String]) -> String {
    if listed(RUST_LOCALS, name) {
        set_apart(name, siblings)
    } else {
        rust_member(name)
    }
}

/// A member of the generated C header: a field of a struct. `name` is in
/// snake case. The header binds no local to a program's name.
pub(crate) fn c_member(name: &str) -> String {
    if listed(C_WORDS, name) {
        underscored(name)
    } else {
        String::from(name)
    }
}

/// A parameter of a generated Python function, which a caller may pass
/// by name. `name` is in snake case.
pub(crate) fn python_parameter(name: &str) -> String {
    if listed(PYTHON_WORDS, name) {
        underscored(name)
    } else {
        String::from(name)
    }
}

/// A field of a generated Python dataclass.
pub(crate) fn python_field(name: &str) -> String {
    if listed(PYTHON_CLASS_MEMBERS, name) {
        underscored(name)
    } else {
        python_parameter(name)
    }
}

/// A local of a generated Python `decode`, among `siblings`: the
/// snake-case names of the other fields it reads.
pub(crate) fn python_local(name: &str, siblings: &[String]) -> String {
    if listed(PYTHON_WORDS, name) || listed(PYTHON_LOCALS, name) {
        set_apart(name, siblings)
    } else {
        String::from(name)
    }
}

/// A member of generated Kotlin: a property of a data class, and the same
/// property behind a dot or as a named argument. `name` is in camel case.
pub(crate) fn kotlin_member(name: &str) -> String {
    if listed(KOTLIN_WORDS, name) {
        format!("`{name}`")
    } else {
        String::from(name)
    }
}

/// A local of a generated Kotlin function, among `siblings`: the
/// camel-case names of everything else the function binds for the
/// program.
pub(crate) fn kotlin_local(name: &str, siblings: &[String]) -> String {
    if listed(KOTLIN_LOCALS, name) {
        set_apart(name, siblings)
    } else {
        kotlin_member(name)
    }
}

/// A local of a generated TypeScript builder, among `siblings`: the
/// camel-case names of everything else the builder binds for the program.
pub(crate) fn typescript_local(name: &str, siblings: &[String]) -> String {
    if listed(TYPESCRIPT_WORDS, name) || listed(TYPESCRIPT_LOCALS, name) {
        set_apart(name, siblings)
    } else {
        String::from(name)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::string::ToString;
    use std::vec;
    use std::vec::Vec;

    const TABLES: &[(&str, &[&str])] = &[
        ("Rust words", RUST_WORDS),
        ("Rust locals", RUST_LOCALS),
        ("C words", C_WORDS),
        ("Python words", PYTHON_WORDS),
        ("Python locals", PYTHON_LOCALS),
        ("Kotlin words", KOTLIN_WORDS),
        ("Kotlin locals", KOTLIN_LOCALS),
        ("TypeScript words", TYPESCRIPT_WORDS),
        ("TypeScript locals", TYPESCRIPT_LOCALS),
    ];

    #[test]
    fn every_table_is_in_order_and_names_a_word_once() {
        for (table, words) in TABLES {
            for pair in words.windows(2) {
                assert!(
                    pair[0] < pair[1],
                    "{table}: `{}` is not before `{}`",
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    #[test]
    fn no_listed_word_ends_in_an_underscore() {
        // An escape adds underscores, so two escaped names are never one
        // name: they would have to differ only in underscores they end
        // with, and no table holds such a word.
        for (table, words) in TABLES {
            for word in *words {
                assert!(!word.ends_with('_'), "{table}: `{word}`");
            }
        }
    }

    #[test]
    fn an_ordinary_name_is_written_as_it_is() {
        let none: Vec<String> = Vec::new();
        for name in ["amount", "authority", "vault", "bump", "mint", "owner"] {
            assert_eq!(rust_member(name), name);
            assert_eq!(rust_local(name, &none), name);
            assert_eq!(c_member(name), name);
            assert_eq!(python_parameter(name), name);
            assert_eq!(python_field(name), name);
            assert_eq!(python_local(name, &none), name);
            assert_eq!(kotlin_member(name), name);
            assert_eq!(kotlin_local(name, &none), name);
            assert_eq!(typescript_local(name, &none), name);
        }
    }

    #[test]
    fn a_keyword_takes_the_escape_of_its_language() {
        assert_eq!(rust_member("type"), "r#type");
        assert_eq!(rust_member("self"), "self_");
        assert_eq!(rust_member("crate"), "crate_");
        assert_eq!(rust_member("super"), "super_");
        assert_eq!(c_member("register"), "register_");
        assert_eq!(c_member("class"), "class_");
        assert_eq!(c_member("bool"), "bool_");
        assert_eq!(python_parameter("from"), "from_");
        assert_eq!(python_field("lambda"), "lambda_");
        assert_eq!(kotlin_member("object"), "`object`");
        assert_eq!(kotlin_member("when"), "`when`");
    }

    #[test]
    fn a_word_of_another_language_is_left_alone() {
        // `from` is Python's, `object` Kotlin's, `register` C's.
        assert_eq!(rust_member("from"), "from");
        assert_eq!(rust_member("object"), "object");
        assert_eq!(c_member("from"), "from");
        assert_eq!(python_parameter("register"), "register");
        assert_eq!(python_parameter("match"), "match");
        assert_eq!(kotlin_member("from"), "from");
        assert_eq!(kotlin_member("data"), "data");
    }

    #[test]
    fn a_local_keeps_clear_of_the_function_around_it() {
        let none: Vec<String> = Vec::new();
        assert_eq!(rust_local("data", &none), "data_");
        assert_eq!(rust_local("offset", &none), "offset_");
        assert_eq!(rust_local("type", &none), "r#type");
        assert_eq!(python_local("buf", &none), "buf_");
        assert_eq!(python_local("len", &none), "len_");
        assert_eq!(python_local("from", &none), "from_");
        assert_eq!(kotlin_local("data", &none), "data_");
        assert_eq!(kotlin_local("programId", &none), "programId_");
        assert_eq!(kotlin_local("object", &none), "`object`");
        assert_eq!(typescript_local("view", &none), "view_");
        assert_eq!(typescript_local("switch", &none), "switch_");
    }

    #[test]
    fn a_dataclass_field_keeps_clear_of_decode() {
        assert_eq!(python_field("decode"), "decode_");
        assert_eq!(python_parameter("decode"), "decode");
    }

    #[test]
    fn a_local_is_never_one_of_its_siblings() {
        let siblings = vec![
            "data".to_string(),
            "data_".to_string(),
            "data__".to_string(),
        ];
        assert_eq!(rust_local("data", &siblings), "data___");
        assert_eq!(rust_local("data_", &siblings), "data_");
        assert_eq!(python_local("buf", &["buf_".to_string()]), "buf__");
        assert_eq!(kotlin_local("keys", &["keys_".to_string()]), "keys__");
        assert_eq!(typescript_local("view", &["view_".to_string()]), "view__");
    }
}
