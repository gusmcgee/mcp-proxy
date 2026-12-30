#!/bin/bash
# Prepare a cloud thread's machine. The cloud environment's setup script runs this before Claude starts, and new threads
# get a copy of the disk as it was afterwards.
# Usage: cloud-setup.sh [HOOKS_FOLDER [SECONDS_FOR_DOWNLOADS]]
set -e
hooks=${1:-/etc/git-hooks}
seconds=${2:-200} # The environment cuts off the whole script after 270.
cd "$(dirname "$0")/.."

# Credit Gus on every commit, and take out the link to Claude's session. Claude Code has a setting for the link, but
# project threads start in the folder above this one, so they don't read the settings here.
mkdir -p "$hooks"
cat > "$hooks/prepare-commit-msg" << 'EOF'
#!/bin/sh
sed -i '/^Claude-Session: /d' "$1"
git interpret-trailers --in-place --if-exists addIfDifferent \
  --trailer "Co-authored-by: Gus <81196646+gusmcgee@users.noreply.github.com>" "$1"
EOF
chmod +x "$hooks/prepare-commit-msg"
git config --system core.hooksPath "$hooks"

# Every later build looks here, wherever its code is.
mkdir -p ~/.cargo
cat > ~/.cargo/config.toml << 'EOF'
[build]
target-dir = "/opt/target"
EOF

# Download and build what the first build would wait for. If one part fails, the others still run.
build_backend() {
  cd backend
  cargo clippy --all-targets --locked
  cargo test --no-run --locked
}
build_images() {
  until docker info > /dev/null; do
    kill -0 "$1" || return
    sleep 0.5
  done
  docker pull "$(grep -o 'postgres:[^"]*@sha256:[^"]*' backend/tests/common/mod.rs)"
  # The same as in the tests, so that they find it.
  docker build --network host --build-arg HTTPS_PROXY \
    ${NODE_EXTRA_CA_CERTS:+"--secret=id=ca,src=$NODE_EXTRA_CA_CERTS"} test-servers
}
export -f build_backend build_images

log=~/cloud-setup.log
dockerd > "$log" 2>&1 &
dockerd=$!
timeout "$seconds" bash -c "build_backend & build_images $dockerd; wait" >> "$log" 2>&1 ||
  echo "Not everything was downloaded in time. See $log."
# Stopped properly, so that the images on the disk are complete.
kill "$dockerd" || true
wait "$dockerd" || true
