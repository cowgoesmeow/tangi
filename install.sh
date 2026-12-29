#!/bin/sh
# Install the Tangi compiler by downloading a prebuilt binary from the latest
# (or a pinned) GitHub Release and dropping it into a bin directory on $PATH.
#
#   sh install.sh
#
# Environment overrides:
#   TANGI_VERSION  tag to install (default: latest). Use e.g. "v0.39.0".
#   INSTALL_DIR    where to write the binary (default: "$HOME/.local/bin").

set -eu

REPO="cowgoesmeow/tangi-releases"
VERSION="${TANGI_VERSION:-latest}"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"

msg()  { printf '==> %s\n' "$*"; }
die()  { printf 'error: %s\n' "$*" >&2; exit 1; }

case "$(uname -s)" in
    Linux)  os="linux" ;;
    *)      die "unsupported OS: $(uname -s). Download a prebuilt binary from https://github.com/$REPO/releases or build from source." ;;
esac

case "$(uname -m)" in
    x86_64|amd64)   arch="x64" ;;
    aarch64|arm64)  arch="arm64" ;;
    *)              die "unsupported architecture: $(uname -m)" ;;
esac

archive="tangi-${os}-${arch}.tar.gz"

if [ "$VERSION" = "latest" ]; then
    msg "Resolving latest release tag"
    api_url="https://api.github.com/repos/$REPO/releases/latest"
    # Authenticate when GITHUB_TOKEN is present. Shared NAT pools (GHA
    # macOS runners, corporate networks) hit the 60/hour anonymous limit
    # quickly, and the token lifts it to 5000/hour.
    if [ -n "${GITHUB_TOKEN:-}" ]; then
        release_json=$(curl -fsSL -H "Authorization: Bearer $GITHUB_TOKEN" "$api_url")
    else
        release_json=$(curl -fsSL "$api_url")
    fi
    VERSION=$(printf '%s' "$release_json" \
        | sed -n 's/.*"tag_name" *: *"\([^"]*\)".*/\1/p' \
        | head -n 1)
    [ -n "$VERSION" ] || die "failed to resolve latest tag; set TANGI_VERSION explicitly (e.g. v0.39.0)."
fi

base="https://github.com/$REPO/releases/download/$VERSION"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

msg "Downloading $base/$archive"
curl -fsSL "$base/$archive" -o "$tmp/$archive" \
    || die "download failed. Check https://github.com/$REPO/releases/tag/$VERSION for available assets."
curl -fsSL "$base/SHA256SUMS" -o "$tmp/SHA256SUMS"
(
    cd "$tmp"
    awk -v file="$archive" '$2 == file { print $1 "  " file; count++ } END { exit count != 1 }' SHA256SUMS > selected
    sha256sum --strict -c selected
    tar -xzf "$archive" tangi
)
[ -f "$tmp/tangi" ] || die "archive did not contain a 'tangi' binary"

mkdir -p "$INSTALL_DIR"
mv "$tmp/tangi" "$INSTALL_DIR/tangi"
chmod +x "$INSTALL_DIR/tangi"

msg "Installed tangi $VERSION to $INSTALL_DIR/tangi"

case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *)
        # shellcheck disable=SC2016 # `$PATH` is intentionally literal — we're
        # printing the line the user should paste into their shell rc.
        printf '\nNote: %s is not on your $PATH. Add this to your shell rc:\n\n    export PATH="%s:$PATH"\n\n' "$INSTALL_DIR" "$INSTALL_DIR"
        ;;
esac

"$INSTALL_DIR/tangi" --version
