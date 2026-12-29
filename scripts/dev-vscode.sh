#!/bin/bash
# Build tangi + VS Code extension, then launch a dev instance.
# Usage: ./scripts/dev-vscode.sh [path-to-open]
set -e

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VSCODE_EXT="$REPO_ROOT/editors/vscode"

echo "Building tangi..."
cargo install --path "$REPO_ROOT/crates/tangi-cli" --quiet

echo "Building VS Code extension..."
cd "$REPO_ROOT"
bun install --frozen-lockfile
bun run --cwd "$VSCODE_EXT" compile

TARGET="${1:-$REPO_ROOT}"
echo "Launching VS Code with Tangi extension..."
code --extensionDevelopmentPath="$VSCODE_EXT" "$TARGET"
