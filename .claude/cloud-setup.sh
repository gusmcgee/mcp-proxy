#!/bin/bash
# Prepare a cloud thread's machine. The cloud environment's setup script runs this before Claude starts.
# Anything slow has to finish within four and a half minutes, or it is cut off.
set -e
hooks=${1:-/etc/git-hooks}

# Credit Gus on every commit.
mkdir -p "$hooks"
cat > "$hooks/prepare-commit-msg" << 'EOF'
#!/bin/sh
git interpret-trailers --in-place --if-exists addIfDifferent \
  --trailer "Co-authored-by: Gus <81196646+gusmcgee@users.noreply.github.com>" "$1"
EOF
chmod +x "$hooks/prepare-commit-msg"
git config --system core.hooksPath "$hooks"
