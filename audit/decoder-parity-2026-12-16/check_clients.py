"""Execute the generated decoder checks over the same input corpus."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
NAMES = ["Sluice", "Lock", "Gate", "Offer", "OfferWide"]
SNAKE = ["sluice", "lock", "gate", "offer", "offer_wide"]


def corpus(layouts):
    assert [(row["name"], row["totalSize"], row.get("finalTag")) for row in layouts] == [
        ("Sluice", 9, None), ("Lock", 41, 131), ("Gate", 42, 128),
        ("Offer", 41, 190), ("OfferWide", 51, 162),
    ]
    for i, row in enumerate(layouts):
        size = row["totalSize"]
        tag = row.get("finalTag")
        signing = row["name"] in ("Gate", "Offer", "OfferWide")
        # Vary the first byte, the penultimate byte, the tag, and the size independently.
        cases = set()
        for value in range(256):
            cases.add((size, value, 254, tag or 0))
            cases.add((size, 0, value, tag or 0))
            cases.add((size, 0, 254, value))
        cases.add((size - 1, 0, 254, tag or 0))
        cases.add((size + 1, 0, 254, tag or 0))
        cases.add((size, 0, 0, 0))
        for n, first, prev, last in sorted(cases):
            ok = n == size and (tag is None or tag == last) and (not signing or prev != 0)
            yield f"{i} {n} {first} {prev} {last} {int(ok)}\n"


def guards(text, kotlin=False):
    # The two TS targets and Kotlin put the byte checks in standalone functions.
    # Use them verbatim so their transport packages aren't needed.
    code = []
    for name in NAMES:
        size = name.upper() + "_SIZE"
        pattern = rf"^const val {size}:.*" if kotlin else rf"^export const {size} =.*"
        code.append(re.search(pattern, text, re.M)[0])
        prefix = "fun" if kotlin else "export function"
        code.append(re.search(rf"^{prefix} assert{name}Layout\(.*?^\}}", text, re.S | re.M)[0])
    return "\n".join(code) + "\n"


def check_manager(executable, layouts):
    calls = 0
    for row in layouts:
        if row["name"] not in ("Gate", "Offer", "OfferWide"):
            continue
        for bump, wrong_tag in [(254, False), (0, False), (0, True)]:
            data = bytearray(row["totalSize"])
            data[-2], data[-1] = bump, row["finalTag"] ^ wrong_tag
            valid = bump != 0 and not wrong_tag
            for action in ("identify", "decode"):
                result = subprocess.run(
                    [executable, "manager", action, "manifest.json", data.hex()],
                    capture_output=True, text=True, encoding="utf-8",
                )
                text = result.stdout + result.stderr
                expected = 0 if action == "identify" or valid else 1
                assert result.returncode == expected, text
                if action == "identify":
                    label = f"MATCH: {row['name']} v1" if valid else "NO MATCH"
                    assert label in text, text
                assert ("signing bump is zero" in text) == (bump == 0 and not wrong_tag), text
                assert "Header disc" not in text and "layout_id=" not in text, text
                calls += 1
    assert calls == 18
    print("Hopper CLI", calls, "passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("generated", type=Path, help="directory emitted by the headerless_layouts test")
    parser.add_argument("--typescript", type=Path, required=True)
    parser.add_argument("--hopper", type=Path, help="also test manager identify and decode")
    parser.add_argument("--go", default="go")
    parser.add_argument("--cc", default="gcc")
    parser.add_argument("--kotlinc", default="kotlinc")
    args = parser.parse_args()
    typescript = str(args.typescript.resolve())
    hopper = args.hopper.resolve() if args.hopper else None
    folder = args.generated.resolve()
    os.chdir(folder)

    def src(file):
        return Path(file).read_text(encoding="utf-8")

    layouts = json.loads(src("manifest.json"))["layouts"]
    rows = list(corpus(layouts))
    if hopper:
        check_manager(hopper, layouts)
    data = "".join(rows)
    expected = "".join(line[-2] for line in rows)
    modes = {}
    suffix = ".exe" if os.name == "nt" else ""

    def write(file, text):
        Path(file).write_text(text, encoding="utf-8", newline="\n")

    def run(*cmd):
        subprocess.run(cmd, check=True)

    def check(name, *cmd):
        result = subprocess.run(cmd, input=data, text=True, stdout=subprocess.PIPE, check=True)
        actual = result.stdout.strip()
        if name == "Go":
            assert actual.endswith("PASS")
            actual = actual.removesuffix("PASS").strip()
        if expected != actual:
            for i, (a, b) in enumerate(zip(expected, actual)):
                if a != b:
                    raise AssertionError(f"{name} row {i}: {rows[i]} returned {b}")
            raise AssertionError(f"{name} emitted {len(actual)} verdicts for {len(expected)} inputs")
        modes[name] = len(actual)
        print(name, len(actual), "passed", flush=True)

    write("check_py.py", '''import sys
import client
types = [client.Sluice, client.Lock, client.Gate, client.Offer, client.OfferWide]
for line in sys.stdin:
    i, n, first, prev, last, _ = map(int, line.split())
    buf = bytearray(n)
    buf[0], buf[-2], buf[-1] = first, prev, last
    try:
        types[i].decode(bytes(buf))
    except ValueError:
        print(0, end="")
    else:
        print(1, end="")
''')
    check("Python", sys.executable, "-B", "check_py.py")

    write("check.c", '''#include <stdio.h>
#include "client.h"
int main(void) {
    int i, n, first, prev, last, ignored;
    while (scanf("%d%d%d%d%d%d", &i,&n,&first,&prev,&last,&ignored) == 6) {
        uint8_t buf[64] = {0};
        buf[0]=first; buf[n-2]=prev; buf[n-1]=last;
        HopperClientError e;
        switch (i) {
''' + "".join(f"case {i}: {{ Hopper{name} out; e=hopper_decode_{snake}(buf,n,&out); break; }}\n"
              for i, (name, snake) in enumerate(zip(NAMES, SNAKE))) + '''
        default: return 1;
        }
        putchar(e==HOPPER_CLIENT_OK ? '1' : '0');
    }
    return 0;
}
''')
    run(args.cc, "-std=c11", "-O2", "check.c", "-o", "check_c" + suffix)
    check("C", str(folder / ("check_c" + suffix)))

    write("check_go_test.go", '''package hopperclient
import ("bufio"; "fmt"; "os"; "testing")
func TestWire(t *testing.T) {
    in := bufio.NewReader(os.Stdin)
    var i,n,first,prev,last,ignored int
    for {
        if _,e:=fmt.Fscan(in,&i,&n,&first,&prev,&last,&ignored);e!=nil { break }
        b:=make([]byte,n); b[0]=byte(first); b[n-2]=byte(prev); b[n-1]=byte(last)
        var err error
        switch i {
''' + "".join(f"case {i}: _,err=Decode{name}(b)\n" for i,name in enumerate(NAMES)) + '''
        }
        if err==nil {fmt.Print(1)} else {fmt.Print(0)}
    }
    fmt.Println()
}
''')
    run(args.go, "test", "-c", "-o", "check_go" + suffix, "client.go", "check_go_test.go")
    check("Go", str(folder / ("check_go" + suffix)))

    write("run.cjs", '''const fs = require("fs"), ts = require(process.argv[2]);
const input = fs.readFileSync(process.argv[3], "utf8");
const output = ts.transpileModule(input, {compilerOptions: {module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2020}, reportDiagnostics:true});
if (output.diagnostics.length) throw Error("TypeScript compilation failed");
fs.writeFileSync("guards.cjs", output.outputText);
const g = require("./guards.cjs");
const readers = ["Sluice","Lock","Gate","Offer","OfferWide"].map(n=>g["assert"+n+"Layout"]);
if (!readers.every(fn=>typeof fn==="function")) throw Error("Missing guard");
for (const line of fs.readFileSync(0, "utf8").trim().split("\\n")) {
    const [i,n,first,prev,last] = line.split(" ").map(Number);
    const b = new Uint8Array(n); b[0]=first; b[n-2]=prev; b[n-1]=last;
    try { readers[i](b); process.stdout.write("1"); }
    catch(e) { if(!e.message.startsWith("Hopper ")) throw e; process.stdout.write("0"); }
}
''')
    for name in ("client.ts", "kit.ts"):
        write("guards.ts", guards(src(name)))
        check(name + " guards", "node", "run.cjs", typescript, "guards.ts")

    write("Guards.kt", guards(src("Client.kt"), True) + '''
fun main() {
    val readers = listOf(::assertSluiceLayout, ::assertLockLayout, ::assertGateLayout,
        ::assertOfferLayout, ::assertOfferWideLayout)
    generateSequence(::readLine).forEach { line ->
        val (i,n,first,prev,last) = line.split(" ").map(String::toInt)
        val b = ByteArray(n)
        b[0]=first.toByte(); b[n-2]=prev.toByte(); b[n-1]=last.toByte()
        try { readers[i](b); print("1") } catch (e: IllegalArgumentException) { print("0") }
    }
}
''')
    run(args.kotlinc, "Guards.kt", "-include-runtime", "-d", "guards.jar")
    check("Kotlin guards", "java", "-jar", "guards.jar")

    write("Cargo.toml", '''[package]
name = "check-decoders"
version = "0.1.0"
edition = "2021"
[workspace]
[[bin]]
name = "check-decoders"
path = "check.rs"
[dependencies]
solana-instruction = "=3.5.1"
solana-pubkey = "=4.4.0"
''')
    write("check.rs", '''#![allow(dead_code, unused_imports)]
extern crate self as solana_program;
pub mod pubkey {pub use solana_pubkey::*;}
pub mod instruction {pub use solana_instruction::*;}
mod client;
fn main() {
    for line in std::io::stdin().lines() {
        let args: Vec<usize> = line.unwrap().split_whitespace().map(|v|v.parse().unwrap()).collect();
        let [i,n,first,prev,last,_] = args[..] else {panic!()};
        let mut b=vec![0; n]; b[0]=first as u8; b[n-2]=prev as u8; b[n-1]=last as u8;
        let ok = match i {
''' + "".join(f"{i} => client::decode_{name}(&b).is_ok(),\n" for i,name in enumerate(SNAKE)) + '''
            _ => unreachable!(),
        };
        print!("{}", u8::from(ok));
    }
}
''')
    write("Cargo.lock", src(HERE / "rust-client.lock"))
    check("Rust", "cargo", "run", "--quiet", "--offline", "--locked")
    hashes = {file: hashlib.sha256(src(file).encode()).hexdigest()
              for file in ("client.rs","client.py","client.go","Client.kt","client.h","client.ts","kit.ts","manifest.json")}
    write("client-results.json", json.dumps({
        "clientSha256LF": hashes, "corpusSha256": hashlib.sha256(data.encode()).hexdigest(),
        "passed": modes, "validPerTarget": expected.count("1"), "invalidPerTarget": expected.count("0"),
    }, indent=2) + "\n")
    assert json.loads(src("client-results.json")) == json.loads(src(HERE / "clients.json"))


if __name__ == "__main__":
    main()
