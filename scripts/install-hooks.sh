#!/bin/sh
# Installs this repository's commit-msg hook (scripts/hooks/commit-msg) into
# git's hooks folder (core.hooksPath when set, shared by every worktree).
#
#   scripts/install-hooks.sh [--force]
#
# It writes only commit-msg, a two-line hook that runs the committed script,
# so later changes to the script apply without reinstalling. The pre-commit
# hook (`stoic gate --install git`, the spec-first gate) is left as it is.
# A commit-msg hook that this script didn't write is kept unless --force.
set -eu

force=false
case ${1-} in
  --force) force=true ;;
  '') ;;
  *) echo "usage: scripts/install-hooks.sh [--force]" >&2; exit 2 ;;
esac

hooks=$(git rev-parse --git-path hooks)
marker='# Written by scripts/install-hooks.sh'
target="$hooks/commit-msg"

if [ -e "$target" ] && ! grep -qF "$marker" "$target" && [ "$force" = false ]; then
  echo "error: $target exists and isn't this repository's hook; left it as it is." >&2
  echo "Run scripts/install-hooks.sh --force to replace it, or call scripts/hooks/commit-msg \"\$1\" from it." >&2
  exit 1
fi

mkdir -p "$hooks"
cat > "$target" <<EOF
#!/bin/sh
$marker: Conventional Commits, no AI agent credited.
exec sh "\$(git rev-parse --show-toplevel)/scripts/hooks/commit-msg" "\$@"
EOF
chmod +x "$target"
echo "installed $target"
if [ ! -e "$hooks/pre-commit" ]; then
  echo "note: no pre-commit hook; stoic gate --install git installs the spec-first gate"
fi
