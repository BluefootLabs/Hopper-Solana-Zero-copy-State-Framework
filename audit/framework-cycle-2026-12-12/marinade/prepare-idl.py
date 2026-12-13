"""Select the two wire contracts and reachable state types from Marinade SDK 6.1.0."""
from pathlib import Path
import hashlib
import json
import subprocess
import re

lab = Path(__file__).resolve().parent

def digest(ns, name):
    return list(hashlib.sha256((ns+":"+name).encode()).digest()[:8])
def snake(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name).lower()
idl = json.loads(subprocess.check_output(["node", "-p",
    "JSON.stringify(require('@marinade.finance/marinade-ts-sdk/dist/src/programs/idl/types/marinade_finance').IDL)"],
    cwd=lab/"client"))
names = {i["name"]:i for i in idl["types"]}
selected = {}
def ty(kind):
    if isinstance(kind,str):
        return "pubkey" if kind=="publicKey" else kind
    if "defined" in kind:
        name = kind["defined"]
        select(name,names[name]["type"])
        return {"defined":{"name":name}}
    if "array" in kind:
        item,count = kind["array"]
        return {"array":[ty(item),count]}
    raise ValueError(kind)
def fields(xs):
    return [dict(name=snake(x["name"]),type=ty(x["type"])) for x in xs]
def select(name, value):
    if name in selected:
        return
    if value["kind"]=="struct":
        data=dict(kind="struct",fields=fields(value["fields"]))
    else:
        assert value["kind"]=="enum"
        data=dict(kind="enum",variants=[dict(name=v["name"], **({"fields":fields(v["fields"])} if "fields" in v else {}))
                                         for v in value["variants"]])
    selected[name] = dict(name=name,type=data)
state = next(x for x in idl["accounts"] if x["name"]=="state")
select("State", state["type"])
instructions = [dict(name=i["name"], discriminator=digest("global",i["name"]), args=i["args"],
                     accounts=[dict(name=snake(a["name"]),writable=a["isMut"],signer=a["isSigner"])
                               for a in i["accounts"]]) for i in idl["instructions"] if i["name"] in ("pause","resume")]
events = []
for event in idl["events"]:
    if event["name"] in ("EmergencyPauseEvent","ResumeEvent"):
        select(event["name"],dict(kind="struct",fields=event["fields"]))
        events.append(dict(name=event["name"],discriminator=digest("event",event["name"])))
program = "MarBmsSgKXdrN1egZf5sqe1TMai9K1rChYNDJgjq7aD"
reduced=dict(address=program,metadata=dict(name="marinade_finance",version=idl["version"],spec="0.1.0"),
             instructions=instructions,accounts=[dict(name="State",discriminator=digest("account","State"))],
             events=events,types=list(selected.values()))
(lab/"port/idl.json").write_text(json.dumps(reduced,indent=2)+"\n",encoding="utf8")
print("pause and resume", instructions[0]["discriminator"], instructions[1]["discriminator"])
