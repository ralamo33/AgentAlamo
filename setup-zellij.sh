#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SETTINGS="$HOME/.claude/settings.json"
HOOKS_DIR="$REPO_DIR/hooks"
BIN_DIR="${HOME}/.local/bin"

BOLD='\033[1m'
CYAN='\033[1;36m'
GREEN='\033[1;32m'
YELLOW='\033[1;33m'
RED='\033[1;31m'
RESET='\033[0m'

header() { echo -e "\n${CYAN}${BOLD}$*${RESET}"; }
ok()     { echo -e "  ${GREEN}✓${RESET}  $*"; }
warn()   { echo -e "  ${YELLOW}!${RESET}  $*"; }
err()    { echo -e "  ${RED}✗${RESET}  $*"; }
info()   { echo -e "     $*"; }

header "Zellij tab status hooks for Claude Code"

# ── symlink hook scripts into PATH ──────────────────────────────────────────
header "Linking hook scripts"
mkdir -p "$BIN_DIR"
for hook in "$HOOKS_DIR"/*.sh; do
  [[ -f "$hook" ]] || continue
  name="$(basename "$hook")"
  dst="$BIN_DIR/$name"
  chmod +x "$hook"
  if [[ -L "$dst" ]]; then
    existing="$(readlink "$dst")"
    if [[ "$existing" == "$hook" ]]; then
      ok "$name already linked"
      continue
    fi
    warn "$name links to $existing — replacing"
    rm "$dst"
  elif [[ -e "$dst" ]]; then
    warn "$name — $dst exists and is not a symlink — skipping"
    continue
  fi
  ln -s "$hook" "$dst"
  ok "$name  →  $dst"
done

if ! echo "$PATH" | tr ':' '\n' | grep -qx "$BIN_DIR"; then
  echo ""
  warn "Add $BIN_DIR to your PATH if it isn't already:"
  info 'export PATH="$HOME/.local/bin:$PATH"'
fi

# ── build and install the zellij-symbols plugin ─────────────────────────────
header "Installing zellij-symbols plugin"
PLUGIN_DIR="$REPO_DIR/tools/zellij-symbols"
PLUGIN_DST="$HOME/.config/zellij/plugins"
if ! command -v cargo >/dev/null 2>&1; then
  warn "cargo not found — skipping zellij-symbols build"
elif ! rustup target list --installed 2>/dev/null | grep -qx wasm32-wasip1; then
  warn "wasm32-wasip1 target missing — run: rustup target add wasm32-wasip1"
elif (cd "$PLUGIN_DIR" && cargo build --release --quiet); then
  mkdir -p "$PLUGIN_DST"
  cp "$PLUGIN_DIR/target/wasm32-wasip1/release/zellij-symbols.wasm" "$PLUGIN_DST/"
  ok "zellij-symbols.wasm  →  $PLUGIN_DST"
  info "Add the keybinding from $REPO_DIR/config/zellij/symbols-keybinding.kdl to ~/.config/zellij/config.kdl"
else
  err "zellij-symbols build failed"
fi

# ── merge hooks into settings.json ──────────────────────────────────────────
header "Adding hooks to $SETTINGS"

mkdir -p "$(dirname "$SETTINGS")"
if [[ ! -f "$SETTINGS" ]]; then
  echo '{}' > "$SETTINGS"
  ok "Created empty $SETTINGS"
fi

HAS_HOOKS=$(python3 -c "
import json, sys
with open(sys.argv[1]) as f:
    s = json.load(f)
print('yes' if s.get('hooks') else 'no')
" "$SETTINGS" 2>/dev/null || echo "no")

if [[ "$HAS_HOOKS" == "yes" ]]; then
  warn "Existing hooks found in $SETTINGS — this will override them."
  printf "  Continue? [y/N]: "
  read -r confirm
  if [[ ! "$confirm" =~ ^[Yy]$ ]]; then
    info "Skipping hook installation."
    exit 0
  fi
fi

HOOKS_JSON=$(cat <<'HOOKS_EOF'
{
  "SessionStart": [{"hooks": [{"type": "command", "command": "agent-status.sh emit SessionStart"}]}],
  "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "agent-status.sh emit UserPromptSubmit"}]}],
  "PreToolUse": [{"hooks": [{"type": "command", "command": "agent-status.sh emit PreToolUse"}]}],
  "PostToolUse": [{"hooks": [{"type": "command", "command": "agent-status.sh emit PostToolUse"}]}],
  "SubagentStart": [{"hooks": [{"type": "command", "command": "agent-status.sh emit SubagentStart"}]}],
  "SubagentStop": [{"hooks": [{"type": "command", "command": "agent-status.sh emit SubagentStop"}]}],
  "PermissionRequest": [{"hooks": [{"type": "command", "command": "agent-status.sh emit PermissionRequest"}]}],
  "Elicitation": [{"hooks": [{"type": "command", "command": "agent-status.sh emit Elicitation"}]}],
  "Notification": [{"hooks": [{"type": "command", "command": "agent-status.sh emit Notification"}]}],
  "Stop": [{"hooks": [{"type": "command", "command": "agent-status.sh emit Stop"}]}],
  "SessionEnd": [{"hooks": [{"type": "command", "command": "agent-status.sh emit SessionEnd"}]}]
}
HOOKS_EOF
)

python3 -c "
import json, sys

settings_path = sys.argv[1]
new_hooks = json.loads(sys.argv[2])

with open(settings_path) as f:
    settings = json.load(f)

existing_hooks = settings.get('hooks', {})

for event, entries in new_hooks.items():
    if event not in existing_hooks:
        existing_hooks[event] = []
    for entry in entries:
        cmd = entry['hooks'][0]['command']
        already = any(
            h['hooks'][0].get('command') == cmd
            for h in existing_hooks[event]
            if h.get('hooks')
        )
        if not already:
            existing_hooks[event].append(entry)

settings['hooks'] = existing_hooks

with open(settings_path, 'w') as f:
    json.dump(settings, f, indent=2, ensure_ascii=False)
    f.write('\n')
" "$SETTINGS" "$HOOKS_JSON"

ok "Hooks merged into $SETTINGS"

header "Done"
echo ""
info "Zellij tabs will now show agent status:"
info "  🟡  working   🔴  needs you   ⚪  your turn"
info "An idle tab escalates ⚪ → 🔴 after ${AS_STALE_AFTER:-300}s unclaimed."
echo ""
info "Tabs you never named are auto-named after their claude pane's directory,"
info "so they can carry a marker. Set AS_NAME_UNNAMED=0 to leave them alone."
echo ""
info "Preview without renaming:  agent-status.sh dryrun"
info "Inspect with:              agent-status.sh dump"
info "Reset with:                agent-status.sh clear"
echo ""
