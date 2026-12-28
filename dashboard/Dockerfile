FROM node:26-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS build
WORKDIR /dashboard
COPY package.json package-lock.json ./
# Only where a company or cloud proxy signs the traffic is there a certificate to pass.
RUN --mount=type=cache,target=/root/.npm --mount=type=secret,id=ca NODE_EXTRA_CA_CERTS=/run/secrets/ca npm ci --no-fund --no-audit
COPY . .
RUN npx vite build

FROM caddy:2-alpine@sha256:003a97808e781aa9f7e75cc2f43d34d461099031faf5e20faefb9f61126836f0
COPY Caddyfile /etc/caddy/
COPY --from=build /dashboard/dist /srv
USER 65532:65532
