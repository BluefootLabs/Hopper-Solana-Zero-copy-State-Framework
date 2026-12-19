"""Rebuild the oracle and run the same snapshots in all seven emitted clients."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
VECTORS = json.loads((HERE / "vectors.json").read_text())
TARGETS = ("py", "go", "rust-client", "c", "kt", "ts", "kit")


def run(*args, cwd=ROOT):
    return subprocess.run(args, cwd=cwd, check=True, text=True, encoding="utf8",
                          stdout=subprocess.PIPE).stdout


def write(path, contents):
    path.write_text(contents, encoding="utf8", newline="\n")


def source(cli, out):
    log = run("cargo", "test", "--locked", "-p", "hopper-lang", "--features", "proc-macros",
              "--test", "revision_snapshots", "--", "--nocapture", "--test-threads=1")
    assert json.loads(log.split("SNAPSHOTS ")[1].splitlines()[0]) == VECTORS
    manifest = json.JSONDecoder().raw_decode(log.split("<<<hopper-manifest-json-begin>>>")[1].strip())[0]
    write(out / "manifest.json", json.dumps(manifest, indent=2))
    arg = "@" + str(out / "manifest.json")
    clients = {}
    for target in TARGETS:
        clients[target] = run(cli, "compile", "--emit", target, arg)
        flag = "--rust" if target == "rust-client" else "--" + target
        assert clients[target].strip() == run(cli, "client", "gen", flag, arg).strip(), target
    return clients


def cases():
    for v in VECTORS:
        yield v, 7
    yield dict(VECTORS[0], case="different_slot", value=None), 8


def nums(data, signed=False):
    return ",".join(str(n - 256 if signed and n > 127 else n) for n in bytes(data))


def drivers(clients, out):
    rows = [dict(v, slot=slot) for v, slot in cases()]
    write(out / "cases.json", json.dumps(rows))
    write(out / "client.py", clients["py"] + """
import json
for v in json.load(open('cases.json')):
    def snapshot(s, slot):
        return RevisionSnapshot(bytes(s['address']), bytes(s['owner']), bytes(s['data']), slot)
    args = snapshot(v['instance'], 7), bytes(v['authority']), snapshot(v['record'], v['slot'])
    if v['case'] == 'zero_bump':
        for bad in (None, False, -1, 7.0, 1 << 64):
            try:
                decode_previous_revision(snapshot(v['instance'], bad), args[1], snapshot(v['record'], bad))
            except ValueError:
                continue
            raise AssertionError(f"accepted malformed slot {bad!r}")
    try:
        if v['role'] == 'previous':
            body = decode_previous_revision(*args)
            assert body.delta == (256 if v['case'] == 'positive_limit' else -257)
            assert body.active == (v['case'] != 'positive_limit')
            value = body.remaining
        else:
            value = decode_record_revision(*args).available
    except ValueError:
        value = None
    assert (None if value is None else str(value)) == v['value'], v['case']
""")
    write(out / "client.go", clients["go"])
    write(out / "client.h", clients["c"])
    c = ['#include "client.h"', '#include "client.h"', '#include <assert.h>', 'int main(void) {']
    go = ['package hopperclient', 'import "testing"', 'func TestSnapshots(t *testing.T) {']
    rs = [clients["rust-client"], 'fn main() {']
    kt = [clients["kt"].split("=== Accounts.kt ===")[1].split("=== Instructions.kt ===")[0],
          "fun main() {"]
    for i, (v, slot) in enumerate(cases()):
        role = v["role"]
        assert role in ("previous", "record")
        val = v["value"]
        if val is not None:
            val = str(int(val))
        name = role.title()
        prop = "remaining" if role == "previous" else "available"
        a, r = v["instance"], v["record"]
        def parts(s):
            return [nums(s["address"]), nums(s["owner"]), nums(s["data"])]
        def c_snap(s, n):
            key, owner, data = parts(s)
            return ("(HopperRevisionSnapshot){{{%s}},{{%s}},(const uint8_t[]){%s},%d,%d}"
                    % (key, owner, data, len(s["data"]), n))
        def go_snap(s, n):
            return "RevisionSnapshot{Pubkey{%s},Pubkey{%s},[]byte{%s},%d}" % (*parts(s), n)
        def rs_snap(s, n):
            return ("RevisionSnapshot{address:Pubkey::new_from_array([%s]),owner:Pubkey::new_from_array([%s]),data:&[%s],slot:%d}"
                    % (*parts(s), n))
        def kt_snap(s, n):
            key, owner, data = (nums(s[k], True) for k in ("address", "owner", "data"))
            return f"RevisionSnapshot(PublicKey(byteArrayOf({key})),PublicKey(byteArrayOf({owner})),byteArrayOf({data}),{n}L)"
        signer = nums(v["authority"])
        delta = 256 if v["case"] == "positive_limit" else -257
        active = "false" if delta == 256 else "true"
        previous = role == "previous" and val is not None
        check = f"ok && out.{prop} == UINT64_C({val})" if val else "!ok"
        if previous:
            check += f" && out.delta == {delta} && out.active == {active}"
        c.append(f"{{ Hopper{name}Revision out; bool ok = hopper_decode_{role}_revision({c_snap(a,7)},"
                 f"(HopperPubkey){{{{{signer}}}}},{c_snap(r,slot)},&out); assert({check}); }}")
        test = f"e != nil || got.{prop.title()} != {val}" if val else "e == nil"
        if previous:
            test += f" || got.Delta != {delta} || got.Active != {active}"
        go.append(f"{{ got,e:=Decode{name}Revision({go_snap(a,7)},Pubkey{{{signer}}},{go_snap(r,slot)});"
                  f" _ = got; if {test} {{ t.Fatal({i}, e) }} }}")
        want = f"Some({val}u64)" if val else "None"
        projection = f"{{assert_eq!(x.delta, {delta}); assert_eq!(x.active, {active}); x.remaining as u64}}" if previous else f"x.{prop} as u64"
        rs.append(f"assert_eq!(decode_{role}_revision({rs_snap(a,7)},&Pubkey::new_from_array([{signer}]),"
                  f"{rs_snap(r,slot)}).map(|x|{projection}),{want},\"{i}\");")
        signer = nums(v["authority"], True)
        if v["case"] == "zero_bump":
            kt.append(f"check(runCatching {{ decodePreviousRevision({kt_snap(a,-1)},"
                      f"PublicKey(byteArrayOf({signer})),{kt_snap(r,-1)}) }}.isFailure)")
        want = f'"{val}"' if val else "null"
        extra = f".also {{ check(it.delta.toInt() == {delta} && it.active == {active}) }}" if previous else ""
        kt.append(f"check(runCatching {{ decode{name}Revision({kt_snap(a,7)},PublicKey(byteArrayOf({signer})),"
                  f"{kt_snap(r,slot)}){extra}.{prop}.toString() }}.getOrNull() == {want}) {{ \"case {i}\" }}")
    for filename, lines in [("client.c", c), ("client_test.go", go), ("wire.rs", rs), ("Wire.kt", kt)]:
        write(out / filename, "\n".join(lines + ["}", ""]))
    write(out / "web3.ts", clients["ts"].split("=== revisions.ts ===")[1].split("\n=== ")[0])
    write(out / "kit.ts", clients["kit"])
    write(out / "run.cjs", """
const ts = require("typescript"), fs = require("fs"), assert = require("node:assert/strict");
const kit = require("@solana/kit"), {PublicKey} = require("@solana/web3.js");
async function replay(name) {
  const text = fs.readFileSync(name + ".ts","utf8");
  fs.writeFileSync(name + ".cjs", ts.transpileModule(text, {
    compilerOptions: {module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022}
  }).outputText);
  const api = require("./" + name + ".cjs");
  const key = bytes => name === "kit" ? kit.getAddressDecoder().decode(Uint8Array.from(bytes)) : new PublicKey(bytes);
  const snap = (s,slot) => ({address:key(s.address), owner:key(s.owner), data:Buffer.from([1,...s.data]).subarray(1), slot:BigInt(slot)});
  for (const v of require("./cases.json")) {
    const args = [snap(v.instance,7),key(v.authority),snap(v.record,v.slot)];
    let got = null;
    try {
      if (v.role === "record") got = String((await api.decodeRecordRevision(...args)).available);
      else {
        const body = await api.decodePreviousRevision(...args);
        got = String(body.remaining);
        assert.equal(body.delta, v.case === "positive_limit" ? 256 : -257);
        assert.equal(body.active, v.case !== "positive_limit");
      }
    } catch (error) { if (v.value !== null || got !== null) throw error; }
    assert.equal(got,v.value,name + " " + v.case);
    if (v.case === "zero_bump") {
      for (const slot of [undefined, null, -1n, 7, 1n << 64n]) {
        await assert.rejects(async () => api.decodePreviousRevision(
          {...args[0], slot}, args[1], {...args[2], slot}), /invalid revision snapshot/);
      }
    }
    if (name === "kit" && v.case === "zero_bump") {
      const pending = api.decodePreviousRevision(...args);
      args[0].data.fill(0);
      assert.equal((await pending).remaining, 1000);
    }
  }
  console.log(name,"passed");
}
replay("kit").then(()=>replay("web3")).catch(e=>{console.error(e); process.exitCode=1;});
""")


def execute(out, targets):
    def call(*args):
        print(run(*args, cwd=out).strip(), flush=True)
    if "py" in targets:
        call(sys.executable, "-B", "client.py")
        print("Python passed", flush=True)
    if "c" in targets:
        call("gcc", "-O2", "-std=c11", "-Wall", "-Wextra", "-Werror", "client.c", "-o", "client.exe")
        call(out / "client.exe")
        print("C passed", flush=True)
    if "go" in targets:
        call("go", "test", "-v", "client.go", "client_test.go")
    if "ts" in targets or "kit" in targets:
        call("node", "run.cjs")
    if "rust-client" in targets:
        sdk = Path(os.environ["SOLANA_PROGRAM_RLIB"]).resolve()
        call("rustc", "+1.89.0", "--edition", "2021", "wire.rs", "--extern", f"solana_program={sdk}",
             "-L", f"dependency={sdk.parent}", "-o", "wire.exe")
        call(out / "wire.exe")
        print("Rust passed", flush=True)
    if "kt" in targets:
        cp = os.environ["KOTLIN_CP"]
        java = Path(os.environ["JAVA_HOME"]) / "bin/java"
        call(java, "-Xmx512m", "-cp", cp, "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler",
             "-no-stdlib", "-no-reflect", "-classpath", cp, "-jvm-target", "17", "Wire.kt", "-d", "wire.jar")
        call(java, "-cp", cp + os.pathsep + "wire.jar", "hopper.generated.hopper_lang.WireKt")
        print("Kotlin passed", flush=True)
    print(len(VECTORS), "Rust oracle vectors and one cross-slot refusal per client")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--targets", nargs="+", choices=TARGETS, default=TARGETS)
    args = parser.parse_args()
    dest = args.out.resolve()
    dest.mkdir(parents=True, exist_ok=True)
    drivers(source(args.cli.resolve(), dest), dest)
    execute(dest, args.targets)
