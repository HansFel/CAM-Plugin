//! Starting cutting data for the job's `tool` entry: the feed and spindle speed a tool starts
//! with in a material, from `fcam-core`'s cutting tables (`CuttingData::starting` through
//! [`Tool::cutting_for`], then [`CuttingData::speeds`]), capped at the machine's `max_rpm`.
//! The tables themselves stay in `fcam-core`.

use fcam_core::{MATERIALS, Tool, valid_material};

use super::{EntryError, refuse};

/// Starting feed (mm/min) and spindle speed (1/min) for `tool` in `material`, capped at
/// `max_rpm`. Refuses with field `material` for an unknown material (listing the known ones),
/// and with `tool_kind` for a kind without cutting data.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn starting_speeds(tool: &Tool, material: &str, max_rpm: Option<f64>) -> Result<(f64, f64), EntryError> {
    if !valid_material(material) || !MATERIALS.contains(&material) {
        return Err(refuse("material", format!("unknown material `{material}`; the known ones are {}", MATERIALS.join(", "))));
    }
    let data = tool
        .cutting_for(material)
        .ok_or_else(|| refuse("tool_kind", format!("no starting cutting data for a {} in {material}", tool.kind.label())))?;
    let speeds = data.speeds(tool, max_rpm)?;
    Ok((speeds.feed, speeds.spindle_rpm))
}

#[cfg(test)]
mod tests;
