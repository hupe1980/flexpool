# flexpool-service

The shell every [flexpool](https://github.com/hupe1980/flexpool) daemon is built on, for a service
of your own that sits beside them: configuration from defaults, a TOML file and `FLEXPOOL_*`
variables (secrets also from `FLEXPOOL_<NAME>_FILE`) with every problem reported at once; a
hardened HTTP server with limits, graceful shutdown, request ids and W3C Trace Context; bearer
tokens, trusted networks and proxy identity; RFC 9457 problem documents; Prometheus metrics; logs
and an allowlist of OpenTelemetry spans.

```toml
[dependencies]
flexpool-service = "0.10"
axum       = { version = "0.8", features = ["json"] }
tokio      = { version = "1", features = ["macros", "rt-multi-thread"] }
serde_json = "1"
tracing    = "0.1"
```

In the flexpool repository, the example runs as it is:

```sh
cargo run -p flexpool-service --example heartbeat
curl -s localhost:8399/api/v1/heartbeat
```

[`examples/heartbeat.rs`](examples/heartbeat.rs) is a complete service in sixty lines (copy it to `src/main.rs` with the dependencies above); the guide
[Build your own service](https://hupe1980.github.io/flexpool/custom-service/) walks through it.

Part of [flexpool](https://github.com/hupe1980/flexpool): [documentation](https://hupe1980.github.io/flexpool/) ·
[API reference](https://docs.rs/flexpool-service).

## License

Licensed under either of MIT or Apache-2.0, at your option.
