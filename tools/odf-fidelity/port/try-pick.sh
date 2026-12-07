#!/usr/bin/env bash
# Cherry-picks each commit alone on the worktree's HEAD and reports where it conflicts.
# Usage: try-pick.sh WORKTREE COMMIT...
# Output: commit | result | conflicted source files [status:hunks] | conflicts outside the sources
wt=$1; shift
cd "$wt" || exit 1
for c in "$@"; do
  git reset -q --hard HEAD >/dev/null 2>&1; git clean -fdq >/dev/null 2>&1
  git -c user.name=port -c user.email=port@localhost -c merge.renameLimit=20000 cherry-pick -n "$c" >/dev/null 2>&1; rc=$?
  src=""; other=""; nsrc=0; nother=0
  while IFS= read -r line; do
    st=${line:0:2}; f=${line:3}
    case "$st" in UU|AA|DU|UD|AU|UA|DD) ;; *) continue ;; esac
    if [[ "$f" == OdfFile/* && "$f" != OdfFile/Test/* && "$f" != *CMakeLists.txt ]]; then
      src+="$f[$st:$(grep -c '^<<<<<<<' "$f" 2>/dev/null)] "; nsrc=$((nsrc+1))
    else
      other+="$f[$st] "; nother=$((nother+1))
    fi
  done < <(git status --porcelain 2>/dev/null)
  if [ $rc -eq 0 ]; then res="CLEAN"
  elif [ $nsrc -eq 0 ]; then res="CLEAN-SRC (conflicts only outside the sources: $nother)"
  else res="CONFLICT-SRC ($nsrc files)"; fi
  echo "$(git log -1 --format='%h %s' "$c" | cut -c1-95) | $res | $src| $other"
done
git reset -q --hard HEAD >/dev/null 2>&1; git clean -fdq >/dev/null 2>&1
