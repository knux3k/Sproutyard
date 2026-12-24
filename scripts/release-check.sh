#!/bin/sh
# The release check (decision 0700, package DOC-5): one command that says whether main (or a
# release branch) can be tagged. Run it from the repository root.
#
#   scripts/release-check.sh [--base <tag>] [--bin <sproutyard>] [--only <steps>]
#                            [--expect-targets <names>] [--publish-required]
#
# Steps (all run by default; `--only changelog,surface` picks some):
#   changelog  every commit since the base tag is in the changelog section of the release
#   surface    the promised surface (docs/ai/reference/surface.txt) added, changed, removed
#   semver     cargo-semver-checks over the supported Rust surface (engine-sdk); skipped
#              with a note when the tool is not installed (CI installs it)
#   starters   the release binary makes both starter games and their tests pass
#   packages   the binary packages a starter game for every target this machine can build;
#              `--expect-targets a,b` fails when one of those cannot be built here
#   publish    a dry run of `cargo publish --workspace`; reported, and a failure only fails
#              the check with `--publish-required` (no crate is published yet, see 0700)
#
# The base tag is the newest `v*` tag before HEAD. A commit is covered when its pull request number
# (`#123`), package id (`PLT-3`) or short hash appears in the changelog section being
# released; a commit with no user-visible change is listed on a line `Internal: #123, PLT-4`.
# That section is `## [<Cargo.toml version>]` when the changelog has it and no earlier commit
# carries that tag (a release branch, or the tagged commit itself), else `## [Unreleased]`.
#
# Exit 0 when no step says FAIL. Prints one line per step and a receipt at the end.
set -u

base="" bin="" only="" expect="" publish_required=0
while [ $# -gt 0 ]; do
    case $1 in
        --base) base=$2; shift 2 ;;
        --bin) bin=$2; shift 2 ;;
        --only) only=$2; shift 2 ;;
        --expect-targets) expect=$2; shift 2 ;;
        --publish-required) publish_required=1; shift ;;
        -h|--help) sed -n '2,26p' "$0"; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

fails=0
receipt=""
want() { [ -z "$only" ] || case ",$only," in *",$1,"*) true ;; *) false ;; esac; }
say() { printf '%s\n' "$*"; }
note() { receipt="$receipt$*
"; say "$*"; }
fail() { fails=$((fails + 1)); note "FAIL  $*"; }

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
[ -n "$base" ] || base=$(git tag --list 'v*' --sort=-version:refname --no-contains HEAD | head -n 1)
if [ -z "$base" ] || ! git rev-parse -q --verify "refs/tags/$base" >/dev/null; then
    say "no base tag found (fetch tags: git fetch --tags); steps that compare are skipped"
    base=""
fi
note "release check: version $version, base ${base:-none}, commit $(git rev-parse --short HEAD)"

# ---- changelog ----------------------------------------------------------------------------
if want changelog; then
    if [ -z "$base" ]; then
        note "skip  changelog: no base tag"
    else
        heading="Unreleased"
        if grep -q "^## \[$version\]" CHANGELOG.md && ! git tag --list "v$version" --merged "HEAD~1" | grep -q .; then
            heading=$version
        fi
        section=$(awk -v h="## [$heading]" 'index($0, "## [") == 1 { p = (index($0, h) == 1); next } p' CHANGELOG.md)
        missing=""
        count=0
        # First-parent history: one entry per merged pull request (squash merges). A merge commit
        # (the one a pull request run checks out) has no change of its own.
        for line in $(git log --first-parent --no-merges --format='%h|%s' "$base..HEAD" | tr ' ' '\037'); do
            line=$(printf '%s' "$line" | tr '\037' ' ')
            hash=${line%%|*}
            subject=${line#*|}
            # The release commit itself: its pull request's number is not known when the section
            # is written.
            case $subject in "Release $version" | "Release $version (#"*")") continue ;; esac
            count=$((count + 1))
            pr=$(printf '%s' "$subject" | sed -n 's/.*(#\([0-9][0-9]*\))$/\1/p')
            pkg=$(printf '%s' "$subject" | sed -n 's/^\([A-Z][A-Z0-9]*-[0-9][0-9]*\)[:, ].*/\1/p')
            covered=0
            if [ -n "$pr" ] && printf '%s\n' "$section" | grep -Eq "#$pr([^0-9]|\$)"; then covered=1; fi
            if [ -n "$pkg" ] && printf '%s\n' "$section" | grep -Eq "(^|[^A-Z0-9-])$pkg([^0-9]|\$)"; then covered=1; fi
            if printf '%s\n' "$section" | grep -Eq "(^|[^0-9a-f])$hash([^0-9a-f]|\$)"; then covered=1; fi
            [ $covered -eq 1 ] || missing="$missing  $hash $subject
"
        done
        if [ -n "$missing" ]; then
            fail "changelog: $count commits since $base, not covered by the [$heading] section:"
            printf '%s' "$missing"
            say "      add a line for each (by #number or package id), or list it on an 'Internal:' line"
            receipt="$receipt$missing"
        else
            note "ok    changelog: $count commits since $base are all in the [$heading] section"
        fi
    fi
fi

# ---- surface ------------------------------------------------------------------------------
if want surface; then
    surface=docs/ai/reference/surface.txt
    if [ -z "$base" ] || ! git cat-file -e "$base:$surface" 2>/dev/null; then
        note "skip  surface: $base has no $surface"
    else
        tmp=${TMPDIR:-/tmp}/release-check-surface.$$
        mkdir -p "$tmp"
        git show "$base:$surface" | grep -v '^#' | LC_ALL=C sort > "$tmp/old"
        grep -v '^#' "$surface" | LC_ALL=C sort > "$tmp/new"
        # Line format: `<kind> <name>: <shape>`. Same name with another shape is a change.
        awk -F'\n' '
            function key(l) { i = index(l, ": "); return i ? substr(l, 1, i - 1) : l }
            function kind(l) { return substr(l, 1, index(l " ", " ") - 1) }
            FILENAME == ARGV[1] { old[key($0)] = $0; next }
            { new[key($0)] = $0 }
            END {
                for (k in new) {
                    if (!(k in old)) { add[kind(k)]++; added = added "  + " new[k] "\n" }
                    else if (old[k] != new[k]) { chg[kind(k)]++; changed = changed "  ~ " old[k] "  ->  " new[k] "\n" }
                }
                for (k in old) if (!(k in new)) { rem[kind(k)]++; removed = removed "  - " old[k] "\n" }
                for (k in add) kinds[k] = 1; for (k in chg) kinds[k] = 1; for (k in rem) kinds[k] = 1
                n = 0; for (k in kinds) n++
                if (n == 0) { print "no difference"; exit }
                for (k in kinds) printf "  %-10s added %d, changed %d, removed %d\n", k, add[k], chg[k], rem[k]
                printf "%s", "CHANGED\n" changed "REMOVED\n" removed > "/dev/stderr"
            }' "$tmp/old" "$tmp/new" 2> "$tmp/detail" > "$tmp/summary"
        note "ok    surface since $base (a removed or changed line needs a migration row, the compat test checks):"
        cat "$tmp/summary"
        # Removed and changed lines in full (capped); added lines are counted above only.
        sed -n '1,60p' "$tmp/detail"
        rm -rf "$tmp"
    fi
fi

# ---- semver -------------------------------------------------------------------------------
if want semver; then
    if [ -z "$base" ]; then
        note "skip  semver: no base tag"
    elif ! git cat-file -e "$base:crates/engine-sdk/Cargo.toml" 2>/dev/null; then
        note "skip  semver: engine-sdk is new since $base, nothing to compare"
    elif ! cargo semver-checks --version >/dev/null 2>&1; then
        note "skip  semver: cargo-semver-checks is not installed (CI installs it: cargo install cargo-semver-checks --locked)"
    elif cargo semver-checks check-release -p engine-sdk --baseline-rev "$base" ; then
        note "ok    semver: engine-sdk against $base"
    else
        fail "semver: engine-sdk breaks the Rust surface of $base (see above); a 0.x release lists it under Changed"
    fi
fi

# ---- starters and packages ----------------------------------------------------------------
if want starters || want packages; then
    if [ -z "$bin" ]; then
        cargo build --locked -q --profile dist -p engine-cli --features net && bin=$PWD/target/dist/sproutyard
    fi
    work=target/release-check
    rm -rf "$work"; mkdir -p "$work"
    root=$PWD
fi

if want starters; then
    [ -x "$bin" ] || fail "starters: no release binary at '$bin'"
    ok=1
    "$bin" --version || ok=0
    hash=$("$bin" run examples/drift.scene.json --headless --ticks 1000 --seed 1)
    expected=$(sed -n 's/.*DRIFT_HASH: \([0-9a-f]\{64\}\).*/\1/p' .github/workflows/release.yml | head -n 1)
    [ "$hash" = "$expected" ] || { say "drift hash $hash, expected $expected"; ok=0; }
    (cd "$work" && "$bin" make "a 2d platformer where a fox collects acorns" --path fox --yes >/dev/null) || ok=0
    (cd "$work" && "$bin" make "a 3d maze where a moth collects lanterns and avoids bats" --path moth --yes >/dev/null) || ok=0
    for game in fox moth; do
        "$bin" --project "$work/$game" --json op test_run '{}' > "$work/$game.json" 2>&1
        grep -q '"failed":0' "$work/$game.json" || { say "$game: tests failed"; ok=0; }
    done
    if [ $ok -eq 1 ]; then note "ok    starters: fox (2d) and moth (3d) made, tests pass, drift hash holds"
    else fail "starters: see above"; fi
fi

if want packages; then
    if [ ! -d "$work/fox" ]; then
        (cd "$work" && "$bin" make "a 2d platformer where a fox collects acorns" --path fox --yes >/dev/null)
    fi
    "$bin" --json package "$work/fox" --list > "$work/targets.json" 2>&1
    # name<TAB>missing (empty when this machine can build it)
    python3 -I -c '
import json, sys
for t in json.load(open(sys.argv[1]))["targets"]:
    print(t["name"] + "\t" + (t["missing"] or ""))' "$work/targets.json" > "$work/targets.tsv"
    built="" skipped=""
    while IFS="$(printf '\t')" read -r name missing; do
        if [ -n "$missing" ]; then
            skipped="$skipped $name"
            case ",$expect," in *",$name,"*) fail "packages: expected target $name cannot be built here: $missing" ;; esac
        elif "$bin" --json package "$work/fox" --target "$name" --out "$work/out" >/dev/null 2>"$work/$name.err"; then
            built="$built $name"
        else
            fail "packages: $name failed: $(tail -n 3 "$work/$name.err")"
        fi
    done < "$work/targets.tsv"
    note "ok    packages: built${built:- none}; not built here:${skipped:- none}"
fi

# ---- publish ------------------------------------------------------------------------------
if want publish; then
    if out=$(cargo publish --workspace --dry-run --no-verify --locked 2>&1); then
        note "ok    publish: dry run of every crate, in dependency order, passes"
    else
        reason=$(printf '%s\n' "$out" | grep -v '^ *Updating' | sed -n '1,6p')
        if [ $publish_required -eq 1 ]; then fail "publish: dry run fails: $reason"
        else note "warn  publish: not ready, nothing is published yet (decision 0700): $(printf '%s' "$reason" | tr '\n' ' ')"; fi
    fi
fi

say ""
if [ $fails -eq 0 ]; then say "RELEASE CHECK PASSED ($version at $(git rev-parse --short HEAD))"; exit 0; fi
say "RELEASE CHECK FAILED: $fails step(s)"
exit 1
