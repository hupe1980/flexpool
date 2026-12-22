# An EnergyBench entry

[EnergyBench](https://github.com/ujohn33/foretec-energy-bench) scores day-ahead forecasts for European
bidding zones every day, before the gate and in public. `flexpool_ridge/` is a ready entry for its
price series: flexpool's `ridge` model behind EnergyBench's subprocess contract. `flexpool_ridge_weather/`
is the same with the zone's day-ahead load, wind and solar forecasts (`inputs: [history, nwp, load_forecast]`),
through `flexpool forecast day --model ridge-weather`; it needs flexpool v0.13.0 or later.

| File | What |
|---|---|
| `model.yaml` | Name, targets and runner, as EnergyBench reads them; `live: false` until their backtest has run |
| `forecaster.py` | Passes each price history to `flexpool forecast day` and returns the deciles; the weather entry adds three covariate columns |
| `install.sh` | Builds the binary with cargo from the pinned tag's commit, with its locked dependencies |

## Send a version

The entry on EnergyBench's side: [pull request 6](https://github.com/ujohn33/foretec-energy-bench/pull/6).

1. `install.sh` pins a tag and the commit it names, and builds with `cargo install --locked`, as the
   maintainer asked on 13 December 2026. For a newer release, change `TAG` and `COMMIT`
   (`git rev-list -n1 <tag>`). A tag that no longer names the commit installs nothing; a lightweight or
   an annotated tag both work.
2. In a clone of EnergyBench, copy each folder to `models/`. On Linux run
   `scripts/install_model_envs.sh flexpool`, which puts the binary into the entries' shared environment,
   and try it offline: `foretec-live --source synthetic forecast --models flexpool_ridge naive_weekly`.
   The synthetic source builds no covariates, so the weather entry runs only with real data.
3. Open the pull request. It publishes under your name, so a person decides it.

The entry stays `live: false` until the maintainers' backtest (15 September to 1 October) is in; they
remove the line, as for their own models. It needs no secret: since 13 December a model in its own
environment sees only `PATH`, `HOME`, the locale and `HF_HOME`, and `forecaster.py` reads no variable.

The entry follows EnergyBench's contract as of 13 December 2026.
