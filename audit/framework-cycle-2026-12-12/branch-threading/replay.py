from pathlib import Path
import hashlib
import json
import runpy
import struct

import argparse

parser = argparse.ArgumentParser(description="Retarget direct branches through unconditional jumps in sBPF v3 deployment copies and replay the full comparison.")
for name in ("observer", "compact_images", "output"):
    parser.add_argument(name, type=Path)
args = parser.parse_args()
study = Path(__file__).resolve().parents[1]
def read(path):
    return json.loads(path.read_bytes())

def sha(data):
    return hashlib.sha256(data).hexdigest()

# Only JMP-class conditional comparisons and JA. CALL, CALLX, EXIT and
# the continuation of a two-slot immediate are never considered.
branches = {5} | {op | form | 5 for op in (0x10,0x20,0x30,0x40,0x50,0x60,0x70,0xa0,0xb0,0xc0,0xd0)
                 for form in (0,8)}
def rewrite(source):
    out = bytearray(source)
    changes = []
    assert source[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<I",source,48)==(3,)
    ph, = struct.unpack_from("<Q", source, 32)
    stride, count = struct.unpack_from("<HH", source, 54)
    for index in range(count):
        kind,flags,offset,_,_,size = struct.unpack_from("<IIQQQQ",source,ph+index*stride)
        if (kind,flags) != (1,1):
            continue
        assert size % 8 == 0
        words = [source[p:p+8] for p in range(offset,offset+size,8)]
        starts = set()
        pc=0
        while pc<len(words):
            starts.add(pc)
            pc += 2 if words[pc][0]==0x18 else 1
        assert pc==len(words)
        def target(n):
            return n+1+int.from_bytes(words[n][2:4],"little",signed=True)
        for pc in sorted(starts):
            if words[pc][0] not in branches:
                continue
            old=target(pc)
            dest=old
            seen=set()
            while dest in starts and words[dest][:2]==b"\x05\x00" and words[dest][4:]==bytes(4):
                if dest in seen:
                    break
                seen.add(dest)
                dest=target(dest)
            if dest in seen or dest not in starts or dest in (old,pc):
                continue
            delta=dest-pc-1
            if -32768<=delta<=32767:
                struct.pack_into("<h",out,offset+8*pc+2,delta)
                changes.append(dict(segment=index,pc=pc,oldTarget=old,target=dest,hops=len(seen)))
    return bytes(out),changes

baseline = read(study/"compact-headers.json")
previous = read(study/"deployment-flows.json")
by_key = {(r["case"],r["peer"]):r for r in previous["rows"]}
measure = runpy.run_path(str(study/"fold-returns.py"))["measure"]
vm = args.observer
assert sha(vm.read_bytes())==previous["observerSha256"]
folder=args.output
folder.mkdir(exist_ok=True)
result=[]
for row in baseline["comparison"]:
    key=(row["case"],row["peer"])
    fixture=by_key[key]
    for mode in ["packed","folded"]:
        orig = args.compact_images/mode/"grid"/key[0]/key[1]
        [file]=orig.glob("*.so")
        data=file.read_bytes()
        assert sha(data)==row[mode]["compactSha256"]
        new,changes=rewrite(data)
        path=folder/mode/"grid"/key[0]/key[1]/file.name
        path.parent.mkdir(parents=True,exist_ok=True)
        path.write_bytes(new)
        steps,layouts=measure(vm,path,fixture["args"])
        assert layouts==row["layouts"]
        pairs=[]
        for old,step in zip(fixture["instructions"],steps,strict=True):
            assert old["name"]==step["name"] and step["ok"]
            pairs.append(dict(name=step["name"],before=old[mode+"Cu"],after=step["compute_units"]))
        assert len(data)==len(new)
        result.append(dict(case=key[0],peer=key[1],mode=mode,bytes=len(new),original=sha(data),candidate=sha(new),
                           changes=changes,instructions=pairs,layouts=layouts))
assert len(result)==84
(folder/"measurements.json").write_text(json.dumps(dict(observerSha256=sha(vm.read_bytes()), rows=result),indent=2)+"\n",encoding="utf8")
for mode in ["packed","folded"]:
    rows=[r for r in result if r["mode"]==mode]
    pairs=[p for r in rows for p in r["instructions"]]
    print(mode,"edits",sum(len(r["changes"]) for r in rows),"lower",sum(p["after"]<p["before"] for p in pairs),
          "higher",sum(p["after"]>p["before"] for p in pairs),"Hopper",
          [(r["case"],p["name"],p["before"],p["after"]) for r in rows if r["peer"]=="hopper"
           for p in r["instructions"] if p["before"]!=p["after"]])
