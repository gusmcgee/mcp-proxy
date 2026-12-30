FROM mcr.microsoft.com/playwright/mcp@sha256:e2b408bd18452f9fcdbdda0d00c8377c430aaa6525cdc647e06557e4ec240fd3 AS browser
COPY browser.mts /app/
ENTRYPOINT ["node", "/app/browser.mts"]

FROM node:24-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202
WORKDIR /test-servers
COPY package.json package-lock.json ./
# Node only warns when this file is missing.
RUN --mount=type=cache,target=/root/.npm --mount=type=secret,id=ca NODE_EXTRA_CA_CERTS=/run/secrets/ca npm ci --omit=dev --no-fund --no-audit
COPY *.ts *.sh ./
ENV PATH=/test-servers/node_modules/.bin:$PATH
CMD ["node", "server.ts"]
