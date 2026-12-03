#!/usr/bin/env python3
"""Rewrite a repository's history with rewrite_history.py and replace its branches.

One command for a machine that may push to every branch. Works on Windows and Linux,
standard library and the git command only.

Usage: run_cleanup.py <remote-url> <work-dir> [--dry-run] [--attempts N]

What it does, each attempt from the start:
  1. clone (first time) or fetch every branch of the remote into <work-dir>/repo.git;
  2. rewrite all commits (rewrite_history.py) and check the result (verify_rewrite.py);
  3. build the pack that would travel, to see that it holds the new commits only;
  4. push every rewritten branch over its old twin in ONE all-or-nothing push. Each
     branch carries a lease: the remote must still hold the id that was rewritten, or
     the whole push is refused and nothing changes. Only then is the attempt repeated.
With --dry-run step 4 contacts the remote and checks the leases but changes nothing.

Prints counts and branch names only, never an author or an address.
Exit codes: 0 done, 2 rewrite or check failed, 3 push refused for another reason than a
moved branch, 4 branches kept moving.
"""
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

# Never wait for a person: a missing sign-in must fail, not open a window or a prompt.
ENV = dict(os.environ, GIT_TERMINAL_PROMPT="0", GCM_INTERACTIVE="Never")


def git(repo, *args, stdin=None, check=True):
    cmd = ["git"] + (["-C", repo] if repo else []) + list(args)
    r = subprocess.run(cmd, input=stdin, capture_output=True, env=ENV)
    if check and r.returncode != 0:
        tail = r.stderr.decode(errors="replace").strip().splitlines()[-8:]
        sys.exit(f"git {args[0]} failed:\n  " + "\n  ".join(tail))
    return r


def heads(repo, prefix):
    out = git(repo, "for-each-ref", "--format=%(objectname) %(refname)", prefix).stdout
    table = {}
    for line in out.decode().splitlines():
        oid, ref = line.split(" ", 1)
        table[ref[len(prefix) + 1:]] = oid
    return table


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    flags = [a for a in sys.argv[1:] if a.startswith("--")]
    if len(args) < 2:
        sys.exit(__doc__)
    url, work = args[0], os.path.abspath(args[1])
    dry = "--dry-run" in flags
    attempts = 6
    hook = None
    for f in flags:
        if f.startswith("--attempts="):
            attempts = int(f.split("=", 1)[1])
        if f.startswith("--test-hook="):
            hook = f.split("=", 1)[1]  # test only: a command run once, before the first push

    os.makedirs(work, exist_ok=True)
    repo = os.path.join(work, "repo.git")
    map_path = os.path.join(work, "id-map.txt")
    patterns = os.path.join(work, "forbidden-patterns.txt")
    if not os.path.isdir(repo):
        print("cloning ...", flush=True)
        git(None, "clone", "--quiet", "--bare", url, repo)
        git(repo, "config", "gc.auto", "0")

    for attempt in range(1, attempts + 1):
        print(f"--- attempt {attempt}", flush=True)
        git(repo, "fetch", "--quiet", "--prune", "origin", "+refs/heads/*:refs/heads/*")
        stale = git(repo, "for-each-ref", "--format=delete %(refname)", "refs/rewritten").stdout
        git(repo, "update-ref", "--stdin", stdin=stale)

        # The forbidden patterns come from the repository itself, as bytes.
        shown = git(repo, "show", "refs/heads/main:docs/ai/forbidden-patterns.txt", check=False)
        with open(patterns, "wb") as f:
            f.write(shown.stdout if shown.returncode == 0 else b"")

        for script, extra in (("rewrite_history.py", []), ("verify_rewrite.py", [patterns])):
            r = subprocess.run([sys.executable, os.path.join(HERE, script), repo, map_path] + extra, env=ENV)
            if r.returncode != 0:
                print(f"{script} failed: stopping, nothing was pushed", flush=True)
                sys.exit(2)

        if attempt == 1:
            # A reachability bitmap lets git see that every tree and file is already on
            # the remote; without one it would send most of the repository again.
            git(repo, "repack", "-a", "-d", "-b", "-q")

        old = heads(repo, "refs/heads")
        new = heads(repo, "refs/rewritten/heads")
        if set(old) != set(new):
            print("branch lists differ: stopping, nothing was pushed", flush=True)
            sys.exit(2)
        changed = sorted(n for n in old if old[n] != new[n])

        revs = "".join(f"^{old[n]}\n" for n in old) + "".join(f"{new[n]}\n" for n in changed)
        pack = git(repo, "pack-objects", "--revs", "--stdout", "--thin", "--delta-base-offset", "-q",
                   stdin=revs.encode()).stdout
        in_pack = int.from_bytes(pack[8:12], "big")
        new_commits = int(git(repo, "rev-list", "--count", "--glob=refs/rewritten/heads/*",
                              "--not", "--glob=refs/heads/*").stdout)
        print(f"branches {len(old)}  to replace {len(changed)}  new commits {new_commits}  "
              f"objects in the pack {in_pack}  pack bytes {len(pack)}", flush=True)
        if in_pack != new_commits:
            print("note: the pack holds more than the new commits; the result is the same, the upload is larger",
                  flush=True)
        if not changed:
            print("nothing to replace: every branch is already rewritten")
            return

        if hook and attempt == 1:
            subprocess.run(hook, shell=True, check=True)

        # A refspec without "+": only a branch whose lease holds is replaced.
        cmd = ["push", "--atomic", "--porcelain"] + (["--dry-run"] if dry else [])
        cmd += [f"--force-with-lease=refs/heads/{n}:{old[n]}" for n in changed]
        cmd += ["origin", "refs/rewritten/heads/*:refs/heads/*"]
        r = git(repo, *cmd, check=False)
        text = (r.stdout + r.stderr).decode(errors="replace")
        marks = {}
        for line in text.splitlines():
            if len(line) > 1 and line[1] == "\t":
                marks[line[0]] = marks.get(line[0], 0) + 1
        print("push result by branch: " + ("  ".join(f"'{k}' x{v}" for k, v in sorted(marks.items())) or "none"),
              flush=True)
        if r.returncode == 0:
            break
        if "stale info" in text:
            moved = [l.split("\t")[1].split(":")[-1] for l in text.splitlines() if "stale info" in l and "\t" in l]
            print(f"refused, nothing changed: {len(moved)} branch(es) moved meanwhile: {' '.join(moved[:5])}",
                  flush=True)
            continue
        print("push refused for another reason, nothing changed. Last lines:")
        for line in text.strip().splitlines()[-12:]:
            print("  " + line)
        sys.exit(3)
    else:
        print("gave up: branches kept moving")
        sys.exit(4)

    if dry:
        print(f"DRY RUN OK: {len(changed)} branches would be replaced; nothing was changed")
        return

    # Read the remote again: every branch must now be its rewritten twin.
    seen = {}
    for line in git(repo, "ls-remote", "--heads", "origin").stdout.decode().splitlines():
        oid, ref = line.split("\t")
        seen[ref[len("refs/heads/"):]] = oid
    wrong = sorted(n for n in new if seen.get(n) != new[n])
    extra = sorted(n for n in seen if n not in new)
    print(f"DONE: {len(new) - len(wrong)} of {len(new)} branches on the remote are rewritten; "
          f"main is now {new.get('main', '?')}")
    if wrong:
        print("moved again since the push (to rewrite in a second pass): " + " ".join(wrong))
    if extra:
        print("created since the fetch (to rewrite in a second pass): " + " ".join(extra))
    print(f"map of old to new ids: {map_path}")


if __name__ == "__main__":
    main()
