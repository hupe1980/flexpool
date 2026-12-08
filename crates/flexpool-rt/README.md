# flexpool-rt

flexpool's real-time plane, sans I/O: the signed plan as the core checks it, an aFRR controller stepping once a second (TSO target, ramp to 0 on a lost setpoint, manual setpoint, split with backup, PQ tolerance), and a battery plant and TSO trace for the sandbox.

Part of [flexpool](https://github.com/hupe1980/flexpool), an open-source virtual power plant for
aggregators: [documentation](https://hupe1980.github.io/flexpool/realtime/) · [API reference](https://docs.rs/flexpool-rt).

## License

Licensed under either of MIT or Apache-2.0, at your option.
