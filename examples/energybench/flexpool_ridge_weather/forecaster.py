"""flexpool's `ridge-weather` model: the price history and three day-ahead covariates in, nine deciles per quarter-hour out.

Source: https://github.com/hupe1980/flexpool (crates/flexpool-forecast/src/ridge.rs). The covariates of the series' zone
are the ENTSO-E load forecast, the ensemble-mean wind speed at 100 m (onshore and offshore averaged) and the
ensemble-mean tilted irradiance. Gaps of up to an hour are interpolated; a longer one stays empty, and the model refuses
a delivery day it does not cover. The binary is put beside the environment's python by install.sh, which builds it from
a pinned commit. It makes no network request.
"""
import io
import json
import subprocess
import sys
from pathlib import Path

import pandas as pd
from fl_io import write_output

FLEXPOOL = Path(sys.executable).parent / "flexpool"  # not resolve(): the venv python is a symlink
STEP = pd.Timedelta("15min")


def drivers(cov: pd.DataFrame, zone: str) -> pd.DataFrame:
    """load_mw, wind_ms and solar_wm2 of `zone`, by UTC quarter-hour."""
    wind = [f"{zone}.{b}.ens_mean.wind_speed_100m" for b in ("wind_onshore", "wind_offshore")]
    want = {"load_mw": [f"{zone}.load_fc.entsoe.load_mw"], "wind_ms": wind,
            "solar_wm2": [f"{zone}.solar.ens_mean.global_tilted_irradiance"]}
    out = {}
    for name, cols in want.items():
        have = [c for c in cols if c in cov.columns]
        if not have:
            raise RuntimeError(f"no {' or '.join(cols)} in the covariates")
        out[name] = cov[have].mean(axis=1, skipna=False)
    return pd.DataFrame(out)


def csv(history: pd.DataFrame, cov: pd.DataFrame, horizon: int) -> tuple[str, pd.Timestamp]:
    """The CSV `flexpool forecast day` reads: prices with their covariates, then the delivery day's covariates."""
    rows = history.sort_values("time_utc")
    t_hist = pd.DatetimeIndex(pd.to_datetime(rows["time_utc"], utc=True))
    t_fut = pd.date_range(t_hist[-1] + STEP, periods=horizon, freq=STEP)
    grid = t_hist.append(t_fut)
    x = cov.reindex(cov.index.union(grid)).interpolate(method="time", limit=3, limit_direction="both").reindex(grid)
    price = list(rows["value"]) + [float("nan")] * horizon
    cell = lambda v, f: "" if pd.isna(v) else format(v, f)
    lines = ["start_utc,price_eur_mwh,load_mw,wind_ms,solar_wm2\n"]
    for t, p, (load, wind, solar) in zip(grid, price, x[["load_mw", "wind_ms", "solar_wm2"]].itertuples(index=False)):
        lines.append(f"{t:%Y-%m-%dT%H:%M:%SZ},{cell(p, '.4f')},{cell(load, '.1f')},{cell(wind, '.3f')},{cell(solar, '.2f')}\n")
    return "".join(lines), t_fut[0]


def forecast(history: pd.DataFrame, cov: pd.DataFrame, horizon: int) -> tuple:
    """(median, deciles) for the `horizon` quarter-hours after `history`."""
    text, start = csv(history, cov, horizon)
    run = subprocess.run([FLEXPOOL, "forecast", "day", "--model", "ridge-weather"], input=text, capture_output=True, text=True)
    if run.returncode != 0:
        raise RuntimeError(run.stderr.strip())
    out = pd.read_csv(io.StringIO(run.stdout))
    if len(out) != horizon or pd.Timestamp(out["start_utc"].iloc[0]) != start:
        raise RuntimeError(f"forecast {len(out)} quarter-hours from {out['start_utc'].iloc[0]}, not {horizon} from {start}")
    q = out.drop(columns="start_utc").to_numpy()
    return q[:, 4], q


if __name__ == "__main__":
    req = json.loads(Path(sys.argv[1]).read_text())
    if req["quantiles"] != [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9]:
        raise SystemExit(f"flexpool forecasts the nine deciles, not {req['quantiles']}")
    cov = pd.read_parquet(req["covariates"])
    cov.index = pd.to_datetime(cov.index, utc=True)
    results, errors = {}, {}
    for key, history in pd.read_parquet(req["input"]).groupby("series", sort=False):
        try:
            results[key] = forecast(history, drivers(cov, key.rsplit("_", 1)[0]), req["horizon"][key])
        except (RuntimeError, OSError) as e:
            errors[key] = str(e)
    write_output(req, results, errors)
