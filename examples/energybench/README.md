# An EnergyBench entry

[EnergyBench](https://github.com/ujohn33/foretec-energy-bench) scores day-ahead forecasts for European
bidding zones every day, before the gate and in public. `flexpool_ridge/` is a ready entry for its
price series: flexpool's `ridge` model behind EnergyBench's subprocess contract.

| File | What |
|---|---|
| `model.yaml` | Name, targets and runner, as EnergyBench reads them |
| `forecaster.py` | Passes each price history to `flexpool forecast day` and returns the deciles |
| `install.sh` | Downloads the released binary into a folder and refuses any other than the pinned one |

## Send a version

The entry on EnergyBench's side: [pull request 6](https://github.com/ujohn33/foretec-energy-bench/pull/6).

1. `install.sh` pins a release and the SHA-256 of its two Linux archives. For a newer release, change
   `VERSION` and take both values from its `SHA256SUMS`.
2. In a clone of EnergyBench, copy the folder to `models/flexpool_ridge`. On Linux run
   `scripts/install_model_envs.sh flexpool`, which puts the binary into the entry's own environment, and
   try it offline: `foretec-live --source synthetic forecast --models flexpool_ridge naive_weekly`.
3. Open the pull request. It publishes under your name, so a person decides it.

The entry follows EnergyBench's contract as of 11 December 2026.
