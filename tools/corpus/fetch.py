#!/usr/bin/env python3
"""Fetches the model corpus of sources.json into a cache folder (AST-2, decision 0542).

    python3 -I tools/corpus/fetch.py <cache-dir> [source-name ...]

Each source is fetched at its pinned commit with a blobless sparse checkout, its files with the
wanted extensions are copied under <cache-dir>/<source>/ (a glTF's .bin and image files too),
and <cache-dir>/corpus.lock.json records every file's size and SHA-256. A source already
fetched at the same commit is not fetched again. Files over max_file_bytes are left out.
Nothing here is committed: the cache is bounded by sources.json and lives outside the repo.
"""
import hashlib, json, os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
COMPANIONS = {".bin", ".png", ".jpg", ".jpeg", ".ktx2", ".webp", ".tga", ".bmp"}


def run(args, cwd=None):
    subprocess.run(args, cwd=cwd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)


def licence_ok(text, allowed):
    """True when every licence id listed for the model files is in `allowed`."""
    block = text.split("This file and all other metadocumentation", 1)[0]
    ids = re.findall(r'SPDX license identifier: "([^"]+)"', block)
    return bool(ids) and all(i in allowed for i in ids)


def fetch(src, cfg, dest):
    work = tempfile.mkdtemp(prefix="corpus-")
    try:
        run(["git", "init", "-q", work])
        run(["git", "remote", "add", "origin", src["url"]], work)
        run(["git", "config", "core.sparseCheckout", "true"], work)
        with open(os.path.join(work, ".git", "info", "sparse-checkout"), "w") as f:
            f.write("\n".join("/" + p + "/" for p in src["paths"]) + "\n")
        run(["git", "fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", src["commit"]], work)
        run(["git", "checkout", "-q", "FETCH_HEAD"], work)
        exts = {"." + e for e in src["extensions"]}
        out = []
        for root, _dirs, files in os.walk(work):
            if os.sep + ".git" in root:
                continue
            if src.get("per_model_licence"):
                lic = os.path.join(root, "LICENSE.md")
                parent = os.path.dirname(root)
                lic_dir = root if os.path.exists(lic) else None
                # Models/<Name>/<variant>/file: the licence sits in Models/<Name>.
                if lic_dir is None and os.path.exists(os.path.join(parent, "LICENSE.md")):
                    lic_dir = parent
                if lic_dir is None:
                    continue
                with open(os.path.join(lic_dir, "LICENSE.md"), encoding="utf-8", errors="replace") as f:
                    if not licence_ok(f.read(), set(cfg["licence_ids"])):
                        continue
            for name in files:
                ext = os.path.splitext(name)[1].lower()
                path = os.path.join(root, name)
                if os.path.getsize(path) > cfg["max_file_bytes"]:
                    continue
                if ext in exts or ext in COMPANIONS:
                    rel = os.path.relpath(path, work)
                    # One copy per model: the glTF-Binary variant (the others are separate,
                    # embedded, compressed or quantised copies of the same model).
                    if src.get("per_model_licence") and "/glTF-Binary/" not in "/" + rel:
                        continue
                    out.append(rel)
        shutil.rmtree(dest, ignore_errors=True)
        for rel in sorted(out):
            target = os.path.join(dest, rel)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            shutil.copy2(os.path.join(work, rel), target)
        return sorted(out)
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    cache = os.path.abspath(sys.argv[1])
    wanted = set(sys.argv[2:])
    with open(os.path.join(HERE, "sources.json")) as f:
        cfg = json.load(f)
    os.makedirs(cache, exist_ok=True)
    lock_path = os.path.join(cache, "corpus.lock.json")
    lock = {}
    if os.path.exists(lock_path):
        with open(lock_path) as f:
            lock = json.load(f)
    for src in cfg["sources"]:
        if wanted and src["name"] not in wanted:
            continue
        have = lock.get(src["name"], {})
        if have.get("commit") == src["commit"] and have.get("files"):
            print(f"{src['name']}: cached ({len(have['files'])} files)")
            continue
        dest = os.path.join(cache, src["name"])
        files = fetch(src, cfg, dest)
        entries = {}
        for rel in files:
            with open(os.path.join(dest, rel), "rb") as fh:
                data = fh.read()
            entries[rel] = {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
        lock[src["name"]] = {"commit": src["commit"], "licence": src["licence"], "files": entries}
        with open(lock_path, "w") as f:
            json.dump(lock, f, indent=1, sort_keys=True)
        print(f"{src['name']}: {len(files)} files")


main()
