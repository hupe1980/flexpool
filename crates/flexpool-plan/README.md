# flexpool-plan

Day-ahead and intraday-auction planning on Clarabel. No I/O.

- **Battery pools:** price scenarios from forecast deciles, a storage LP with a CVaR risk term, water
  values from the duals, protective limit orders and their paper execution, the re-plan in each
  intraday auction with its track record.
- **What a pool can carry:** the shared battery every member can follow, and an exact check that they
  follow a schedule.
- **Heat:** a CHP or heat pump with tank and peak boiler, planned with and without the tank.

Every plan is re-simulated before it is returned.

Part of [flexpool](https://github.com/hupe1980/flexpool), an open-source virtual power plant for
aggregators: [documentation](https://hupe1980.github.io/flexpool/plan/) · [API reference](https://docs.rs/flexpool-plan).

## License

Licensed under either of MIT or Apache-2.0, at your option.
