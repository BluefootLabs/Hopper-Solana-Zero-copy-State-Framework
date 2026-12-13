"""Refresh the measured Git references and the newest published release for each peer."""

import concurrent.futures
from datetime import datetime, timezone
import json
from pathlib import Path
import subprocess
import urllib.request


def check(peer):
    repo = peer["repo"]
    remote = f"https://github.com/{repo}.git"
    response = subprocess.run(["git", "ls-remote", "--symref", remote, "HEAD", "refs/heads/*", "refs/tags/*"],
                              capture_output=True, text=True, check=True, timeout=90)
    refs = dict(tuple(reversed(line.split("\t"))) for line in response.stdout.splitlines() if "\t" in line)
    default = next(line.split()[1].removeprefix("refs/heads/") for line in response.stdout.splitlines() if line.startswith("ref: "))
    pinned = {name:refs.get(name+"^{}", refs[name]) for name in peer["refs"]}
    request = urllib.request.Request(f"https://api.github.com/repos/{repo}/releases?per_page=100",
                                     headers={"User-Agent":"Hopper-framework-comparison", "Accept":"application/vnd.github+json"})
    with urllib.request.urlopen(request,timeout=45) as fetched:
        releases = json.load(fetched)
    published = [r for r in releases if r.get("published_at") and not r["draft"]]
    first = published[0]["tag_name"] if published else None
    latest = max(published, key=lambda r:r["published_at"], default=None)
    return dict(repo=repo,defaultBranch=default,refs=pinned,allTags=sorted(name[10:] for name in refs
                if name.startswith("refs/tags/") and not name.endswith("^{}")),
                firstListedRelease=first, mostRecentlyPublishedRelease=latest["tag_name"] if latest else None,
                newestReleaseURL=latest["html_url"] if latest else None,
                newestReleasePublishedAt=latest["published_at"] if latest else None,
                measuredRefsMatch=pinned==peer["refs"],defaultBranchMatches=default==peer["defaultBranch"],
                firstListedReleaseMatches=first==peer["newestGitHubRelease"])


if __name__ == "__main__":
    here = Path(__file__).resolve().parent
    previous = json.loads((here.parent / "framework-cycle-2026-12-11/refs.json").read_bytes())
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        peers = list(pool.map(check, previous["peers"]))
    record = dict(observedUTC=datetime.now(timezone.utc).isoformat(), previous="../framework-cycle-2026-12-11/refs.json", peers=peers)
    (here / "refs.json").write_text(json.dumps(record,indent=2)+"\n",encoding="utf8")
    for peer in peers:
        print(peer["repo"], peer["measuredRefsMatch"], peer["defaultBranchMatches"], peer["firstListedRelease"], peer["firstListedReleaseMatches"])
