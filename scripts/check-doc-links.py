"""Check inline links in framework guides and READMEs without network access."""
import argparse
import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
LINK = re.compile(r"\]\(\s*(?:<([^>]+)>|([^\s)]+))")
REPO_PATH = re.compile(
    r"^/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/(?:blob|tree)/main/(.*)$",
    re.IGNORECASE,
)


def documents():
    names = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z", "*.md"], cwd=ROOT
    )
    for name in names.decode("utf-8").split("\0"):
        if not name:
            continue
        path = Path(name)
        if (len(path.parts) == 1 and name in ("README.md", "BENCHMARKS.md", "CHANGELOG.md")
                or path.parts[0] == "docs"
                or path.name == "README.md" and path.parts[0] in ("crates", "tools", "examples")):
            if (ROOT / path).is_file():
                yield path


def links(document):
    fence = None
    for number, line in enumerate(document.splitlines(), 1):
        stripped = line.lstrip()
        marker = re.match(r"^(\x60{3,}|~{3,})", stripped)
        if marker:
            run = marker[1]
            if fence is None:
                fence = run
            elif run.startswith(fence) and not stripped[len(run):].strip():
                fence = None
        elif fence is None:
            for match in LINK.finditer(line):
                yield number, match[1] or match[2]


def website_routes(website, errors):
    index = (website / "lib/docs.ts").read_text(encoding="utf-8")
    # DocMeta objects have literal slug and sourcePath fields. Descriptions can
    # span lines or contain template-string interpolation.
    entries = re.split(r"^\s*slug:\s*'([^']+)',", index, flags=re.MULTILINE)[1:]
    if not entries:
        errors.append("Website documentation index is empty or unreadable")
    routes = set()
    for slug, metadata in zip(entries[::2], entries[1::2]):
        path = re.search(r"^\s*sourcePath:\s*'([^']+)',", metadata, re.MULTILINE)
        if not path:
            errors.append(f"{slug}: missing sourcePath in website index")
            continue
        source = path[1]
        route = "/docs/" + slug
        if route in routes:
            errors.append(f"Duplicate website route: {route}")
        routes.add(route)
        if not (website / "content/docs" / (slug + ".md")).is_file():
            errors.append(f"{route}: missing website content")
        if not (ROOT / source).is_file():
            errors.append(f"{route}: missing framework source {source}")
    redirects = (website / "next.config.mjs").read_text(encoding="utf-8")
    redirect_routes = set(re.findall(r"source:\s*'(/docs/[^']+)'", redirects))
    guide_count = len(routes)
    routes.update(redirect_routes)
    for directory in ("app", "components", "content/docs"):
        for page in (website / directory).rglob("*"):
            if page.suffix not in (".md", ".tsx", ".ts"):
                continue
            content = page.read_text(encoding="utf-8")
            if page.suffix == ".md":
                refs = links(content)
            else:
                refs = ((i, m[1]) for i, line in enumerate(content.splitlines(), 1)
                        for m in re.finditer(r"""['"](/docs/[a-z0-9/\-]+)['"#?]""", line))
            for row, href in refs:
                url = urlsplit(href)
                if url.netloc and url.hostname != "hopperzero.dev":
                    continue
                route = url.path.rstrip("/")
                if route.startswith("/docs/") and route not in routes:
                    errors.append(f"{page.relative_to(website)}:{row}: {href}")
    print(f"Checked {guide_count} website guide routes and their source mappings.")
    return routes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--website", type=Path, help="also check links to Hopper website docs")
    args = parser.parse_args()
    errors = []
    routes = website_routes(args.website, errors) if args.website else set()
    docs = sorted(documents())
    checked = 0
    for doc in docs:
        for row, href in links((ROOT / doc).read_text(encoding="utf-8")):
            url = urlsplit(href)
            path = unquote(url.path)
            if not path:
                continue
            if not url.scheme and not url.netloc:
                target = ROOT / path.lstrip("/") if path.startswith("/") else ROOT / doc.parent / path
                ok = target.exists()
            elif url.hostname == "github.com" and (match := REPO_PATH.match(path)):
                ok = (ROOT / match[1]).exists()
            elif args.website and url.hostname == "hopperzero.dev" and path.startswith("/docs/"):
                ok = path.rstrip("/") in routes
            else:
                continue
            checked += 1
            if not ok:
                errors.append(f"{doc.as_posix()}:{row}: {href}")
    print(f"Checked {checked} link destinations across {len(docs)} guides and READMEs.")
    for error in errors:
        print(error)
    return int(bool(errors))


if __name__ == "__main__":
    raise SystemExit(main())
