# Sync-Server von Remotes! Commander – kleines Abbild ohne Laufzeitabhängigkeiten.
# Bauen:  docker compose build    (siehe LIESMICH.md)

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
# Genau die Fassungen aus Cargo.lock; passt sie nicht, bricht der Bau ab.
RUN cargo build --release --locked

FROM alpine:3.25
RUN adduser -D -u 10001 sshc && mkdir /data && chown sshc /data
COPY --from=build /src/target/release/sshc-sync-server /usr/local/bin/sshc-sync-server
USER sshc
ENV SSHC_DATA=/data SSHC_PORT=8787
VOLUME ["/data"]
EXPOSE 8787
HEALTHCHECK --interval=60s --timeout=5s --retries=3 \
  CMD wget -qO- http://127.0.0.1:8787/health >/dev/null || exit 1
ENTRYPOINT ["/usr/local/bin/sshc-sync-server"]
