#!/usr/bin/env bash
# Applies, oldest first, every non-merge commit of FROM..TO that touches OdfFile sources on top of ONTO.
# A commit whose sources conflict is skipped; tests and build files are dropped. One line per commit.
# Usage: sweep.sh WORKTREE   (a checkout of core that has ONTO, FROM and TO)
ONTO="${ONTO:-v10.0.0.169}"
FROM="${FROM:-3fe2ed032}"
TO="${TO:-fa6aa3653}"
UNMERGED='^\(UU\|AA\|DU\|UD\|AU\|UA\|DD\)'
cd "$1" || exit 1
git reset -q --hard; git clean -fdq; git checkout -q -B port-sweep "$ONTO"

is_source() { [[ "$1" == OdfFile/* && "$1" != OdfFile/Test/* && "$1" != *CMakeLists.txt ]]; }

# --sparse: git refuses to touch index entries outside the sparse checkout without it.
drop_non_sources() {
  git status --porcelain | while IFS= read -r line; do
    f=${line:3}
    is_source "$f" && continue
    git rm -q -f --cached --sparse -- "$f" >/dev/null 2>&1
    rm -f -- "$f"
    git checkout -q HEAD -- "$f" 2>/dev/null
  done
}

git log --reverse --no-merges --format='%h' "$FROM..$TO" -- OdfFile ':!OdfFile/Test' ':!OdfFile/**/CMakeLists.txt' | while read -r c; do
  subj=$(git log -1 --format='%s' "$c" | cut -c1-90)
  case "$subj" in
    chore*|*license*|*License*|*copyright*|Translate*|feature:*|build*|test*|docs*|Revert*|Remove\ unenforceable*|*msvc*|*python-deps*|style*)
      echo "SKIP-NONFIX | $c $subj"; continue ;;
  esac
  git -c user.name=port -c user.email=port@localhost -c merge.renameLimit=20000 cherry-pick -n "$c" >/dev/null 2>&1
  drop_non_sources
  if git status --porcelain | grep -q "$UNMERGED"; then
    files=$(git status --porcelain | grep "$UNMERGED" | while IFS= read -r l; do f=${l:3}; echo -n "$(basename "$f")[$(grep -c '^<<<<<<<' "$f" 2>/dev/null)] "; done)
    echo "CONFLICT | $c $subj | $files"
    git reset -q --hard; git clean -fdq
  elif git diff --cached --quiet; then
    echo "EMPTY | $c $subj"
  else
    stat=$(git diff --cached --shortstat)
    git -c user.name=port -c user.email=port@localhost commit -qm "port $c $subj"
    echo "CLEAN | $c $subj |$stat"
  fi
done
