# flexpool-events

The CloudEvents types [flexpool](https://github.com/hupe1980/flexpool) sends: each with the URI of
its JSON Schema and its data classification, the typed alarm, and an optional envelope to build and
open them on [cloudevents-kit](https://crates.io/crates/cloudevents-kit).

```toml
[dependencies]
flexpool-events = { version = "0.9", features = ["envelope"] }
```

```rust
use flexpool_events::alarm::Alarm;
use flexpool_events::envelope;

let alarm: Alarm = envelope::open_as(&body)?; // after the webhook signature is verified
println!("{} P{}: {}", alarm.alarm, alarm.priority, alarm.title.en);
```

`open_as` refuses an event of another type, a `dataschema` other than the type's, a missing
`time`, `subject`, `partitionkey` or `dataclassification`, a classification below the type's, and
data that does not match the closed payload; each refusal names the attribute.

| Feature | Adds |
|---|---|
| (none) | the catalogue: `EventType`, `find`, `ALL`; `no_std`, no dependencies |
| `serde` | `alarm::Alarm` |
| `envelope` | `envelope::Envelope` (build), `open`, `open_as` |
| `schema` | `schema::schema(t)`, the committed JSON Schema of a type's `data` |

Part of [flexpool](https://github.com/hupe1980/flexpool): [documentation](https://hupe1980.github.io/flexpool/) ·
[build your own service](https://hupe1980.github.io/flexpool/custom-service/) ·
[API reference](https://docs.rs/flexpool-events).

## License

Licensed under either of MIT or Apache-2.0, at your option.
