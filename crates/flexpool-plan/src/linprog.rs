//! A small linear programme over Clarabel: minimise `q·x` subject to equality rows and `≤` rows.
//!
//! The storage LP builds its matrices by hand for speed; the heat site (047) and the pool's
//! flexibility envelope (048) are small and read better as rows.

use clarabel::algebra::CscMatrix;
use clarabel::solver::{
    DefaultSettingsBuilder, DefaultSolver, IPSolver, NonnegativeConeT, SolverStatus,
    SupportedConeT, ZeroConeT,
};

use crate::PlanError;

/// Interior-point iteration bound: deterministic, unlike a time limit.
const MAX_ITER: u32 = 200;

/// One row: `Σ coefficient · x[column]` against a right-hand side.
#[derive(Debug, Clone, Default)]
pub(crate) struct Row(Vec<(usize, f64)>);

impl Row {
    /// An empty row.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Adds `v · x[col]`.
    pub(crate) fn with(mut self, col: usize, v: f64) -> Self {
        if v != 0.0 {
            self.0.push((col, v));
        }
        self
    }
}

/// `minimise q·x` over `n` variables.
#[derive(Debug, Clone)]
pub(crate) struct Lp {
    q: Vec<f64>,
    eq: Vec<(Row, f64)>,
    le: Vec<(Row, f64)>,
}

/// A solution: the variables.
#[derive(Debug, Clone)]
pub(crate) struct Solution {
    pub x: Vec<f64>,
}

impl Lp {
    /// A programme over `n` variables with objective `q` (length `n`).
    pub(crate) fn new(q: Vec<f64>) -> Self {
        Self {
            q,
            eq: Vec::new(),
            le: Vec::new(),
        }
    }

    /// `row = rhs`.
    pub(crate) fn eq(&mut self, row: Row, rhs: f64) {
        self.eq.push((row, rhs));
    }

    /// `row ≤ rhs`.
    pub(crate) fn le(&mut self, row: Row, rhs: f64) {
        self.le.push((row, rhs));
    }

    /// `lo ≤ x[col] ≤ hi`.
    pub(crate) fn bound(&mut self, col: usize, lo: f64, hi: f64) {
        self.le(Row::new().with(col, -1.0), -lo);
        self.le(Row::new().with(col, 1.0), hi);
    }

    /// Solves the programme. `AlmostSolved` counts as solved: the caller's checks decide.
    ///
    /// # Errors
    /// [`PlanError::Solver`] when Clarabel reports anything else (infeasible, unbounded, too many
    /// iterations).
    pub(crate) fn solve(&self) -> Result<Solution, PlanError> {
        let n = self.q.len();
        let (mut rows, mut cols, mut vals, mut b) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (r, (row, rhs)) in self.eq.iter().chain(&self.le).enumerate() {
            for &(c, v) in &row.0 {
                rows.push(r);
                cols.push(c);
                vals.push(v);
            }
            b.push(*rhs);
        }
        let m = self.eq.len() + self.le.len();
        let a = CscMatrix::new_from_triplets(m, n, rows, cols, vals);
        let p = CscMatrix::zeros((n, n));
        let cones: [SupportedConeT<f64>; 2] =
            [ZeroConeT(self.eq.len()), NonnegativeConeT(self.le.len())];
        let settings = DefaultSettingsBuilder::default()
            .verbose(false)
            .max_iter(MAX_ITER)
            .build()
            .map_err(|e| PlanError::Solver(e.to_string()))?;
        let mut solver = DefaultSolver::new(&p, &self.q, &a, &b, &cones, settings)
            .map_err(|e| PlanError::Solver(format!("{e:?}")))?;
        solver.solve();
        let sol = &solver.solution;
        if !matches!(
            sol.status,
            SolverStatus::Solved | SolverStatus::AlmostSolved
        ) {
            return Err(PlanError::Solver(format!("{:?}", sol.status)));
        }
        Ok(Solution { x: sol.x.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// min −x − 2y s.t. x + y = 1, 0 ≤ x, y ≤ 1 → y = 1.
    #[test]
    fn solves_a_two_variable_programme() {
        let mut lp = Lp::new(vec![-1.0, -2.0]);
        lp.eq(Row::new().with(0, 1.0).with(1, 1.0), 1.0);
        lp.bound(0, 0.0, 1.0);
        lp.bound(1, 0.0, 1.0);
        let s = lp.solve().expect("a solution");
        assert!(
            s.x[0].abs() < 1e-6 && (s.x[1] - 1.0).abs() < 1e-6,
            "{:?}",
            s.x
        );
    }

    #[test]
    fn an_infeasible_programme_is_refused() {
        let mut lp = Lp::new(vec![1.0]);
        lp.eq(Row::new().with(0, 1.0), 2.0);
        lp.bound(0, 0.0, 1.0);
        assert!(matches!(lp.solve(), Err(PlanError::Solver(_))));
    }
}
