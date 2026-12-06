#!/usr/bin/env bash
# Rename the engine's public name in one pass (decision 0720).
#
#   tools/rename-brand.sh <new-slug> <New Name> [--first-sweep] [--dry-run]
#
# Reads the current names from brand.toml, rewrites every tracked text file outside the frozen
# list, renames files and folders whose path carries the old slug, and writes the new
# brand.toml. `--first-sweep` also maps the old `<slug>-*` crate names to the brand-neutral
# `engine-*` names (done once, by the sweep that introduced this script).
# Afterwards run `cargo run -q -p engine-cli -- docs` to regenerate docs/ai/reference/ and the
# normal checks. `tools/brand-guard` (a test, brand_guard.rs) fails on a stray old name.
set -euo pipefail
cd "$(dirname "$0")/.."

new_slug=${1:?new slug, lowercase}
new_name=${2:?new display name}
shift 2
first=0
dry=0
for a in "$@"; do
  case $a in
    --first-sweep) first=1 ;;
    --dry-run) dry=1 ;;
    *) echo "unknown flag $a" >&2; exit 2 ;;
  esac
done

get() { sed -n "s/^$1 *= *\"\(.*\)\"/\1/p" brand.toml | sed 's/\\\\/\\/g'; }
old_slug=$(get slug); old_name=$(get name)
authors=$(get authors); repo=$(get repo); tags=$(get format_tags); exact=$(get format_exact)
new_prefix=$(echo "$new_slug" | tr a-z A-Z)
old_prefix=$(echo "$old_slug" | tr a-z A-Z)
export OLD_SLUG=$old_slug NEW_SLUG=$new_slug OLD_NAME=$old_name NEW_NAME=$new_name
export OLD_PREFIX=$old_prefix NEW_PREFIX=$new_prefix FIRST=$first

# Frozen: history and identifiers that must keep their spelling (decision 0720).
frozen=$(get frozen_paths)
export AUTHORS=$authors REPO=$repo TAGS=$tags EXACT=$exact

crates=$(ls crates | sed -n "s/^$old_slug-//p" | awk '{print length, $0}' | sort -rn | cut -d' ' -f2)
export CRATES=$crates

files=$(git ls-files | grep -Ev "$frozen" | while read -r f; do
  [ -f "$f" ] && grep -Iq . "$f" 2>/dev/null && echo "$f"
done)

if [ $dry = 1 ]; then echo "$files" | wc -l; exit 0; fi

# Rewrite contents. Order: protect, map crates (first sweep), brand words, restore.
echo "$files" | tr '\n' '\0' | xargs -0 perl -0pi -e '
  my ($os,$ns,$on,$nn,$op,$np) = @ENV{qw(OLD_SLUG NEW_SLUG OLD_NAME NEW_NAME OLD_PREFIX NEW_PREFIX)};
  my @tags = split " ", $ENV{TAGS};
  my $tagre = join("|", map { quotemeta } @tags);
  my @keep;
  my $k = sub { push @keep, $_[0]; "\x00K" . $#keep . "\x00" };
  s{\Q$ENV{AUTHORS}\E}{$k->($&)}ge;
  for my $x (split /\|/, $ENV{EXACT}) { s{\Q$x\E}{$k->($&)}ge; }
  s{\Q$os\E\.($tagre)(?![A-Za-z0-9_-])}{$k->($&)}ge;
  s{\Q$ENV{REPO}\E(-assets)?}{$k->($&)}ge;
  if ($ENV{FIRST} eq "1") {
    for my $c (split " ", $ENV{CRATES}) {
      (my $u = $c) =~ s/-/_/g;
      s{\b\Q$os\E-\Q$c\E(?![\w-])}{engine-$c}g;
      s{\b\Q$os\E_\Q$u\E(?!\w)}{engine_$u}g;
    }
  }
  s/\Q$op\E/$np/g;
  s/\Q$on\E/$nn/g;
  s/\Q$os\E/$ns/g;
  s{\x00K(\d+)\x00}{$keep[$1]}g;
'

# Rename paths. Crate folders first, then anything else carrying the slug.
if [ $first = 1 ]; then
  for c in $(ls crates | sed -n "s/^$old_slug-//p"); do git mv "crates/$old_slug-$c" "crates/engine-$c"; done
fi
git ls-files | grep -F "$old_slug" | grep -Ev "$frozen" | grep -Ev "(^|/)$old_slug\.(json|scene)$" | while read -r f; do
  g=${f//$old_slug/$new_slug}
  [ "$f" = "$g" ] || { mkdir -p "$(dirname "$g")"; git mv "$f" "$g"; }
done

# git mv leaves empty folders (skill folders, crate folders) behind: drop those of the old slug.
find . -depth -type d -empty -name "*$old_slug*" -not -path './.git/*' -not -path './target/*' -delete

for kv in "name=$new_name" "slug=$new_slug" "env_prefix=$new_prefix" "legacy_slug=$old_slug"; do
  k=${kv%%=*}; v=${kv#*=}
  sed -i "s|^$k *=.*|$k = \"$v\"|" brand.toml
done
echo "renamed $old_name -> $new_name; now regenerate reference docs and run the checks"
