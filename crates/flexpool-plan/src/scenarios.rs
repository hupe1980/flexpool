//! Price scenarios from forecast quantiles: probcast's Gaussian copula with the errors' own time
//! correlation, held within the market's price limits.

use flexpool_forecast::Forecast;
use probcast::Copula;

use crate::PlanError;

/// Scenarios drawn per day.
pub const SCENARIOS: usize = 200;

/// [`SCENARIOS`] price paths for `forecast` (one value per interval), latent AR(1) with `rho` per
/// step, within `[lo, hi]`; the same `seed` gives the same paths.
///
/// # Errors
/// [`PlanError::Forecast`] for a forecast without intervals or with decreasing quantiles.
pub fn draw(
    forecast: &Forecast,
    rho: f64,
    seed: u64,
    lo: f64,
    hi: f64,
) -> Result<Vec<Vec<f64>>, PlanError> {
    let paths = || {
        let q = forecast.quantiles()?;
        q.sample(
            &Copula::ar1(q.len(), rho.clamp(0.0, 0.99))?,
            SCENARIOS,
            seed,
        )?
        .clamped(lo, hi)
    };
    Ok(paths()
        .map_err(|e| PlanError::Forecast(e.to_string()))?
        .iter()
        .map(<[f64]>::to_vec)
        .collect())
}
