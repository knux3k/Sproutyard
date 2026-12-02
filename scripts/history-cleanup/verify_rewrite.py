#!/usr/bin/env python3
"""Check a rewrite made by rewrite_history.py. Written apart from it on purpose.

Usage: verify_rewrite.py <bare-repo> <map-file> [forbidden-patterns-file]

Fails (exit 1) unless, for every commit reachable from refs/heads/*:
  - it has a rewritten twin with the same tree, the same number of parents, each
    parent being the twin of the old parent, and the same author and committer dates;
  - the twin carries the contributors' identity twice and no signature;
  - the twin's message has the same subject, differs from the old one only by
    lines the rules remove or shorten, and holds no address, session, model name
    or forbidden pattern;
and every branch has a rewritten ref of the same length whose tip has the same tree.
Prints counts only, never an old identity.
"""
import re
import subprocess
import sys

# Spelled in two pieces: tracked files hold no address, not even this reserved one.
IDENT = b"Marionette Contributors <noreply" + b"\x40" + b"marionette.invalid>"
PLAIN = b"Co-Authored-By: Claude"
REMOVABLE = [
    re.compile(rb"(?i)^claude-session:\s"),
    re.compile(rb"(?i)^co-authored-by:\s*claude\b"),
    re.compile(rb"(?i)^co-authored-by:\s*marionette contributors\b"),
]
BAD = {
    "an address": re.compile(rb"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"),
    "a chat or session link": re.compile(rb"(?i)claude\.ai/"),
    "a session id": re.compile(rb"session_[0-9A-Za-z]{8,}"),
    "a session trailer": re.compile(rb"(?im)^claude-session:"),
    "a model name": re.compile(rb"(?i)\b(opus|sonnet|haiku|fable|mythos)\s*[0-9]"),
    "a long credit line": re.compile(rb"(?im)^co-authored-by:(?!\s*Claude$)"),
}


def git(repo, *args):
    r = subprocess.run(["git", "-C", repo, *args], capture_output=True)
    if r.returncode != 0:
        sys.exit(f"git {' '.join(args)} failed: {r.stderr.decode(errors='replace')}")
    return r.stdout


class Reader:
    def __init__(self, repo):
        self.p = subprocess.Popen(
            ["git", "-C", repo, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )

    def commit(self, oid):
        self.p.stdin.write(oid + b"\n")
        self.p.stdin.flush()
        header = self.p.stdout.readline().split()
        if len(header) != 3 or header[1] != b"commit":
            sys.exit(f"not a commit: {oid.decode()}")
        raw = self.p.stdout.read(int(header[2]))
        self.p.stdout.read(1)
        head, _, msg = raw.partition(b"\n\n")
        fields = {"parent": [], "other": []}
        for line in head.split(b"\n"):
            if line.startswith(b" "):
                continue
            key, _, value = line.partition(b" ")
            key = key.decode()
            if key == "parent":
                fields["parent"].append(value)
            elif key in ("tree", "author", "committer"):
                fields[key] = value
            else:
                fields["other"].append(key)
        return fields, msg


def when(ident):
    return ident.rsplit(b" ", 2)[1:]


def main():
    repo, map_path = sys.argv[1], sys.argv[2]
    forbidden = []
    if len(sys.argv) > 3:
        for line in open(sys.argv[3], encoding="utf-8"):
            line = line.rstrip("\n")
            if line and not line.startswith("#"):
                forbidden.append(line.lower().encode())

    new_of = {}
    for line in open(map_path, "rb"):
        old, new = line.split()
        new_of[old] = new
    olds = git(repo, "rev-list", "--branches").split()
    problems = []
    if set(olds) != set(new_of):
        problems.append(f"map covers {len(new_of)} commits, branches reach {len(olds)}")

    r = Reader(repo)
    same_id = 0
    for old in olds:
        new = new_of.get(old)
        if new is None:
            continue
        if new == old:
            same_id += 1
        fo, mo = r.commit(old)
        fn, mn = r.commit(new)
        tag = old.decode()[:10]
        if fo["tree"] != fn["tree"]:
            problems.append(f"{tag}: tree differs")
        if [new_of.get(p) for p in fo["parent"]] != fn["parent"]:
            problems.append(f"{tag}: parents differ")
        if when(fo["author"]) != when(fn["author"]) or when(fo["committer"]) != when(fn["committer"]):
            problems.append(f"{tag}: a date differs")
        for key in ("author", "committer"):
            if fn[key].rsplit(b" ", 2)[0] != IDENT:
                problems.append(f"{tag}: {key} is not the contributors' identity")
        if fn["other"]:
            problems.append(f"{tag}: extra headers kept: {fn['other']}")
        lo, ln = mo.split(b"\n"), mn.split(b"\n")
        if lo[0] != ln[0]:
            problems.append(f"{tag}: subject line differs")
        kept = [l for l in lo if not any(rx.match(l) for rx in REMOVABLE)]
        rest = [l for l in ln if l != PLAIN]
        while kept and kept[-1].strip() == b"":
            kept.pop()
        while rest and rest[-1].strip() == b"":
            rest.pop()
        if kept != rest:
            problems.append(f"{tag}: message differs by more than the rules allow")
        if ln.count(PLAIN) > 1:
            problems.append(f"{tag}: credit line repeated")
        had_credit = any(REMOVABLE[1].match(l) for l in lo)
        if had_credit != (PLAIN in ln):
            problems.append(f"{tag}: credit line lost or invented")
        for what, rx in BAD.items():
            if rx.search(mn):
                problems.append(f"{tag}: message still holds {what}")
        low = mn.lower()
        for pat in forbidden:
            if pat in low:
                problems.append(f"{tag}: message holds a forbidden pattern")

    branches = git(repo, "for-each-ref", "--format=%(objectname) %(refname)", "refs/heads").splitlines()
    for line in branches:
        old, ref = line.split(b" ", 1)
        name = ref[len(b"refs/heads/"):].decode()
        new = git(repo, "rev-parse", "--verify", f"refs/rewritten/heads/{name}").strip()
        if new != new_of.get(old):
            problems.append(f"branch {name}: rewritten ref does not match the map")
        if git(repo, "rev-list", "--count", old.decode()) != git(repo, "rev-list", "--count", new.decode()):
            problems.append(f"branch {name}: length differs")
        if git(repo, "rev-parse", old.decode() + "^{tree}") != git(repo, "rev-parse", new.decode() + "^{tree}"):
            problems.append(f"branch {name}: tip tree differs")

    # Nothing rewritten may still reach an old commit that had to change.
    new_reach = set(git(repo, "rev-list", "--glob=refs/rewritten/heads/*").split())
    leaked = [o for o in olds if o in new_reach and new_of.get(o) != o]
    if leaked:
        problems.append(f"{len(leaked)} old commits are still reachable from rewritten branches")
    if len(new_reach) != len(olds):
        problems.append(f"rewritten branches reach {len(new_reach)} commits, old ones {len(olds)}")

    print(f"commits checked {len(olds)}  branches {len(branches)}  ids unchanged {same_id}")
    if problems:
        print(f"PROBLEMS: {len(problems)}")
        for p in problems[:40]:
            print("  " + p)
        sys.exit(1)
    print("OK: same trees, same parents, same dates, one identity, clean messages")


if __name__ == "__main__":
    main()
