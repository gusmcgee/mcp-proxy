FROM rust:1.100.1-slim AS build
WORKDIR /app
COPY . .
RUN cargo build --release --locked

FROM debian:stable-slim
COPY --from=build /app/target/release/placeholder /usr/local/bin/app
USER nobody
ENV LISTEN=0.0.0.0:8080
CMD ["app"]
