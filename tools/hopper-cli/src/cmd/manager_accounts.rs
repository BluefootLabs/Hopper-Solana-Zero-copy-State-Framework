//! `hopper manager accounts list <program-id>` - enumerate every live
//! on-chain account for a Hopper program, grouped by declared layout.
//!
//! Workflow:
//!
//! 1. Fetch the program's application-provisioned legacy `MANIFEST_SEED` PDA.
//!    Hopper ships no generic publisher and this path does not discover
//!    Program Metadata.
//! 2. Read the manifest's `layouts` array. Each layout carries its
//!    discriminator byte and a byte-size field.
//! 3. Call `getProgramAccounts` with a `memcmp` filter on byte 0
//!    equalling the layout discriminator, paired with a `dataSize`
//!    filter when the layout is fixed-length. One RPC per layout
//!    keeps the individual response small and lets us stream results.
//! 4. Render a table of (layout, account count, top N addresses).
//!
//! Flags control verbosity (`--addresses N` to list up to N hits per
//! layout) and scope (`--only <layout>` to query just one).

use std::collections::BTreeMap;
use std::process;

pub fn cmd_manager_accounts(args: &[String]) {
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h") {
        print_usage();
        return;
    }
    match args[0].as_str() {
        "list" => cmd_list(&args[1..]),
        other => {
            eprintln!("unknown accounts subcommand: {other}");
            print_usage();
            process::exit(1);
        }
    }
}

fn print_usage() {
    eprintln!("Usage: hopper manager accounts <subcommand>");
    eprintln!();
    eprintln!("Subcommands:");
    eprintln!("  list <program-id> [options]   List live accounts grouped by layout");
    eprintln!();
    eprintln!("`list` options:");
    eprintln!("  --rpc <url>                   RPC endpoint (default: from config / env)");
    eprintln!("  --addresses <N>               Show up to N addresses per layout (default 5)");
    eprintln!("  --only <layout>               Query only one layout by name");
    eprintln!("  --json                        Emit raw JSON instead of a table");
}

fn cmd_list(args: &[String]) {
    let mut program_id: Option<String> = None;
    let mut rpc: Option<String> = None;
    let mut max_addresses: usize = 5;
    let mut only_layout: Option<String> = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rpc" => {
                i += 1;
                rpc = args.get(i).cloned();
            }
            "--addresses" => {
                i += 1;
                max_addresses = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(5);
            }
            "--only" => {
                i += 1;
                only_layout = args.get(i).cloned();
            }
            "--json" => json_out = true,
            other if !other.starts_with("--") && program_id.is_none() => {
                program_id = Some(other.to_string());
            }
            other => {
                eprintln!("unknown flag: {other}");
                print_usage();
                process::exit(1);
            }
        }
        i += 1;
    }
    let program_id = program_id.unwrap_or_else(|| {
        eprintln!("missing <program-id> arg");
        print_usage();
        process::exit(1);
    });
    let rpc_url = rpc.unwrap_or_else(|| crate::rpc::resolve_rpc_url(None));

    if let Err(e) = run_list(
        &rpc_url,
        &program_id,
        max_addresses,
        only_layout.as_deref(),
        json_out,
    ) {
        eprintln!("hopper manager accounts list failed: {e}");
        process::exit(1);
    }
}

fn run_list(
    rpc_url: &str,
    program_id: &str,
    max_addresses: usize,
    only_layout: Option<&str>,
    json_out: bool,
) -> Result<(), String> {
    // Fetch the manifest using the same helper invoke/explain use.
    let manifest_json = super::manager_invoke::try_fetch_manifest(rpc_url, program_id)
        .map_err(|e| format!("fetch manifest: {e}"))?;

    let layouts = parse_layouts(&manifest_json)?;
    if layouts.is_empty() {
        if json_out {
            println!("[]");
        } else {
            println!("program `{}` declares no layouts", program_id);
        }
        return Ok(());
    }

    // Query each layout. When `--only` is set, filter the driver list.
    let targets: Vec<&LayoutEntry> = layouts
        .iter()
        .filter(|l| only_layout.map(|n| n == l.name).unwrap_or(true))
        .collect();

    let mut results: BTreeMap<String, LayoutResult> = BTreeMap::new();
    for layout in &targets {
        let hits = get_program_accounts_by_identity(
            rpc_url,
            program_id,
            &layout.identity,
            layout.byte_size,
        )
        .map_err(|e| format!("getProgramAccounts({}): {e}", layout.name))?;
        results.insert(
            layout.name.clone(),
            LayoutResult {
                disc: layout.disc,
                byte_size: layout.byte_size,
                addresses: hits,
            },
        );
    }

    if json_out {
        render_json(&results);
    } else {
        render_table(&results, max_addresses);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Manifest parsing
// ---------------------------------------------------------------------------

struct LayoutEntry {
    name: String,
    disc: u8,
    /// The stored bytes that name this layout, as `memcmp` filters: an
    /// offset and the bytes expected there. Empty for a layout with no
    /// header and no final tag, which only its length selects.
    identity: Vec<(u64, Vec<u8>)>,
    byte_size: Option<u64>,
}

/// The discriminator every layout that declares seeds carries.
const SEEDED_DISC: u8 = hopper_schema::SEEDED_DISC;

/// The manifest's `layoutId`, sixteen hex digits.
fn layout_id(layout: &serde_json::Value) -> Option<[u8; 8]> {
    let hex = layout
        .get("layoutId")
        .or_else(|| layout.get("layout_id"))
        .and_then(|v| v.as_str())?;
    if hex.len() != 16 || !hex.is_ascii() {
        return None;
    }
    let mut id = [0u8; 8];
    for (index, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(id)
}

/// What an account of this layout stores that names it. The first field's
/// offset says which header leads the account, the same rule
/// `hopper_schema::LayoutManifest` reads.
fn stored_identity(layout: &serde_json::Value, disc: u8) -> Vec<(u64, Vec<u8>)> {
    let fields = layout.get("fields").and_then(|v| v.as_array());
    let offset_of = |field: &serde_json::Value| field.get("offset").and_then(|v| v.as_u64());
    let first_field = fields.and_then(|fields| fields.iter().filter_map(offset_of).min());
    let total = layout
        .get("totalSize")
        .or_else(|| layout.get("total_size"))
        .and_then(|v| v.as_u64());
    let id = layout_id(layout);
    let fingerprint_at = |offset: u64| id.map(|id| (offset, id.to_vec()));
    match first_field {
        // No header. A layout that stores its seeds closes with a tag made
        // from its fingerprint; any other is told by its length alone.
        Some(0) => {
            let last = fields.and_then(|fields| fields.iter().max_by_key(|field| offset_of(field)));
            let closes_with_tag = last
                .and_then(|field| field.get("name"))
                .and_then(|v| v.as_str())
                == Some("tag");
            match (disc == SEEDED_DISC && closes_with_tag, total, id) {
                (true, Some(total), Some(id)) if total > 0 => {
                    vec![(total - 1, vec![0x80 | (id[0] & 0x3f)])]
                }
                _ => Vec::new(),
            }
        }
        // The nine-byte header. Its first byte also holds the epoch, which
        // has two accepted values for an unseeded layout, so the
        // fingerprint after it is the filter.
        Some(9) => {
            let mut out = Vec::new();
            if disc == SEEDED_DISC {
                out.push((0, vec![disc]));
            }
            out.extend(fingerprint_at(1));
            out
        }
        Some(10) => [Some((0, vec![disc])), fingerprint_at(2)]
            .into_iter()
            .flatten()
            .collect(),
        Some(11) => [Some((0, vec![disc])), fingerprint_at(3)]
            .into_iter()
            .flatten()
            .collect(),
        // A compact layout, whose first field sits at offset 1, has no
        // fingerprint to match on. Under the wider headers the
        // discriminator names the layout unless it is the shared one.
        _ => {
            let mut out = vec![(0, vec![disc])];
            let compact = first_field == Some(1) || total.is_some_and(|size| size < 16);
            if disc == SEEDED_DISC && !compact {
                out.extend(fingerprint_at(4));
            }
            out
        }
    }
}

fn parse_layouts(manifest_json: &str) -> Result<Vec<LayoutEntry>, String> {
    let value: serde_json::Value =
        serde_json::from_str(manifest_json).map_err(|e| format!("parse manifest: {e}"))?;
    let arr = value
        .get("layouts")
        .and_then(|v| v.as_array())
        .ok_or("manifest has no `layouts` array")?;
    let mut out: Vec<LayoutEntry> = Vec::new();
    for layout in arr {
        let name = layout
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("(unnamed)")
            .to_string();
        let disc = layout
            .get("disc")
            .and_then(|v| v.as_u64())
            .and_then(|value| u8::try_from(value).ok())
            .ok_or_else(|| format!("layout `{name}` needs a u8 discriminator"))?;
        // Current manifests distinguish the minimum fixed prefix from the
        // variable tail. Filtering a dynamic account by totalSize would
        // silently exclude grown accounts. Legacy len is an exact length.
        let dynamic = layout
            .get("hasDynamicTail")
            .or_else(|| layout.get("has_dynamic_tail"))
            .and_then(|v| v.as_bool());
        let byte_size = if dynamic == Some(true) {
            None
        } else if dynamic == Some(false) {
            layout
                .get("totalSize")
                .or_else(|| layout.get("total_size"))
                .and_then(|v| v.as_u64())
                .or_else(|| layout.get("len").and_then(|v| v.as_u64()))
        } else {
            // Do not treat an ambiguous body size as an exact account size.
            layout.get("len").and_then(|v| v.as_u64())
        };
        out.push(LayoutEntry {
            name,
            disc,
            identity: stored_identity(layout, disc),
            byte_size,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// RPC
// ---------------------------------------------------------------------------

/// The `filters` array of a `getProgramAccounts` call, without its
/// brackets. `bytes` is base58, the encoding the RPC reads by default.
fn account_filters(identity: &[(u64, Vec<u8>)], data_size: Option<u64>) -> String {
    let mut filters: Vec<String> = identity
        .iter()
        .map(|(offset, bytes)| {
            format!(
                r#"{{"memcmp":{{"offset":{offset},"bytes":"{}"}}}}"#,
                bs58::encode(bytes).into_string()
            )
        })
        .collect();
    if let Some(size) = data_size {
        filters.push(format!(r#"{{"dataSize":{size}}}"#));
    }
    filters.join(",")
}

/// Call `getProgramAccounts` with one `memcmp` filter for each stored
/// byte run that names the layout and an optional `dataSize` filter.
/// Returns the list of matching account pubkeys. We deliberately do not
/// return data (base64 payloads balloon the response for minimal extra
/// value; users who want the bytes follow up with `hopper inspect`).
fn get_program_accounts_by_identity(
    rpc_url: &str,
    program_id: &str,
    identity: &[(u64, Vec<u8>)],
    data_size: Option<u64>,
) -> Result<Vec<String>, String> {
    let filters = account_filters(identity, data_size);
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"getProgramAccounts","params":["{program_id}",{{"encoding":"base64","commitment":"confirmed","dataSlice":{{"offset":0,"length":0}},"filters":[{filters}]}}]}}"#
    );
    let resp = ureq::post(rpc_url)
        .set("Content-Type", "application/json")
        .send_string(&body)
        .map_err(|e| format!("http: {e}"))?;
    let text = resp.into_string().map_err(|e| format!("read body: {e}"))?;

    let parsed: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("parse RPC response: {e}"))?;
    if let Some(err) = parsed.get("error") {
        return Err(format!("rpc error: {err}"));
    }
    let result = parsed
        .get("result")
        .and_then(|v| v.as_array())
        .ok_or("rpc response has no `result` array")?;
    let mut out: Vec<String> = Vec::with_capacity(result.len());
    for entry in result {
        if let Some(pk) = entry.get("pubkey").and_then(|v| v.as_str()) {
            out.push(pk.to_string());
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Render
// ---------------------------------------------------------------------------

struct LayoutResult {
    disc: u8,
    byte_size: Option<u64>,
    addresses: Vec<String>,
}

fn render_table(results: &BTreeMap<String, LayoutResult>, max_addresses: usize) {
    let name_w = results
        .keys()
        .map(|s| s.len())
        .chain(std::iter::once("layout".len()))
        .max()
        .unwrap_or(8);
    println!(
        "{:<name_w$}  {:>5}  {:>8}  {:>7}  sample addresses",
        "layout",
        "disc",
        "bytes",
        "count",
        name_w = name_w
    );
    println!(
        "{:-<name_w$}  {:-<5}  {:-<8}  {:-<7}  {:-<40}",
        "",
        "",
        "",
        "",
        "",
        name_w = name_w
    );
    for (name, r) in results {
        let size = r
            .byte_size
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".into());
        let count = r.addresses.len();
        let sample: Vec<&str> = r
            .addresses
            .iter()
            .take(max_addresses)
            .map(String::as_str)
            .collect();
        println!(
            "{:<name_w$}  {:>5}  {:>8}  {:>7}  {}",
            name,
            r.disc,
            size,
            count,
            sample.join(", "),
            name_w = name_w
        );
        if count > max_addresses {
            println!(
                "{:<name_w$}  {:>5}  {:>8}  {:>7}  (+{} more)",
                "",
                "",
                "",
                "",
                count - max_addresses,
                name_w = name_w
            );
        }
    }
}

fn render_json(results: &BTreeMap<String, LayoutResult>) {
    let mut out = serde_json::Map::new();
    for (name, r) in results {
        out.insert(
            name.clone(),
            serde_json::json!({
                "disc": r.disc,
                "byte_size": r.byte_size,
                "count": r.addresses.len(),
                "addresses": r.addresses,
            }),
        );
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::Value::Object(out))
            .unwrap_or_else(|_| "{}".into())
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_listing_filters_fixed_layouts_but_not_dynamic_tails() {
        let layouts = parse_layouts(
            r#"{"layouts":[
            {"name":"Fixed","disc":1,"totalSize":56,"hasDynamicTail":false},
            {"name":"Dynamic","disc":2,"totalSize":16,"hasDynamicTail":true},
            {"name":"Compact","disc":3,"total_size":9,"has_dynamic_tail":false},
            {"name":"Legacy","disc":4,"len":40},
            {"name":"Ambiguous","disc":5,"body_size":24}
        ]}"#,
        )
        .unwrap();
        assert_eq!(layouts[0].byte_size, Some(56));
        assert_eq!(layouts[1].byte_size, None);
        assert_eq!(layouts[2].byte_size, Some(9));
        assert_eq!(layouts[3].byte_size, Some(40));
        assert_eq!(layouts[4].byte_size, None);
        assert!(parse_layouts(r#"{"layouts":[{"name":"Invalid","disc":257}]}"#).is_err());
    }

    /// Each header form is selected by the bytes it stores, at the offset
    /// it stores them.
    #[test]
    fn account_listing_filters_on_what_each_layout_stores() {
        let layouts = parse_layouts(
            r#"{"layouts":[
            {"name":"Wide","disc":3,"version":1,"layoutId":"0102030405060708","totalSize":24,
             "hasDynamicTail":false,"fields":[{"name":"count","offset":16,"size":8}]},
            {"name":"WideSeeded","disc":93,"version":1,"layoutId":"1112131415161718","totalSize":57,
             "hasDynamicTail":false,"fields":[{"name":"count","offset":16,"size":8}]},
            {"name":"Nine","disc":2,"version":1,"layoutId":"2122232425262728","totalSize":17,
             "hasDynamicTail":false,"fields":[{"name":"count","offset":9,"size":8}]},
            {"name":"NineSeeded","disc":93,"version":1,"layoutId":"3132333435363738","totalSize":50,
             "hasDynamicTail":false,"fields":[{"name":"count","offset":9,"size":8}]},
            {"name":"Compact","disc":4,"version":1,"layoutId":"4142434445464748","totalSize":9,
             "hasDynamicTail":false,"fields":[{"name":"count","offset":1,"size":8}]},
            {"name":"Bound","disc":1,"version":1,"layoutId":"5152535455565758","totalSize":9,
             "hasDynamicTail":false,"fields":[{"name":"bump","offset":0,"size":1},
             {"name":"count","offset":1,"size":8}]},
            {"name":"Closed","disc":93,"version":1,"layoutId":"e162636465666768","totalSize":41,
             "hasDynamicTail":false,"fields":[{"name":"count","offset":0,"size":8},
             {"name":"authority","offset":8,"size":32},{"name":"tag","offset":40,"size":1}]}
        ]}"#,
        )
        .unwrap();
        let identity = |name: &str| {
            let layout = layouts.iter().find(|layout| layout.name == name).unwrap();
            (layout.identity.clone(), layout.byte_size)
        };
        let id = |first: u8| (0..8).map(|i| first + i).collect::<Vec<u8>>();
        assert_eq!(identity("Wide"), (vec![(0, vec![3])], Some(24)));
        assert_eq!(
            identity("WideSeeded"),
            (vec![(0, vec![93]), (4, id(0x11))], Some(57))
        );
        assert_eq!(identity("Nine"), (vec![(1, id(0x21))], Some(17)));
        assert_eq!(
            identity("NineSeeded"),
            (vec![(0, vec![93]), (1, id(0x31))], Some(50))
        );
        assert_eq!(identity("Compact"), (vec![(0, vec![4])], Some(9)));
        // Nothing stored names it: the length is the whole filter.
        assert_eq!(identity("Bound"), (Vec::new(), Some(9)));
        // 0x80 and the low six bits of the first fingerprint byte.
        assert_eq!(identity("Closed"), (vec![(40, vec![0xa1])], Some(41)));
        assert_eq!(
            account_filters(&identity("Closed").0, Some(41)),
            r#"{"memcmp":{"offset":40,"bytes":"3n"}},{"dataSize":41}"#
        );
        assert_eq!(account_filters(&[], Some(9)), r#"{"dataSize":9}"#);
    }
}
