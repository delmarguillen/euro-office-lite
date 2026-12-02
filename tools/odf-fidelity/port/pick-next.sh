#!/usr/bin/env bash
# Cherry-picks one commit onto the current branch without committing, drops what is outside the OdfFile
# sources and lists what is left to resolve. Run inside the core worktree; commit by hand to chain the next one.
# Usage: pick-next.sh COMMIT
c=$1
git -c user.name=port -c user.email=port@localhost -c merge.renameLimit=20000 cherry-pick -n "$c" >/dev/null 2>&1
git status --porcelain | while IFS= read -r line; do
  f=${line:3}
  [[ "$f" == OdfFile/* && "$f" != OdfFile/Test/* && "$f" != *CMakeLists.txt ]] && continue
  # --sparse: git refuses to touch index entries outside the sparse checkout without it.
  git rm -q -f --cached --sparse -- "$f" >/dev/null 2>&1
  rm -f -- "$f"
  git checkout -q HEAD -- "$f" 2>/dev/null
done
echo "### $(git log -1 --format='%h %s' "$c")"
git status --porcelain | grep -v '^M  \|^A  ' | sed 's/^/   unresolved: /'
git diff --cached --shortstat | sed 's/^/   staged:/'
