#!/bin/sh
# Build the image and run it as the app does, so every page is tested behind the real web server and its security policy.
set -e
cd "$(dirname "$0")/.."
docker build --quiet --tag mcp-proxy-dashboard-test --network host --build-arg HTTPS_PROXY \
  ${NODE_EXTRA_CA_CERTS:+"--secret=id=ca,src=$NODE_EXTRA_CA_CERTS"} .
exec docker run --rm --name mcp-proxy-dashboard-test --read-only --cap-drop ALL --security-opt no-new-privileges \
  --add-host host.docker.internal:host-gateway --publish 127.0.0.1:4173:4173 \
  --env LISTEN=:4173 --env BACKEND=host.docker.internal:4174 mcp-proxy-dashboard-test
