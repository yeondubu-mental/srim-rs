//! `TRIM.cfg`, on top of the settings reader in `srim-io`.

use crate::error::Result;
use crate::json::Json;
use srim_io::tables::embedded::TRIM_CFG;
use srim_io::trimin::{self, TrimSettings};

/// The stock `TRIM.cfg` with another recoil stack limit (at least 2).
pub fn build_trim_cfg(recoil_limit: i32) -> Result<Vec<u8>> {
    Ok(trimin::build_trim_cfg(recoil_limit, TRIM_CFG)?)
}

/// [`build_trim_cfg`] from `{"recoil_limit": 17}`.
pub fn build_trim_cfg_from_json(text: &str) -> Result<Vec<u8>> {
    build_trim_cfg(Json::parse(text)?.require("recoil_limit")?.integer("recoil_limit")?)
}

/// The file TRIM writes when its window closes after a run with `cfg`. The
/// plot background is black unless the user switched it to white.
pub fn render_gui_exit_cfg(cfg: &[u8], white_background: bool) -> Result<Vec<u8>> {
    let background = if white_background { 0xff_ffff } else { 0 };
    Ok(TrimSettings::parse(cfg)?.render_gui_exit(background, TRIM_CFG)?)
}
