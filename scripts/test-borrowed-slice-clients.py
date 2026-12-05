#!/usr/bin/env python3
"""Compile and execute generated batch clients against independent wire bytes.

Requires a local TypeScript installation and @solana/web3.js package. Output
must be a fresh ignored target/ directory. Rust uses the real SDK instruction
and pubkey crates behind a local facade matching the generator's imports.
"""
from pathlib import Path
import argparse
import json
import os
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', required=True, type=Path)
    parser.add_argument('--typescript', required=True, type=Path)
    parser.add_argument('--web3', required=True, type=Path)
    parser.add_argument('--target-dir', type=Path, help='Cargo build cache for generated-client checks')
    parser.add_argument('--cc', help='also run the wire fixture with this C compiler')
    parser.add_argument('--go', help='also run the wire fixture with this Go compiler')
    parser.add_argument('--kotlinc', help='Kotlin compiler for the sol4k wire check')
    parser.add_argument('--sol4k-classpath', help='sol4k and its dependencies for the Kotlin wire check')
    parser.add_argument('--java', default='java', help='JVM for the compiled Kotlin wire check')
    args = parser.parse_args()
    if bool(args.kotlinc) != bool(args.sol4k_classpath):
        parser.error('--kotlinc and --sol4k-classpath go together')
    out = args.out.resolve()
    if not out.is_relative_to(ROOT / 'target') or out.exists():
        raise RuntimeError('use a fresh ignored target/ directory')
    out.mkdir(parents=True)
    env = os.environ.copy()
    if args.target_dir:
        env['CARGO_TARGET_DIR'] = str(args.target_dir.resolve())
    env['HOPPER_SLICE_CLIENT_OUT'] = str(out)
    commands = []

    def run(command):
        log = out / f'check-{len(commands)}.log'
        with log.open('wb') as stream:
            code = subprocess.run(command, cwd=ROOT, env=env, stdout=stream, stderr=subprocess.STDOUT).returncode
        commands.append({'command': command, 'exitCode': code, 'log': log.name})
        if code:
            raise RuntimeError(f'client validation failed; inspect {log}')

    run(['cargo', 'test', '-p', 'hopper-lang', '--test', 'borrowed_slices', '--features', 'proc-macros', '--locked', '--offline', '-j', '1'])
    (out / 'Cargo.toml').write_text('''[package]
name = "hopper-borrowed-slice-client-check"
version = "0.0.0"
edition = "2021"
[workspace]
[dependencies]
solana-instruction = "=3.4.0"
solana-pubkey = { version = "=4.2.1", features = ["curve25519"] }
[lib]
path = "check.rs"
''', encoding='utf-8')
    (out / 'check.rs').write_text(r'''
extern crate self as solana_program;
pub mod instruction { pub use solana_instruction::*; }
pub mod pubkey { pub use solana_pubkey::*; }
#[path = "client.rs"] mod client;
#[cfg(test)] mod tests {
    use super::{client::*, pubkey::Pubkey};
    #[test] fn wire_contract_and_bounds() {
        let fixed = [1,254,0,127,31,32,128,254,1,2];
        assert_eq!(encode_fixed_nonce_data(&FixedNonceArgs { nonce: 513 }), fixed);
        assert_eq!(decode_fixed_nonce_args(&fixed).unwrap().nonce, 513);
        let dynamic = [1,254,0,127,31,32,128,255,2,0,42,99,2,0,111,107];
        let bytes = BytesArgs { bytes: vec![42, 99], note: "ok".into() };
        assert_eq!(encode_bytes_data(&bytes).unwrap(), dynamic);
        assert_eq!(decode_bytes_args(&dynamic).unwrap().bytes, bytes.bytes);
        assert!(decode_fixed_nonce_args(&dynamic).is_err());
        assert!(decode_bytes_args(&fixed).is_err());
        for end in 0..8 { assert!(decode_bytes_args(&dynamic[..end]).is_err()); }
        let mut first = [0; 10]; first[0..2].copy_from_slice(&[1, 1]); first[2..].copy_from_slice(&42u64.to_le_bytes());
        let mut second = [0; 10]; second[0..2].copy_from_slice(&[1, 7]); second[2..].copy_from_slice(&99u64.to_le_bytes());
        let args = SubmitArgs { orders: vec![first, second], nonce: 513 };
        let mut expected = vec![0, 2, 0]; expected.extend_from_slice(&first); expected.extend_from_slice(&second); expected.extend_from_slice(&[1, 2]);
        assert_eq!(encode_submit_data(&args).unwrap(), expected);
        let decoded = decode_submit_args(&expected).unwrap(); assert_eq!(decoded.orders, args.orders); assert_eq!(decoded.nonce, 513);
        for end in 0..expected.len() { assert!(decode_submit_args(&expected[..end]).is_err()); }
        let mut extra = expected.clone(); extra.push(0); assert!(decode_submit_args(&extra).is_err());
        let mut excessive = args.clone(); excessive.orders.resize(5, first); assert!(encode_submit_data(&excessive).is_err());
        excessive.orders.clear(); assert_eq!(encode_submit_data(&excessive).unwrap(), [0,0,0,1,2]);
        excessive.orders.resize(4, first); assert_eq!(decode_submit_args(&encode_submit_data(&excessive).unwrap()).unwrap().orders.len(), 4);
        for count in [3u16, 5, 65535] { let mut bad = expected.clone(); bad[1..3].copy_from_slice(&count.to_le_bytes()); assert!(decode_submit_args(&bad).is_err()); }
        let program = Pubkey::new_from_array([9;32]); let authority = Pubkey::new_from_array([8;32]);
        let with_ticket = fixed_nonce_ix(&program, &FixedNonceAccounts { authority }, &FixedNonceArgs { nonce: 513 });
        assert_eq!(with_ticket.accounts[1].pubkey.to_string(), "F4LuPk6qNxetWSjwpqmr6KXhNjqxTHDj15JMHGGo58gv");
        let ix = submit_ix(&program, &SubmitAccounts { authority }, &args).unwrap();
        assert_eq!(ix.data, expected); assert_eq!(ix.program_id, program); assert_eq!(ix.accounts[0].pubkey, authority); assert!(ix.accounts[0].is_signer); assert!(!ix.accounts[0].is_writable);
        assert_eq!(decode_bytes_args(&dynamic).unwrap().note, "ok");
        let mut malformed = dynamic;
        *malformed.last_mut().unwrap() = 255;
        assert!(decode_bytes_args(&malformed).is_err());
        assert!(encode_bytes_data(&BytesArgs { bytes: vec![], note: "é".repeat(9) }).is_err());
        // A fixed argument, then the rest of the data with no count.
        let attach = AttachArgs { nonce: 513, body: vec![9, 0, 255] };
        assert_eq!(encode_attach_data(&attach).unwrap(), [3, 1, 2, 9, 0, 255]);
        let decoded = decode_attach_args(&[3, 1, 2, 9, 0, 255]).unwrap();
        assert_eq!((decoded.nonce, &decoded.body), (513, &attach.body));
        assert_eq!(encode_attach_data(&AttachArgs { nonce: 513, body: vec![] }).unwrap(), [3, 1, 2]);
        assert!(decode_attach_args(&[3, 1, 2]).unwrap().body.is_empty());
        assert!(decode_attach_args(&[3, 1]).is_err());
        assert_eq!(encode_attach_data(&AttachArgs { nonce: 1, body: vec![7; 300] }).unwrap().len(), 303);
        assert_eq!(attach_ix(&program, &AttachAccounts { authority }, &attach).unwrap().data, [3, 1, 2, 9, 0, 255]);
        // Vectors that spell their element: each a Vec of the element's own type.
        let tally = TallyArgs { weights: vec![1, u64::MAX], deltas: vec![-2, i32::MAX], flags: vec![true, false, true], members: vec![authority, program], totals: vec![1u128 << 100], steps: vec![513, 7], nudges: vec![-1, 127] };
        let mut wire = vec![4, 2,0, 1,0,0,0,0,0,0,0, 255,255,255,255,255,255,255,255, 2,0, 254,255,255,255, 255,255,255,127, 3,0, 1,0,1, 2,0];
        wire.extend_from_slice(&[8; 32]); wire.extend_from_slice(&[9; 32]);
        wire.extend_from_slice(&[1,0, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 2,0, 1,2, 7,0, 2,0, 255,127]);
        assert_eq!(encode_tally_data(&tally).unwrap(), wire);
        let read = decode_tally_args(&wire).unwrap();
        assert_eq!((&read.weights, &read.deltas, &read.flags), (&tally.weights, &tally.deltas, &tally.flags));
        assert_eq!((&read.members, &read.totals, &read.steps), (&tally.members, &tally.totals, &tally.steps));
        assert_eq!(read.nudges, tally.nudges);
        for end in 0..wire.len() { assert!(decode_tally_args(&wire[..end]).is_err()); }
        let mut crowded = tally.clone(); crowded.weights = vec![0; 4]; assert!(encode_tally_data(&crowded).is_err());
        assert_eq!(tally_ix(&program, &TallyAccounts { authority }, &tally).unwrap().data, wire);
        // Two addresses seeded by the arguments. The builder derives both, each integer in the byte order the program wrote.
        let shelved = shelve_ix(&program, &ShelveAccounts { authority }, &ShelveArgs { shelf: 513, serial: 0x0102_0304_0506_0708, tilt: -2, mass: 1u128 << 100, grade: 7 });
        assert_eq!(shelved.data, [5, 1,2, 8,7,6,5,4,3,2,1, 254,255,255,255, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 7]);
        assert_eq!(shelved.accounts.len(), 3);
        assert_eq!(shelved.accounts[1].pubkey.to_string(), "3N57yy7wTA8ZcwsEGvx2jAHxveVzWUGwkzccJZ8rCs8n");
        assert_eq!(shelved.accounts[2].pubkey.to_string(), "Gu3QvPSFsryc5tYu5GXpgsnR9Pzmdmo2C8YM4En1w636");
        assert!(shelved.accounts[1..].iter().all(|meta| !meta.is_signer && !meta.is_writable));
        assert_eq!(decode_shelve_args(&shelved.data).unwrap().mass, 1u128 << 100);
        // Another shelf is another leaf, and another tray under it.
        let moved = shelve_ix(&program, &ShelveAccounts { authority }, &ShelveArgs { shelf: 514, serial: 0x0102_0304_0506_0708, tilt: -2, mass: 1u128 << 100, grade: 7 });
        assert_ne!(moved.accounts[1].pubkey, shelved.accounts[1].pubkey);
        assert_ne!(moved.accounts[2].pubkey, shelved.accounts[2].pubkey);
        // A seed that names an address argument: the caller passes the account.
        let claimed = claim_ix(&program, &ClaimAccounts { authority, stub: program }, &ClaimArgs { owner: authority });
        assert_eq!(claimed.accounts[1].pubkey, program); assert_eq!(claimed.data[0], 6); assert_eq!(&claimed.data[1..], &[8u8; 32][..]);
        // An alias hides nothing: the vector's elements and the nonce are the integers behind it. Three bytes are three bytes.
        let aliases = AliasesArgs { quantities: vec![7, 11], label: "é".into(), nonce: 513, salt: [1, 2, 3] };
        assert_eq!(encode_aliases_data(&aliases).unwrap(), [2, 2, 0, 7, 0, 11, 0, 2, 0, 0xc3, 0xa9, 1, 2, 1, 2, 3]);
        // Every argument of `file` is spelled through a type alias. Each is the type behind it, and the folder is derived from the page.
        let file = FileArgs { page: 0x0102_0304, keeper: Pubkey::new_from_array([7; 32]), sealed: true, shift: -5, cap: Some(u64::MAX - 1), since: None, marks: vec![513, 7], pages: vec![1, 0x0A0B_0C0D] };
        let mut wire = vec![7, 4,3,2,1];
        wire.extend_from_slice(&[7; 32]);
        wire.extend_from_slice(&[1, 251,255,255,255,255,255,255,255, 1, 254,255,255,255,255,255,255,255, 0, 0,0,0,0, 2,0, 1,2, 7,0, 2,0, 1,0,0,0, 13,12,11,10]);
        assert_eq!(encode_file_data(&file).unwrap(), wire);
        let filed = file_ix(&program, &FileAccounts { authority }, &file).unwrap();
        assert_eq!(filed.data, wire);
        assert_eq!(filed.accounts.len(), 2);
        assert_eq!(filed.accounts[1].pubkey.to_string(), "FoTV9TAqL5shCjqMshp5jsVEdCqPcLctnJfKCGHL6Wft");
        let read = decode_file_args(&wire).unwrap();
        assert_eq!((read.page, read.keeper, read.sealed, read.shift), (file.page, file.keeper, true, -5));
        assert_eq!((read.cap, read.since, &read.marks, &read.pages), (file.cap, None, &file.marks, &file.pages));
        let mut next = file.clone(); next.page += 1;
        assert_ne!(file_ix(&program, &FileAccounts { authority }, &next).unwrap().accounts[1].pubkey, filed.accounts[1].pubkey);
    }
}
''', encoding='utf-8')
    env.setdefault('CARGO_TARGET_DIR', str(ROOT / 'target'))
    run(['cargo', 'test', '--manifest-path', str(out / 'Cargo.toml'), '--offline', '-j', '1'])
    (out / 'check.cjs').write_text(r'''
const fs = require('node:fs'), path = require('node:path'), assert = require('node:assert/strict');
const {createRequire} = require('node:module');
const ts = require(process.argv[2]), sdkRequire = createRequire(path.join(process.argv[3], 'package.json'));
const sdk = sdkRequire(process.argv[3]);
const source = fs.readFileSync(path.join(__dirname, 'instructions.ts'), 'utf8');
const compiled = ts.transpileModule(source, {compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.CommonJS},reportDiagnostics:true});
assert.equal(compiled.diagnostics.filter(d=>d.category === ts.DiagnosticCategory.Error).length,0);
const m = {exports:{}}; new Function('require','module','exports',compiled.outputText)(sdkRequire,m,m.exports);
const {createSubmitInstruction, createBytesInstruction} = m.exports;
const authority = new sdk.PublicKey(new Uint8Array(32).fill(8)), program = new sdk.PublicKey(new Uint8Array(32).fill(9));
const first = Uint8Array.from([1,1,42,0,0,0,0,0,0,0]), second = Uint8Array.from([1,7,99,0,0,0,0,0,0,0]);
const ix = createSubmitInstruction({orders:[first,second],nonce:513},{authority},program);
assert.deepEqual([...ix.data],[0,2,0,...first,...second,1,2]);
assert(ix.programId.equals(program)); assert(ix.keys[0].pubkey.equals(authority)); assert.deepEqual(ix.keys.map(k=>[k.isSigner,k.isWritable]),[[true,false]]);
for (const count of [0,1,4]) assert.equal(createSubmitInstruction({orders:Array(count).fill(first),nonce:513},{authority},program).data.length, 5+count*10);
assert.throws(()=>createSubmitInstruction({orders:Array(5).fill(first),nonce:513},{authority},program),/capacity/);
for (const size of [0,9,11]) assert.throws(()=>createSubmitInstruction({orders:[new Uint8Array(size)],nonce:513},{authority},program),/size/);
const fixed = m.exports.createFixedNonceInstruction({nonce:513},{authority},program);
assert.deepEqual([...fixed.data],[1,254,0,127,31,32,128,254,1,2]);
const [ticket] = sdk.PublicKey.findProgramAddressSync([Buffer.from('ticket'), authority.toBuffer()], program);
assert.equal(ticket.toBase58(), 'F4LuPk6qNxetWSjwpqmr6KXhNjqxTHDj15JMHGGo58gv');
assert(fixed.keys[1].pubkey.equals(ticket));
assert.deepEqual([...createBytesInstruction({bytes:Uint8Array.from([42,99]),note:'ok'},{authority},program).data],[1,254,0,127,31,32,128,255,2,0,42,99,2,0,111,107]);
assert.throws(()=>createBytesInstruction({bytes:new Uint8Array(9),note:''},{authority},program),/capacity/);
assert.throws(()=>createBytesInstruction({bytes:new Uint8Array(0),note:'é'.repeat(9)},{authority},program),/UTF-8/);
const {createAttachInstruction} = m.exports;
assert.deepEqual([...createAttachInstruction({nonce:513,body:Uint8Array.from([9,0,255])},{authority},program).data],[3,1,2,9,0,255]);
assert.deepEqual([...createAttachInstruction({nonce:513,body:new Uint8Array(0)},{authority},program).data],[3,1,2]);
assert.equal(createAttachInstruction({nonce:513,body:new Uint8Array(300)},{authority},program).data.length,303);
const {createTallyInstruction} = m.exports;
const tallyWire = [4, 2,0, 1,0,0,0,0,0,0,0, 255,255,255,255,255,255,255,255, 2,0, 254,255,255,255, 255,255,255,127, 3,0, 1,0,1, 2,0, ...Array(32).fill(8), ...Array(32).fill(9), 1,0, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 2,0, 1,2, 7,0, 2,0, 255,127];
const tally = {weights:[1n,0xffffffffffffffffn],deltas:[-2,2147483647],flags:[true,false,true],members:[authority,program],totals:[1n<<100n],steps:[513,7],nudges:[-1,127]};
assert.deepEqual([...createTallyInstruction(tally,{authority},program).data],tallyWire);
assert.throws(()=>createTallyInstruction({...tally,weights:[0n,0n,0n,0n]},{authority},program),/capacity/);
const {createShelveInstruction} = m.exports;
const serialSeed = Buffer.alloc(8); serialSeed.writeBigUInt64BE(0x0102030405060708n);
const [leaf] = sdk.PublicKey.findProgramAddressSync([Buffer.from('leaf'), authority.toBuffer(), Buffer.from([1,2]), serialSeed], program);
assert.equal(leaf.toBase58(), '3N57yy7wTA8ZcwsEGvx2jAHxveVzWUGwkzccJZ8rCs8n');
const massSeed = Buffer.alloc(16); massSeed[3] = 16;
const [tray] = sdk.PublicKey.findProgramAddressSync([leaf.toBuffer(), Buffer.from([254,255,255,255]), massSeed, Buffer.from([7])], program);
assert.equal(tray.toBase58(), 'Gu3QvPSFsryc5tYu5GXpgsnR9Pzmdmo2C8YM4En1w636');
const shelved = createShelveInstruction({shelf:513,serial:0x0102030405060708n,tilt:-2,mass:1n<<100n,grade:7},{authority,leaf,tray},program);
assert.deepEqual([...shelved.data],[5, 1,2, 8,7,6,5,4,3,2,1, 254,255,255,255, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 7]);
assert(shelved.keys[1].pubkey.equals(leaf) && shelved.keys[2].pubkey.equals(tray));
const claimed = m.exports.createClaimInstruction({owner:authority},{authority,stub:program},program);
assert(claimed.keys[1].pubkey.equals(program)); assert.deepEqual([...claimed.data],[6,...Array(32).fill(8)]);
const [folder] = sdk.PublicKey.findProgramAddressSync([Buffer.from('folder'), Buffer.from([1,2,3,4])], program);
assert.equal(folder.toBase58(), 'FoTV9TAqL5shCjqMshp5jsVEdCqPcLctnJfKCGHL6Wft');
const keeper = new sdk.PublicKey(Buffer.alloc(32, 7));
const filed = m.exports.createFileInstruction({page:0x01020304,keeper,sealed:true,shift:-5n,cap:0xfffffffffffffffen,since:null,marks:[513,7],pages:[1,0x0A0B0C0D]},{authority,folder},program);
assert.deepEqual([...filed.data],[7, 4,3,2,1, ...Array(32).fill(7), 1, 251,255,255,255,255,255,255,255, 1, 254,255,255,255,255,255,255,255, 0, 0,0,0,0, 2,0, 1,2, 7,0, 2,0, 1,0,0,0, 13,12,11,10]);
assert(filed.keys[1].pubkey.equals(folder));
assert.throws(()=>m.exports.createFileInstruction({page:2**32,keeper,sealed:true,shift:-5n,cap:null,since:null,marks:[],pages:[]},{authority,folder},program));
console.log('Generated TypeScript client wire, capacity, element width, UTF-8, and privilege checks passed.');
''', encoding='utf-8')
    run(['node', str(out / 'check.cjs'), str(args.typescript.resolve()), str(args.web3.resolve())])
    (out / 'check.py').write_text(r'''
from pathlib import Path
from types import SimpleNamespace
import runpy
import struct
client = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("instructions.py"))))

def refused(call):
    try:
        call()
    except (ValueError, OverflowError, TypeError, UnicodeError, struct.error):
        return
    raise AssertionError('invalid input was accepted')

first = bytes([1, 1]) + (42).to_bytes(8, 'little')
second = bytes([1, 7]) + (99).to_bytes(8, 'little')
assert client.build_submit([first, second], 513) == bytes([0, 2, 0]) + first + second + bytes([1, 2])
for count in [0, 1, 4]:
    assert len(client.build_submit([first] * count, 513)) == 5 + 10 * count
refused(lambda: client.build_submit([first] * 5, 513))
for width in [0, 9, 11]:
    refused(lambda: client.build_submit([bytes(width)], 513))
assert client.build_fixed_nonce(513) == bytes([1,254,0,127,31,32,128,254,1,2])
assert client.build_bytes(b'*c', 'ok') == bytes([1,254,0,127,31,32,128,255,2,0,42,99,2,0,111,107])
assert client.build_bytes([b'*', b'c'], 'ok') == client.build_bytes(bytearray(b'*c'), 'ok')
refused(lambda: client.build_bytes(bytes(9), ''))
assert client.build_aliases([7, 11], 'é', 513, bytes([1, 2, 3])) == bytes([2, 2, 0, 7, 0, 11, 0, 2, 0, 0xc3, 0xa9, 1, 2, 1, 2, 3])
# An element given as its encoded bytes is still taken.
assert client.build_aliases([bytes([7, 0]), bytes([11, 0])], 'é', 513, bytes([1, 2, 3])) == client.build_aliases([7, 11], 'é', 513, bytes([1, 2, 3]))
refused(lambda: client.build_bytes([], 'é' * 9))
refused(lambda: client.build_bytes([], '\ud800'))
refused(lambda: client.build_aliases([], '', 65536, bytes([1, 2, 3])))
refused(lambda: client.build_aliases([65536], '', 513, bytes([1, 2, 3])))
refused(lambda: client.build_aliases([], '', 513, bytes([1, 2, 3, 4])))
assert client.build_attach(513, bytes([9, 0, 255])) == bytes([3, 1, 2, 9, 0, 255])
assert client.build_attach(513, bytearray()) == bytes([3, 1, 2])
assert len(client.build_attach(513, bytes(300))) == 303
refused(lambda: client.build_attach(513, 'text'))
tally_wire = bytes([4, 2,0, 1,0,0,0,0,0,0,0, 255,255,255,255,255,255,255,255, 2,0, 254,255,255,255, 255,255,255,127, 3,0, 1,0,1, 2,0]) + bytes([8]) * 32 + bytes([9]) * 32 + bytes([1,0, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 2,0, 1,2, 7,0, 2,0, 255,127])
tally = ([1, 2**64 - 1], [-2, 2**31 - 1], [True, False, True], [bytes([8]) * 32, bytes([9]) * 32], [1 << 100], [513, 7], [-1, 127])
assert client.build_tally(*tally) == tally_wire
# An element given as its encoded bytes, of the right width, is still taken.
assert client.build_tally([(1).to_bytes(8, 'little'), bytes([255]) * 8], *tally[1:]) == tally_wire
refused(lambda: client.build_tally([bytes(7)], *tally[1:]))
refused(lambda: client.build_tally([2**64], *tally[1:]))
refused(lambda: client.build_tally([0] * 4, *tally[1:]))
refused(lambda: client.build_tally(tally[0], tally[1], tally[2], [bytes(31)], tally[4], tally[5], tally[6]))
# Signed bytes are numbers, and a byte string is still taken for them.
assert client.build_tally(*tally[:6], bytes([255, 127])) == tally_wire
refused(lambda: client.build_tally(*tally[:6], [128]))
# Arguments that are seeds go on the wire like any others, and the client says what to derive.
assert client.build_shelve(513, 0x0102030405060708, -2, 1 << 100, 7) == bytes([5, 1,2, 8,7,6,5,4,3,2,1, 254,255,255,255, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 7])
source = Path(__file__).with_name("instructions.py").read_text(encoding="utf-8")
assert '# PDA leaf: literal "leaf", account authority, arg shelf as u16 little-endian, arg serial as u64 big-endian' in source
assert '# PDA tray: account leaf, arg tilt as i32 little-endian, arg mass as u128 big-endian, arg grade as u8 little-endian' in source
assert [name for name, _ in client.build_shelve.ACCOUNT_ORDER] == ['authority', 'leaf', 'tray']
# Every argument of `file` is spelled through a type alias, and each is taken as what it is.
file_wire = bytes([7, 4,3,2,1]) + bytes([7]) * 32 + bytes([1, 251,255,255,255,255,255,255,255, 1, 254,255,255,255,255,255,255,255, 0, 0,0,0,0, 2,0, 1,2, 7,0, 2,0, 1,0,0,0, 13,12,11,10])
assert client.build_file(0x01020304, bytes([7]) * 32, True, -5, 2**64 - 2, None, [513, 7], [1, 0x0A0B0C0D]) == file_wire
assert '# PDA folder: literal "folder", arg page as u32 big-endian' in source
refused(lambda: client.build_file(2**32, bytes([7]) * 32, True, -5, None, None, [], []))
refused(lambda: client.build_file(1, bytes([7]) * 31, True, -5, None, None, [], []))
refused(lambda: client.build_file(1, bytes([7]) * 32, True, -5, 2**64, None, [], []))
refused(lambda: client.build_file(1, bytes([7]) * 32, True, -5, None, None, [0] * 4, []))
assert client.build_submit.ACCOUNT_ORDER == (('authority', {'writable': False, 'signer': True, 'layout': ''}),)
print('Generated Python client wire, alias, bounds, UTF-8, and privilege checks passed.')
''', encoding='utf-8')
    run([sys.executable, str(out / 'check.py')])
    if args.cc:
        c_test = out / 'prefix.c'
        c_test.write_text('''#include "client.h"
#include <assert.h>
int main(void) {
    const uint8_t expected[] = {1,254,0,127,31,32,128,254,1,2};
    HopperFixedNonceArgs args = { .nonce = 513 };
    uint8_t data[sizeof(expected)];
    size_t length = 0;
    assert(hopper_build_fixed_nonce_data(&args, data, sizeof(data)-1, &length) == HOPPER_CLIENT_BUFFER_TOO_SMALL);
    assert(hopper_build_fixed_nonce_data(&args, data, sizeof(data), &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(expected) && memcmp(data, expected, length) == 0);

    /* A vector of ten-byte elements, then a fixed argument. */
    const uint8_t orders[20] = {1,1,42,0,0,0,0,0,0,0, 1,7,99,0,0,0,0,0,0,0};
    const uint8_t submit_expected[] = {0,2,0, 1,1,42,0,0,0,0,0,0,0, 1,7,99,0,0,0,0,0,0,0, 1,2};
    HopperSubmitArgs submit = { .orders = orders, .orders_count = 2, .nonce = 513 };
    uint8_t wide[64];
    assert(hopper_build_submit_data(&submit, wide, sizeof(submit_expected)-1, &length) == HOPPER_CLIENT_BUFFER_TOO_SMALL);
    assert(hopper_build_submit_data(&submit, wide, sizeof(submit_expected), &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(submit_expected) && memcmp(wide, submit_expected, length) == 0);
    submit.orders_count = 0;
    assert(hopper_build_submit_data(&submit, wide, sizeof(wide), &length) == HOPPER_CLIENT_OK && length == 5);
    submit.orders_count = 5;
    assert(hopper_build_submit_data(&submit, wide, sizeof(wide), &length) == HOPPER_CLIENT_ARGUMENT_TOO_LONG);

    /* A byte vector and a string behind an eight-byte discriminator. */
    const uint8_t two[2] = {42, 99};
    const uint8_t bytes_expected[] = {1,254,0,127,31,32,128,255,2,0,42,99,2,0,111,107};
    HopperBytesArgs bytes = { .bytes = two, .bytes_count = 2, .note = "ok", .note_len = 2 };
    assert(hopper_build_bytes_data(&bytes, wide, sizeof(wide), &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(bytes_expected) && memcmp(wide, bytes_expected, length) == 0);
    bytes.bytes_count = 9;
    assert(hopper_build_bytes_data(&bytes, wide, sizeof(wide), &length) == HOPPER_CLIENT_ARGUMENT_TOO_LONG);
    bytes.bytes_count = 2;
    bytes.note = "0123456789abcdefg";
    bytes.note_len = 17;
    assert(hopper_build_bytes_data(&bytes, wide, sizeof(wide), &length) == HOPPER_CLIENT_ARGUMENT_TOO_LONG);
    bytes.note = "\\xff";
    bytes.note_len = 1;
    assert(hopper_build_bytes_data(&bytes, wide, sizeof(wide), &length) == HOPPER_CLIENT_INVALID_UTF8);

    /* A fixed argument, then the rest of the data with no count. */
    const uint8_t body[3] = {9, 0, 255};
    const uint8_t attach_expected[] = {3,1,2,9,0,255};
    HopperAttachArgs attach = { .nonce = 513, .body = body, .body_len = 3 };
    assert(hopper_build_attach_data(&attach, wide, sizeof(attach_expected)-1, &length) == HOPPER_CLIENT_BUFFER_TOO_SMALL);
    assert(hopper_build_attach_data(&attach, wide, HOPPER_ATTACH_DATA_LEN + attach.body_len, &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(attach_expected) && memcmp(wide, attach_expected, length) == 0);
    attach.body = NULL;
    attach.body_len = 0;
    assert(hopper_build_attach_data(&attach, wide, HOPPER_ATTACH_DATA_LEN, &length) == HOPPER_CLIENT_OK && length == 3);
    /* A length that would wrap the sum is a buffer that is too small. */
    attach.body = body;
    attach.body_len = (size_t)-1;
    assert(hopper_build_attach_data(&attach, wide, sizeof(wide), &length) == HOPPER_CLIENT_BUFFER_TOO_SMALL);

    /* Vectors that spell their element: arrays of the element's own type. */
    const uint64_t weights[2] = {1u, UINT64_MAX};
    const int32_t deltas[2] = {-2, INT32_MAX};
    const bool flags[3] = {true, false, true};
    HopperPubkey members[2];
    memset(members[0].bytes, 8, 32);
    memset(members[1].bytes, 9, 32);
    uint8_t totals[16] = {0};
    totals[12] = 16;
    const uint16_t steps[2] = {513, 7};
    const int8_t nudges[2] = {-1, 127};
    const uint8_t tally_head[] = {4, 2,0, 1,0,0,0,0,0,0,0, 255,255,255,255,255,255,255,255, 2,0, 254,255,255,255, 255,255,255,127, 3,0, 1,0,1, 2,0};
    const uint8_t tally_tail[] = {1,0, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 2,0, 1,2, 7,0, 2,0, 255,127};
    uint8_t tally_expected[sizeof(tally_head) + 64 + sizeof(tally_tail)];
    memcpy(tally_expected, tally_head, sizeof(tally_head));
    memset(tally_expected + sizeof(tally_head), 8, 32);
    memset(tally_expected + sizeof(tally_head) + 32, 9, 32);
    memcpy(tally_expected + sizeof(tally_head) + 64, tally_tail, sizeof(tally_tail));
    HopperTallyArgs tally = { .weights = weights, .weights_count = 2, .deltas = deltas, .deltas_count = 2,
        .flags = flags, .flags_count = 3, .members = members, .members_count = 2,
        .totals = totals, .totals_count = 1, .steps = steps, .steps_count = 2,
        .nudges = nudges, .nudges_count = 2 };
    uint8_t tally_data[sizeof(tally_expected)];
    assert(hopper_build_tally_data(&tally, tally_data, sizeof(tally_data) - 1, &length) == HOPPER_CLIENT_BUFFER_TOO_SMALL);
    assert(hopper_build_tally_data(&tally, tally_data, sizeof(tally_data), &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(tally_expected) && memcmp(tally_data, tally_expected, length) == 0);
    tally.weights_count = 4;
    assert(hopper_build_tally_data(&tally, tally_data, sizeof(tally_data), &length) == HOPPER_CLIENT_ARGUMENT_TOO_LONG);
    tally.weights_count = 0;
    assert(hopper_build_tally_data(&tally, tally_data, sizeof(tally_data), &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(tally_expected) - 16);
    /* Arguments that are seeds go on the wire like any others. */
    const uint8_t shelve_expected[] = {5, 1,2, 8,7,6,5,4,3,2,1, 254,255,255,255, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 7};
    HopperShelveArgs shelve = { .shelf = 513, .serial = 0x0102030405060708ULL, .tilt = -2, .mass = {0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0}, .grade = 7 };
    uint8_t shelve_data[sizeof(shelve_expected)];
    assert(hopper_build_shelve_data(&shelve, shelve_data, sizeof(shelve_data), &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(shelve_expected) && memcmp(shelve_data, shelve_expected, length) == 0);
    /* Every argument of `file` is spelled through a type alias. Each field is the type behind it. */
    const uint8_t file_head[] = {7, 4,3,2,1};
    const uint8_t file_tail[] = {1, 251,255,255,255,255,255,255,255, 1, 254,255,255,255,255,255,255,255, 0, 0,0,0,0, 2,0, 1,2, 7,0, 2,0, 1,0,0,0, 13,12,11,10};
    uint8_t file_expected[sizeof(file_head) + 32 + sizeof(file_tail)];
    memcpy(file_expected, file_head, sizeof(file_head));
    memset(file_expected + sizeof(file_head), 7, 32);
    memcpy(file_expected + sizeof(file_head) + 32, file_tail, sizeof(file_tail));
    const uint64_t cap = 0xFFFFFFFFFFFFFFFEULL;
    const uint16_t marks[] = {513, 7};
    const uint32_t pages[] = {1, 0x0A0B0C0DUL};
    HopperFileArgs file = { .page = 0x01020304UL, .sealed = true, .shift = -5, .cap = &cap, .since = NULL,
        .marks = marks, .marks_count = 2, .pages = pages, .pages_count = 2 };
    memset(&file.keeper, 7, 32);
    uint8_t file_data[sizeof(file_expected)];
    assert(hopper_build_file_data(&file, file_data, sizeof(file_data), &length) == HOPPER_CLIENT_OK);
    assert(length == sizeof(file_expected) && memcmp(file_data, file_expected, length) == 0);
    return 0;
}
''', encoding='utf-8')
        binary = out / ('prefix.exe' if os.name == 'nt' else 'prefix')
        run([args.cc, '-std=c11', '-Wall', '-Wextra', '-Werror', str(c_test), '-o', str(binary)])
        run([str(binary)])
    if args.go:
        go_test = out / 'prefix_test.go'
        go_test.write_text('''package hopperclient
import ("bytes"; "errors"; "math"; "testing")
func TestInstructionPrefix(t *testing.T) {
    ix, err := BuildFixedNonceInstruction(Pubkey{}, FixedNonceAccounts{}, FixedNonceArgs{Nonce:513})
    expected := []byte{1,254,0,127,31,32,128,254,1,2}
    if err != nil || !bytes.Equal(ix.Data, expected) { t.Fatalf("wrong instruction: %x, %v", ix.Data, err) }
}
func TestVectorsAndStrings(t *testing.T) {
    first := [10]byte{1,1,42}
    second := [10]byte{1,7,99}
    ix, err := BuildSubmitInstruction(Pubkey{}, SubmitAccounts{}, SubmitArgs{Orders: [][10]byte{first, second}, Nonce: 513})
    expected := []byte{0,2,0}
    expected = append(expected, first[:]...)
    expected = append(expected, second[:]...)
    expected = append(expected, 1, 2)
    if err != nil || !bytes.Equal(ix.Data, expected) { t.Fatalf("wrong submit: %x, %v", ix.Data, err) }
    ix, err = BuildSubmitInstruction(Pubkey{}, SubmitAccounts{}, SubmitArgs{Nonce: 513})
    if err != nil || !bytes.Equal(ix.Data, []byte{0,0,0,1,2}) { t.Fatalf("wrong empty submit: %x, %v", ix.Data, err) }
    _, err = BuildSubmitInstruction(Pubkey{}, SubmitAccounts{}, SubmitArgs{Orders: make([][10]byte, 5)})
    if !errors.Is(err, ErrArgumentTooLong) { t.Fatalf("five orders were taken: %v", err) }
    ix, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Bytes: []byte{42, 99}, Note: "ok"})
    expected = []byte{1,254,0,127,31,32,128,255,2,0,42,99,2,0,111,107}
    if err != nil || !bytes.Equal(ix.Data, expected) { t.Fatalf("wrong bytes: %x, %v", ix.Data, err) }
    _, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Bytes: make([]byte, 9)})
    if !errors.Is(err, ErrArgumentTooLong) { t.Fatalf("nine bytes were taken: %v", err) }
    _, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Note: "0123456789abcdefg"})
    if !errors.Is(err, ErrArgumentTooLong) { t.Fatalf("a long note was taken: %v", err) }
    _, err = BuildBytesInstruction(Pubkey{}, BytesAccounts{}, BytesArgs{Note: "\\xff"})
    if !errors.Is(err, ErrInvalidString) { t.Fatalf("a note that is not UTF-8 was taken: %v", err) }
}
func TestRestOfTheData(t *testing.T) {
    ix, err := BuildAttachInstruction(Pubkey{}, AttachAccounts{}, AttachArgs{Nonce: 513, Body: []byte{9, 0, 255}})
    if err != nil || !bytes.Equal(ix.Data, []byte{3,1,2,9,0,255}) { t.Fatalf("wrong attach: %x, %v", ix.Data, err) }
    ix, err = BuildAttachInstruction(Pubkey{}, AttachAccounts{}, AttachArgs{Nonce: 513})
    if err != nil || !bytes.Equal(ix.Data, []byte{3,1,2}) { t.Fatalf("wrong empty attach: %x, %v", ix.Data, err) }
    ix, err = BuildAttachInstruction(Pubkey{}, AttachAccounts{}, AttachArgs{Nonce: 513, Body: make([]byte, 300)})
    if err != nil || len(ix.Data) != AttachDataLen + 300 { t.Fatalf("wrong long attach: %d, %v", len(ix.Data), err) }
}
func TestTypedVectors(t *testing.T) {
    var eight, nine Pubkey
    for i := range eight { eight[i] = 8; nine[i] = 9 }
    var total [16]byte
    total[12] = 16
    args := TallyArgs{Weights: []uint64{1, math.MaxUint64}, Deltas: []int32{-2, math.MaxInt32}, Flags: []bool{true, false, true}, Members: []Pubkey{eight, nine}, Totals: [][16]byte{total}, Steps: []uint16{513, 7}, Nudges: []int8{-1, 127}}
    ix, err := BuildTallyInstruction(Pubkey{}, TallyAccounts{}, args)
    expected := []byte{4, 2,0, 1,0,0,0,0,0,0,0, 255,255,255,255,255,255,255,255, 2,0, 254,255,255,255, 255,255,255,127, 3,0, 1,0,1, 2,0}
    expected = append(expected, eight[:]...)
    expected = append(expected, nine[:]...)
    expected = append(expected, 1,0, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 2,0, 1,2, 7,0, 2,0, 255,127)
    if err != nil || !bytes.Equal(ix.Data, expected) { t.Fatalf("wrong tally: %x, %v", ix.Data, err) }
    args.Weights = make([]uint64, 4)
    _, err = BuildTallyInstruction(Pubkey{}, TallyAccounts{}, args)
    if !errors.Is(err, ErrArgumentTooLong) { t.Fatalf("four weights were taken: %v", err) }
}
func TestArgumentSeeds(t *testing.T) {
    var mass [16]byte
    mass[12] = 16
    ix, err := BuildShelveInstruction(Pubkey{}, ShelveAccounts{}, ShelveArgs{Shelf: 513, Serial: 0x0102030405060708, Tilt: -2, Mass: mass, Grade: 7})
    expected := []byte{5, 1,2, 8,7,6,5,4,3,2,1, 254,255,255,255, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 7}
    if err != nil || !bytes.Equal(ix.Data, expected) { t.Fatalf("wrong shelve: %x, %v", ix.Data, err) }
}
func TestAliasedArguments(t *testing.T) {
    var seven Pubkey
    for i := range seven { seven[i] = 7 }
    limit := uint64(math.MaxUint64 - 1)
    args := FileArgs{Page: 0x01020304, Keeper: seven, Sealed: true, Shift: -5, Cap: &limit, Since: nil, Marks: []uint16{513, 7}, Pages: []uint32{1, 0x0A0B0C0D}}
    ix, err := BuildFileInstruction(Pubkey{}, FileAccounts{}, args)
    expected := []byte{7, 4,3,2,1}
    expected = append(expected, seven[:]...)
    expected = append(expected, 1, 251,255,255,255,255,255,255,255, 1, 254,255,255,255,255,255,255,255, 0, 0,0,0,0, 2,0, 1,2, 7,0, 2,0, 1,0,0,0, 13,12,11,10)
    if err != nil || !bytes.Equal(ix.Data, expected) { t.Fatalf("wrong file: %x, %v", ix.Data, err) }
}
''', encoding='utf-8')
        run([args.go, 'test', str(out / 'client.go'), str(go_test)])
    if args.kotlinc:
        kt_test = out / 'CheckPrefix.kt'
        kt_test.write_text('''import hopper.generated.hopper_lang.*
import org.sol4k.PublicKey

fun main() {
    val authority = PublicKey(ByteArray(32) { 8 })
    val program = PublicKey(ByteArray(32) { 9 })
    val ix = createFixedNonceInstruction(FixedNonceArgs(513u), FixedNonceAccounts(authority), program)
    check(ix.data.contentEquals(byteArrayOf(1,-2,0,127,31,32,-128,-2,1,2)))
    check(ix.programId == program)
    check(ix.keys.size == 2)
    val signer = ix.keys[0]
    check(signer.publicKey == authority && signer.signer && !signer.writable)
    val ticket = ix.keys[1]
    check(ticket.publicKey.toBase58() == "F4LuPk6qNxetWSjwpqmr6KXhNjqxTHDj15JMHGGo58gv")
    check(!ticket.signer && !ticket.writable)

    // A vector of ten-byte elements, then a fixed argument.
    val first = byteArrayOf(1,1,42,0,0,0,0,0,0,0)
    val second = byteArrayOf(1,7,99,0,0,0,0,0,0,0)
    val submit = createSubmitInstruction(SubmitArgs(listOf(first, second), 513u), SubmitAccounts(authority), program)
    check(submit.data.contentEquals(byteArrayOf(0,2,0) + first + second + byteArrayOf(1,2)))
    check(createSubmitInstruction(SubmitArgs(emptyList(), 513u), SubmitAccounts(authority), program).data.contentEquals(byteArrayOf(0,0,0,1,2)))
    check(runCatching { createSubmitInstruction(SubmitArgs(List(5) { first }, 513u), SubmitAccounts(authority), program) }.isFailure)
    check(runCatching { createSubmitInstruction(SubmitArgs(listOf(ByteArray(9)), 513u), SubmitAccounts(authority), program) }.isFailure)

    // A byte vector and a string behind an eight-byte discriminator.
    val bytes = createBytesInstruction(BytesArgs(byteArrayOf(42, 99), "ok"), BytesAccounts(authority), program)
    check(bytes.data.contentEquals(byteArrayOf(1,-2,0,127,31,32,-128,-1,2,0,42,99,2,0,111,107)))
    check(runCatching { createBytesInstruction(BytesArgs(ByteArray(9), ""), BytesAccounts(authority), program) }.isFailure)
    check(runCatching { createBytesInstruction(BytesArgs(ByteArray(0), "\u00e9".repeat(9)), BytesAccounts(authority), program) }.isFailure)

    // A fixed argument, then the rest of the data with no count.
    val attach = createAttachInstruction(AttachArgs(513u, byteArrayOf(9, 0, -1)), AttachAccounts(authority), program)
    check(attach.data.contentEquals(byteArrayOf(3,1,2,9,0,-1)))
    check(createAttachInstruction(AttachArgs(513u, ByteArray(0)), AttachAccounts(authority), program).data.contentEquals(byteArrayOf(3,1,2)))
    check(createAttachInstruction(AttachArgs(513u, ByteArray(300)), AttachAccounts(authority), program).data.size == 303)

    // Vectors that spell their element: lists of the element's own type.
    val wire = byteArrayOf(4, 2,0, 1,0,0,0,0,0,0,0, -1,-1,-1,-1,-1,-1,-1,-1, 2,0, -2,-1,-1,-1, -1,-1,-1,127, 3,0, 1,0,1, 2,0) +
        ByteArray(32) { 8 } + ByteArray(32) { 9 } +
        byteArrayOf(1,0, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 2,0, 1,2, 7,0, 2,0, -1,127)
    val total = ByteArray(16).also { it[12] = 16 }
    val tally = TallyArgs(listOf(1uL, ULong.MAX_VALUE), listOf(-2, Int.MAX_VALUE), listOf(true, false, true),
        listOf(authority, program), listOf(total), listOf(513.toUShort(), 7.toUShort()), byteArrayOf(-1, 127))
    check(createTallyInstruction(tally, TallyAccounts(authority), program).data.contentEquals(wire))
    check(runCatching { createTallyInstruction(tally.copy(weights = List(4) { 0uL }), TallyAccounts(authority), program) }.isFailure)
    check(runCatching { createTallyInstruction(tally.copy(totals = listOf(ByteArray(15))), TallyAccounts(authority), program) }.isFailure)

    // Two addresses seeded by the arguments. The builder derives both.
    val mass = ByteArray(16).also { it[12] = 16 }
    val shelved = createShelveInstruction(ShelveArgs(513u, 0x0102030405060708uL, -2, mass, 7u), ShelveAccounts(authority), program)
    check(shelved.data.contentEquals(byteArrayOf(5, 1,2, 8,7,6,5,4,3,2,1, -2,-1,-1,-1, 0,0,0,0,0,0,0,0,0,0,0,0,16,0,0,0, 7)))
    check(shelved.keys.size == 3)
    check(shelved.keys[1].publicKey.toBase58() == "3N57yy7wTA8ZcwsEGvx2jAHxveVzWUGwkzccJZ8rCs8n")
    check(shelved.keys[2].publicKey.toBase58() == "Gu3QvPSFsryc5tYu5GXpgsnR9Pzmdmo2C8YM4En1w636")
    check(shelved.keys.drop(1).all { !it.signer && !it.writable })
    // The big-endian seed is a copy. The caller's bytes are as they were.
    check(mass.contentEquals(ByteArray(16).also { it[12] = 16 }))
    val moved = createShelveInstruction(ShelveArgs(514u, 0x0102030405060708uL, -2, mass, 7u), ShelveAccounts(authority), program)
    check(moved.keys[1].publicKey != shelved.keys[1].publicKey)
    check(moved.keys[2].publicKey != shelved.keys[2].publicKey)
    // A seed that names an address argument: the caller passes the account.
    val claimed = createClaimInstruction(ClaimArgs(authority), ClaimAccounts(authority, program), program)
    check(claimed.keys[1].publicKey == program && claimed.data.contentEquals(byteArrayOf(6) + ByteArray(32) { 8 }))

    // Every argument of `file` is spelled through a type alias. Each is the type behind it, and the folder is derived from the page.
    val file = FileArgs(0x01020304u, PublicKey(ByteArray(32) { 7 }), true, -5L, ULong.MAX_VALUE - 1uL, null,
        listOf(513.toUShort(), 7.toUShort()), listOf(1u, 0x0A0B0C0Du))
    val filed = createFileInstruction(file, FileAccounts(authority), program)
    check(filed.data.contentEquals(byteArrayOf(7, 4,3,2,1) + ByteArray(32) { 7 } +
        byteArrayOf(1, -5,-1,-1,-1,-1,-1,-1,-1, 1, -2,-1,-1,-1,-1,-1,-1,-1, 0, 0,0,0,0, 2,0, 1,2, 7,0, 2,0, 1,0,0,0, 13,12,11,10)))
    check(filed.keys.size == 2)
    check(filed.keys[1].publicKey.toBase58() == "FoTV9TAqL5shCjqMshp5jsVEdCqPcLctnJfKCGHL6Wft")
    check(createFileInstruction(file.copy(page = 0x01020305u), FileAccounts(authority), program).keys[1].publicKey != filed.keys[1].publicKey)
}
''', encoding='utf-8')
        jar = out / 'prefix.jar'
        # The Windows compiler launcher splits an unquoted classpath on semicolons.
        # Its argument file also preserves spaces in JAR and checkout paths.
        compiler_args = out / 'kotlin-args.txt'
        options = [str(out / 'instructions.kt'), str(kt_test), '-classpath', args.sol4k_classpath,
                   '-include-runtime', '-d', str(jar)]
        compiler_args.write_text('\n'.join(json.dumps(option.replace('\\', '/'), ensure_ascii=False)
                                           for option in options), encoding='utf-8')
        run([args.kotlinc, '@' + str(compiler_args)])
        run([args.java, '-cp', str(jar) + os.pathsep + args.sol4k_classpath, 'CheckPrefixKt'])
    (out / 'summary.json').write_text(json.dumps({'allPassed': True, 'checks': commands}, indent=2)+'\n', encoding='utf-8')
    print('All requested generated-client wire checks passed.')


if __name__ == '__main__':
    main()
