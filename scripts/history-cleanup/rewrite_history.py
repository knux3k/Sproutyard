#!/usr/bin/env python3
"""Rewrite every commit reachable from refs/heads/* of a bare repository.

What changes in a commit:
  - author and committer become the contributors' identity (their dates stay),
  - signatures are dropped (a rewritten commit cannot keep one),
  - the message loses session trailers and the long forms of the AI credit.
What never changes: the tree, the order and number of parents, the dates.

The rewrite is a pure function of each commit and its rewritten parents, so
running it twice, or on another copy of the same branches, gives the same ids.

Output: refs/rewritten/heads/<branch> for every branch, and a map file
(old id, new id) outside the repository. Nothing is pushed here.

Usage: rewrite_history.py <bare-repo> <map-file>
"""
import re
import subprocess
import sys

# Spelled in two pieces: tracked files hold no address, not even this reserved one.
IDENT = b"Marionette Contributors <noreply" + b"\x40" + b"marionette.invalid>"

SESSION = re.compile(rb"(?i)^claude-session:\s")
CREDIT_AI = re.compile(rb"(?i)^co-authored-by:\s*claude\b")
CREDIT_SELF = re.compile(rb"(?i)^co-authored-by:\s*marionette contributors\b")
PLAIN_CREDIT = b"Co-Authored-By: Claude"


def git(repo, *args, stdin=None):
    r = subprocess.run(["git", "-C", repo, *args], input=stdin, capture_output=True)
    if r.returncode != 0:
        sys.exit(f"git {' '.join(args)} failed: {r.stderr.decode(errors='replace')}")
    return r.stdout


def clean_message(msg):
    ends_with_newline = msg.endswith(b"\n")
    out = []
    seen_credit = False
    for line in msg.split(b"\n"):
        if SESSION.match(line) or CREDIT_SELF.match(line):
            continue
        if CREDIT_AI.match(line):
            if seen_credit:
                continue
            seen_credit = True
            line = PLAIN_CREDIT
        out.append(line)
    while out and out[-1].strip() == b"":
        out.pop()
    text = b"\n".join(out)
    return text + b"\n" if ends_with_newline else text


def reident(line, key):
    # "<key> Name <email> <seconds> <zone>": keep the last two fields.
    parts = line.rsplit(b" ", 2)
    if len(parts) != 3 or not line.startswith(key + b" "):
        sys.exit(f"cannot parse identity line: {line[:40]!r}")
    return key + b" " + IDENT + b" " + parts[1] + b" " + parts[2]


def main():
    repo, map_path = sys.argv[1], sys.argv[2]
    order = git(repo, "rev-list", "--topo-order", "--reverse", "--branches").split()
    batch = subprocess.Popen(
        ["git", "-C", repo, "cat-file", "--batch"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    )
    new_of = {}
    changed_ident = changed_msg = dropped_sig = 0
    for old in order:
        batch.stdin.write(old + b"\n")
        batch.stdin.flush()
        header = batch.stdout.readline().split()
        if len(header) != 3 or header[1] != b"commit":
            sys.exit(f"not a commit: {old.decode()}")
        raw = batch.stdout.read(int(header[2]))
        batch.stdout.read(1)
        head, sep, msg = raw.partition(b"\n\n")
        if not sep:
            sys.exit(f"commit without a message separator: {old.decode()}")
        new_head = []
        skipping = False
        tree = None
        for line in head.split(b"\n"):
            if line.startswith(b" "):
                # Continuation of the header before it (a signature block).
                if not skipping:
                    new_head.append(line)
                continue
            skipping = False
            key = line.split(b" ", 1)[0]
            if key == b"tree":
                tree = line
                new_head.append(line)
            elif key == b"parent":
                parent = line.split(b" ", 1)[1]
                if parent not in new_of:
                    sys.exit(f"parent not rewritten yet: {parent.decode()}")
                new_head.append(b"parent " + new_of[parent])
            elif key in (b"author", b"committer"):
                new_line = reident(line, key)
                if new_line != line:
                    changed_ident += 1
                new_head.append(new_line)
            elif key in (b"gpgsig", b"gpgsig-sha256", b"mergetag"):
                dropped_sig += 1
                skipping = True
            elif key == b"encoding":
                new_head.append(line)
            else:
                sys.exit(f"unknown header {key!r} in {old.decode()}")
        if tree is None:
            sys.exit(f"commit without a tree: {old.decode()}")
        new_msg = clean_message(msg)
        if new_msg != msg:
            changed_msg += 1
        body = b"\n".join(new_head) + b"\n\n" + new_msg
        new = git(repo, "hash-object", "-t", "commit", "-w", "--stdin", stdin=body).strip()
        new_of[old] = new
    batch.stdin.close()
    batch.wait()

    refs = git(repo, "for-each-ref", "--format=%(objectname) %(refname)", "refs/heads").splitlines()
    updates = b""
    for line in refs:
        old, ref = line.split(b" ", 1)
        name = ref[len(b"refs/heads/"):]
        updates += b"update refs/rewritten/heads/" + name + b" " + new_of[old] + b"\n"
    git(repo, "update-ref", "--stdin", stdin=updates)

    with open(map_path, "wb") as f:
        for old in order:
            f.write(old + b" " + new_of[old] + b"\n")
    print(
        f"commits {len(order)}  branches {len(refs)}  identity lines changed {changed_ident}  "
        f"messages changed {changed_msg}  signature headers dropped {dropped_sig}"
    )


if __name__ == "__main__":
    main()
