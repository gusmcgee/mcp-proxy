#!/bin/bash
# Claude's cloud runs this once and saves the disk. New threads start with a copy of it, where nothing is running.
set -e
hooks=${1:-/etc/git-hooks}
# Claude's cloud cuts off the whole script after 270 seconds.
seconds_for_downloads=${2:-200}
cd "$(dirname "$0")/.."

# Claude Code has a setting against the session link, but project threads start one folder above and don't read it here.
mkdir -p "$hooks"
cat > "$hooks/prepare-commit-msg" << 'EOF'
#!/bin/sh
sed -i '/^Claude-Session: /d' "$1"
git interpret-trailers --in-place --if-exists addIfDifferent \
  --trailer "Co-authored-by: Gus <81196646+gusmcgee@users.noreply.github.com>" "$1"
EOF
cat > "$hooks/pre-commit" << 'EOF'
#!/bin/sh
script=.github/pipeline/formatting.py
[ -f "$script" ] || exit 0
command -v uv > /dev/null || { echo "Not formatted, because uv isn't installed. GitHub will check." >&2; exit 0; }
exec uv run "$script" --staged
EOF
chmod +x "$hooks/prepare-commit-msg" "$hooks/pre-commit"
git config --system core.hooksPath "$hooks"

mkdir -p ~/.cargo
cat > ~/.cargo/config.toml << 'EOF'
[build]
target-dir = "/opt/target"
EOF

build_backend() {
  cd backend
  cargo clippy --all-targets --locked
  cargo test --no-run --locked
}
build_images_as_the_tests_do() {
  until docker info > /dev/null; do
    kill -0 "$1" || return
    sleep 0.5
  done
  docker pull "$(grep -o 'postgres:[^"]*@sha256:[^"]*' backend/tests/common/mod.rs)"
  docker build ${NODE_EXTRA_CA_CERTS:+"--secret=id=ca,src=$NODE_EXTRA_CA_CERTS"} test-servers
}
export -f build_backend build_images_as_the_tests_do

log=~/cloud-setup.log
dockerd > "$log" 2>&1 &
dockerd=$!
timeout "$seconds_for_downloads" bash -c "build_backend & build_images_as_the_tests_do $dockerd; wait" >> "$log" 2>&1 ||
  echo "Not everything was downloaded in time. See $log."
kill "$dockerd" || true
wait "$dockerd" || true
