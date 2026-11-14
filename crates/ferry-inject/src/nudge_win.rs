//! `ferry go` on Windows: warp, then one relative motion the capture hook takes as a push.

use crate::{Error, Result, Target};

pub fn nudge(_target: &Target, x: f64, y: f64, dx: f64, dy: f64) -> Result<()> {
    ferry_win::inject::nudge(x, y, dx, dy).map_err(|e| Error::Input(e.to_string()))
}
