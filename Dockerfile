# flexpool daemons — one image per daemon:  docker build --build-arg DAEMON=flexpoold .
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
 && cp "target/release/${DAEMON}" /usr/local/bin/daemon

# The desk: built with Node, served by flexpoold from /usr/share/flexpool/desk.
FROM node:26-bookworm-slim@sha256:0042e17d232a87a2cd485be1da7900fca4d10a4ad11b29e9285da1d2e54798c9 AS desk
WORKDIR /src/desk
COPY desk/package.json desk/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --no-audit --no-fund --ignore-scripts
COPY desk ./
RUN npm run build

# Runtime: no shell, no package manager, non-root (workspace/SR-005).
FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f AS runtime
COPY --from=build /usr/local/bin/daemon /usr/local/bin/daemon
COPY scenarios /usr/share/flexpool/scenarios
COPY portfolio /usr/share/flexpool/portfolio
COPY --from=desk /src/desk/dist /usr/share/flexpool/desk
# Inside the container the daemon listens on all interfaces; compose publishes it on loopback only (workspace/SR-004).
# LOG_FORMAT, not FLEXPOOL_LOG_FORMAT: the stack-wide variable stays overridable by either.
ENV FLEXPOOL_HTTP_LISTEN=0.0.0.0:8380 \
    LOG_FORMAT=json \
    FLEXPOOL_DESK_DIR=/usr/share/flexpool/desk
EXPOSE 8380
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/daemon"]
