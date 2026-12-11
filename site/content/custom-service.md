+++
title = "Build your own service"
description = "Build a service of your own on flexpool-service and flexpool-events: the same configuration, probes, problem documents and events."

[extra]
seo_title = "Build your own energy service in Rust · flexpool"
+++

flexpool's daemons are the reference implementation: run them as they are, or build your own
service on the published crates and stay interchangeable by speaking the same contracts. Two
crates make a service of yours sit in flexpool as if it were one of its own:

| Crate | What it gives you |
|---|---|
| [`flexpool-service`](https://docs.rs/flexpool-service) | The daemon shell: configuration from defaults, a TOML file and `FLEXPOOL_*` variables (secrets also from `FLEXPOOL_<NAME>_FILE`), every problem reported at once; a hardened HTTP server with limits, graceful shutdown, request ids and W3C Trace Context; bearer tokens, trusted networks and proxy identity; RFC 9457 problem documents; Prometheus metrics; logs and an allowlist of OpenTelemetry spans. |
| [`flexpool-events`](https://docs.rs/flexpool-events) | The CloudEvents flexpool sends: each type with its schema URI and classification, the typed alarm, and (feature `envelope`) building and opening events with everything a receiver relies on as a required argument. |

The domain crates (`flexpool-core`, `flexpool-forecast`, `flexpool-plan`, …) are published too:
a forecaster of your own can use the same calendar, scores and benchmark.

## A service in sixty lines

The example `heartbeat` is a complete service: flexpool's settings plus one of its own, one route,
`/livez` and `/metrics`.

```sh
cargo run -p flexpool-service --example heartbeat
curl -s localhost:8399/api/v1/heartbeat      # {"caller":"local@127.0.0.1","name":"heartbeat"}
curl -s localhost:8399/nope                  # a problem document with a request id
FLEXPOOL_HEARTBEAT_NAME=depot-1 cargo run -p flexpool-service --example heartbeat
```

In a project of your own, copy [`examples/heartbeat.rs`](https://github.com/hupe1980/flexpool/blob/main/crates/flexpool-service/examples/heartbeat.rs) to `src/main.rs` with these dependencies:

```toml
[dependencies]
flexpool-service = "0.10"
axum       = { version = "0.8", features = ["json"] }
tokio      = { version = "1", features = ["macros", "rt-multi-thread"] }
serde_json = "1"
tracing    = "0.1"
```

Its parts, in the order it uses them:

1. **Settings.** `config::SERVICE_SCHEMA` holds flexpool's own (`http.*`, `log.*`, `auth.*`,
   `docs.base_url`, `shutdown.grace_secs`). Add yours as `Setting`s; `config::resolve` reads
   defaults, the file named by `FLEXPOOL_CONFIG` and the environment, and returns every problem,
   each naming its key and source. `service_problems` refuses a listener beyond loopback without
   tokens or trusted networks.
2. **Logs and spans.** `telemetry::init` logs as text or JSON (`log.format`) and exports spans over
   OTLP only when `OTEL_EXPORTER_OTLP_ENDPOINT` is set.
3. **The router.** Write axum handlers; take the caller from `Extension<Identity>`; answer a
   refusal with `ClientError::new(ErrorCode::…, detail)`, which becomes a problem document.
4. **Hardening.** `http::harden` adds body and time limits, load shedding, authentication, request
   ids, trace context, panic handling, problem documents and metrics around your router.
5. **Serving.** `http::serve` drains connections within `shutdown.grace_secs` on Ctrl-C or SIGTERM.

## Sending and receiving flexpool's events

```toml
[dependencies]
flexpool-events = { version = "0.10", features = ["envelope"] }
```

```rust
use flexpool_events::alarm::Alarm;
use flexpool_events::envelope;

// In your webhook handler, after the Standard Webhooks signature is verified:
let alarm: Alarm = envelope::open_as(&body)?;
println!("{} P{}: {}", alarm.alarm, alarm.priority, alarm.title.en);
```

`open_as` refuses an event of another type, a `dataschema` other than the type's, a missing
`time`, `subject`, `partitionkey` or `dataclassification`, a classification below the type's, and
data that does not match the closed payload. Each refusal names the attribute.

To send an event of flexpool's own types, `Envelope::new` takes the type, the payload, the subject
(also the partition key) and `Required`: `source`, `id`, `time`, the chain (`correlationid`,
`causationid`) and the actor, the last two `None` only for a pass the clock started. The type's
classification is a floor: `in_home()` raises an alarm about one unit in a home to
`confidential`, GDPR, `standard`, and nothing lowers it. A type of your own goes through
`Envelope::declared` with its own schema and floor. [Events](@/events.md) lists every type with
its schema.

## Staying interchangeable

- Speak the contracts, not the crates: receivers select by `dataschema`, never by your `type` or
  your name, so a service of yours can stand in for flexpool's.
- Keep `source` your deployment's URI and `id` unique within it; receivers deduplicate on the pair.
- Sign every webhook with a `whsec_` secret per receiver (Standard Webhooks), and put every
  state-changing route behind authentication.
