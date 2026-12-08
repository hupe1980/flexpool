# flexpool-forecast

Day-ahead price forecasts for flexpool: nine deciles per quarter hour behind one trait (`Forecaster`), seasonal baselines and a median ensemble, scored on EnergyBench's protocol: MAE, RMSE, bias, WIS, the 80 % interval's Winkler score and coverage, relative scores and a Bradley–Terry Elo. No I/O.

Part of [flexpool](https://github.com/hupe1980/flexpool), an open-source virtual power plant for
aggregators: [documentation](https://hupe1980.github.io/flexpool/forecast/) · [API reference](https://docs.rs/flexpool-forecast).

## License

Licensed under either of MIT or Apache-2.0, at your option.
