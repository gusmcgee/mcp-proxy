# The same version as in rust-toolchain.toml.
FROM rust:1.100.1-slim-trixie@sha256:ad7ede69a91f2774ba938f9beeb7971568f056854f269b7be7b27cfb4d72062e AS build
WORKDIR /backend
COPY . .
ARG PROFILE=release
# The cached target folder may be from another copy of the code. Cargo goes by time, so `touch` makes it build this one.
# Only where a company or cloud proxy signs the traffic is there a certificate to pass.
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/backend/target --mount=type=secret,id=ca \
    find Cargo.toml migrations src -exec touch {} + && \
    if [ -s /run/secrets/ca ]; then export CARGO_HTTP_CAINFO=/run/secrets/ca; fi && \
    cargo install --path . --locked --profile "$PROFILE" --root /built

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS seed
COPY --from=build /built/bin/seed /usr/local/bin/
USER 65532:65532
CMD ["seed"]

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
# Without these it can't call any server, not even one without https.
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /built/bin/backend /usr/local/bin/
USER 65532:65532
CMD ["backend"]
