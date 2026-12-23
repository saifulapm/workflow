#!/bin/bash
# Refreshes the cloud kit from this machine: Saiful's global rules (the
# dotfiles' ~/.claude/CLAUDE.md), the global git ignore list, the mem hooks of ~/.claude/settings.json
# with the cloud's own Stop hook, and the skills a cloud build needs beyond this repo's own. Run it after any
# of those change, then commit: CI ships cloud/ in the skills bundle, and
# `workflow cloud-setup` embeds it. settings-keys.json (the advisor, the locale, Composer as root,
# and the local settings that fit a thread) and settings-deny.json (the local Read rules and the
# claude.ai connectors a thread must not load, which disableClaudeAiConnectors leaves; merged into
# the image's own) are kept by hand: the cloud's advisor may differ from this machine's.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
skills_src=${SKILLS_SRC:-$HOME/.local/src/skills/skills}
kit_skills="frontend-design pnpm vite vitest"

# A thread runs no guard, so its rules leave out the section on what the guard
# refuses, up to the next heading of that level.
rules=$(readlink -f "$HOME/.claude/CLAUDE.md")
guard='## Shell calls `workflow guard` refuses'
if grep -qF "$guard" "$rules"; then
	awk -v guard="$guard" '/^##? / { out = index($0, guard) == 1 } !out' "$rules" >"$here/rules.md"
else
	cp "$rules" "$here/rules.md"
fi
# The global ignore list (core.excludesFile), so agent files stay untracked
# in a thread's checkout too.
cp "$(readlink -f "$HOME/.config/git/ignore")" "$here/gitignore"
# The Stop hook is the cloud's own: a cloud session's VM goes offline when
# its turn ends, so it waits in the turn for the answer to its question.
jq '.hooks + {Stop: [{hooks: [{type: "command",
  command: "mem stop-hook --session-id \"$CLAUDE_CODE_SESSION_ID\" || true"}]}]}' \
  "$HOME/.claude/settings.json" >"$here/settings-hooks.json"
rm -rf "$here/skills"
mkdir -p "$here/skills"
for name in $kit_skills; do
  cp -R "$skills_src/$name" "$here/skills/$name"
done
echo "cloud kit: CLAUDE.md, gitignore, settings-hooks.json, skills: $kit_skills"
