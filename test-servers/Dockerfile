FROM node:24-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202
WORKDIR /test-servers
COPY package.json package-lock.json ./
# Only where a company or cloud proxy signs the traffic is there a certificate to pass.
RUN --mount=type=cache,target=/root/.npm --mount=type=secret,id=ca NODE_EXTRA_CA_CERTS=/run/secrets/ca npm ci --omit=dev --no-fund --no-audit
COPY *.ts ./
CMD ["node", "server.ts"]
