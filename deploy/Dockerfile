# flexpool daemons — one image per daemon:
#   docker build -f deploy/Dockerfile --build-arg DAEMON=flexpoold .
#   docker build -f deploy/Dockerfile --build-arg DAEMON=flexrtd --target flexrtd .
# Base images are pinned by digest (workspace/SR-005, `cargo xtask check-pins`).
FROM rust:1.100-bookworm@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94 AS build
ARG DAEMON=flexpoold
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY .cargo ./.cargo
# Rule packs live in crates/flexpool-rules/rules and are embedded at compile time.
COPY crates ./crates
COPY services ./services
COPY xtask ./xtask
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p "${DAEMON}" --bin "${DAEMON}" \
 && cp "target/release/${DAEMON}" /usr/local/bin/daemon \
 && mkdir -p /out/keys

# The desk: built with Node, served by flexpoold from /usr/share/flexpool/desk.
FROM node:26-bookworm-slim@sha256:0042e17d232a87a2cd485be1da7900fca4d10a4ad11b29e9285da1d2e54798c9 AS desk
WORKDIR /src/desk
COPY web/desk/package.json web/desk/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --no-audit --no-fund --ignore-scripts
COPY web/desk ./
RUN npm run build

# Runtime: no shell, no package manager, non-root (workspace/SR-005). One final stage per daemon:
# `--target flexrtd` for the real-time core; the default, last stage is flexpoold.
FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f AS runtime
COPY --from=build /usr/local/bin/daemon /usr/local/bin/daemon
COPY examples/scenarios /usr/share/flexpool/scenarios
COPY examples/portfolios /usr/share/flexpool/portfolios
COPY examples/heat /usr/share/flexpool/heat
# Where `flexrtd pair` writes the demo conduit's keys: owned by nonroot, so a named volume mounted
# here starts out writable for it (deploy/compose.yaml, `keys`).
COPY --from=build --chown=65532:65532 /out/keys /var/lib/flexpool/keys
# LOG_FORMAT, not FLEXPOOL_LOG_FORMAT: the stack-wide variable stays overridable by either.
ENV LOG_FORMAT=json
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/daemon"]

# The real-time core: no desk. Inside the container it listens on all interfaces; compose
# publishes it on loopback only.
FROM runtime AS flexrtd
# The node's replica of the group's journal and its archive: owned by nonroot, so a named volume
# mounted here starts out writable for it (deploy/compose.yaml, `flexrtd-1..3`).
COPY --from=build --chown=65532:65532 /out/keys /var/lib/flexrtd
ENV FLEXPOOL_HTTP_LISTEN=0.0.0.0:8390 \
    FLEXPOOL_JOURNAL_DIR=/var/lib/flexrtd/journal \
    FLEXPOOL_ARCHIVE_DIR=/var/lib/flexrtd/archive
EXPOSE 8390 8490

# flexpoold with the desk, built with Node and served from /usr/share/flexpool/desk.
# Inside the container it listens on all interfaces; compose publishes it on loopback only (workspace/SR-004).
FROM runtime AS flexpoold
COPY --from=desk /src/desk/dist /usr/share/flexpool/desk
ENV FLEXPOOL_HTTP_LISTEN=0.0.0.0:8380 \
    FLEXPOOL_DESK_DIR=/usr/share/flexpool/desk
EXPOSE 8380
