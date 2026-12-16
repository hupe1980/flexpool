# flexpool

The flexpool command line: check portfolios, scenarios and alarm journals, import ENTSO-E prices,
forecast the next day, backtest a battery, plan a heat site, make secrets and tokens, probe a daemon. It works on files and never links the daemon.

```sh
flexpool portfolio check examples/portfolios/demo     # every problem, with file and line
flexpool scenario run examples/scenarios/demo.toml    # replay a day, deterministically
flexpool prices url 2025-10-02                        # the ENTSO-E request; you send it with your token
flexpool prices import 2025-10-02.xml --day 2025-10-02 -o 2025-10-02.csv
flexpool forecast day prices.csv                      # tomorrow's price deciles, from the days before
flexpool forecast board prices.csv --days 28          # which model was better, and whether that is luck
flexpool backtest da.csv --ida1 ida1.csv              # what a battery earned in each auction
flexpool heat plan examples/heat/nahwaerme-nord.toml --scenario examples/scenarios/demo.toml  # what the tank saves
flexpool alarms verify alarms.jsonl                   # the journal's hash chain
flexpool token new                                    # a token for the client, its hash for the config
```

Exit codes: 0 success, 1 unhealthy or no randomness, 2 a file has problems.

Part of [flexpool](https://github.com/hupe1980/flexpool): [documentation](https://hupe1980.github.io/flexpool/) ·
[API reference](https://docs.rs/flexpool).

## License

Licensed under either of MIT or Apache-2.0, at your option.
