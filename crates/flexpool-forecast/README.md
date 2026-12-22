# flexpool-forecast

Day-ahead price forecasts for flexpool, on [probcast](https://docs.rs/probcast). The crate adds what is
specific to a day-ahead price: `ridge`, a small linear model that learns from 28 days of prices, and
`ridge-weather`, the same with the day-ahead load, wind and solar forecasts as covariates; the
market calendar and the cut-off 30 minutes before the gate; and a board that scores every model at
that cut-off and says which differences are real (95 % intervals, Diebold–Mariano, the 90 % model
confidence set). No I/O and no clock.

On real prices from April to December 2026 `ridge` had 35 to 42 % less absolute error than last week's
prices in six bidding zones
([the numbers](https://hupe1980.github.io/flexpool/forecast/#on-real-prices)).

Part of [flexpool](https://github.com/hupe1980/flexpool), an open-source virtual power plant for
aggregators: [documentation](https://hupe1980.github.io/flexpool/forecast/) · [API reference](https://docs.rs/flexpool-forecast).

## License

Licensed under either of MIT or Apache-2.0, at your option.
