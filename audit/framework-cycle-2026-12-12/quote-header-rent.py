"""Read finalized devnet rent minima at the exact measured program and account sizes."""

import argparse
import json
from pathlib import Path
import time
import urllib.request


URL = "https://api.devnet.solana.com"


def rpc(method, params):
    body = json.dumps(dict(jsonrpc="2.0",id=1,method=method,params=params)).encode()
    request = urllib.request.Request(URL,data=body,headers={"Content-Type":"application/json","User-Agent":"Hopper-benchmark"})
    for attempt in range(4):
        try:
            with urllib.request.urlopen(request,timeout=25) as response:
                result = json.load(response)
            if "error" in result:
                raise RuntimeError(result["error"])
            return result["result"]
        except (OSError,RuntimeError):
            if attempt==3:
                raise
            time.sleep(2**attempt)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("comparison",type=Path)
    parser.add_argument("output",type=Path)
    args = parser.parse_args()
    rows = json.loads(args.comparison.read_bytes())["comparison"]
    sizes = set()
    programs, accounts = {}, {}
    for row in rows:
        if row["peer"] != "hopper":
            continue
        before, after = [row["folded"][name] + 45 for name in ("beforeBytes","afterBytes")]
        sizes.update((before,after))
        programs[row["case"]] = dict(beforeProgramDataBytes=before,afterProgramDataBytes=after)
        accounts.update({name:layout["bytes"] for name,layout in row["layouts"].items()})
    assert len(programs)==4 and len(accounts)==5
    sizes.update(accounts.values())
    commitment = {"commitment":"finalized"}
    genesis = rpc("getGenesisHash",[])
    assert genesis == "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG"
    start = rpc("getSlot",[commitment])
    quotes = {n:rpc("getMinimumBalanceForRentExemption",[n,commitment]) for n in sorted(sizes)}
    end = rpc("getSlot",[commitment])
    for value in programs.values():
        value["beforeMinimumLamports"] = quotes[value["beforeProgramDataBytes"]]
        value["afterMinimumLamports"] = quotes[value["afterProgramDataBytes"]]
    report = dict(rpc=URL,genesis=genesis,commitment="finalized",firstSlot=start,lastSlot=end,
                  programDataMetadataBytes=45,programs=programs,accountSizes=accounts,minimumLamportsBySize=quotes)
    args.output.write_text(json.dumps(report,indent=2)+"\n",encoding="utf8")
    print(start, end, programs)
