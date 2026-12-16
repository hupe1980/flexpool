# Nahwärme Nord: a heat site

An invented heat network of about 120 houses with a 2 MW gas CHP, a 12 MWh tank and a 4 MW peak
boiler. The figures are typical of such a site, not of a real one.

- `nahwaerme-nord.toml`: the site (unit, tank, boiler) and where its demand is.
- `nahwaerme-nord.csv`: hourly heat demand from 1 September to 31 October 2025 (`start_utc,heat_mw`),
  synthetic: a daily shape with morning and evening peaks that grows as the autumn gets colder.

```sh
flexpool heat check examples/heat/nahwaerme-nord.toml
flexpool heat plan  examples/heat/nahwaerme-nord.toml --scenario examples/scenarios/demo.toml
```

The daemon plans it when `heat.site` names the file (the demo stack does). See
[Heat](https://hupe1980.github.io/flexpool/heat/) in the docs.
