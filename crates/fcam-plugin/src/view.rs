//! After the setup entry, the viewport turns so the user looks at the part the way the tool does:
//! from the side the tool comes from (`+z`: Top, `-z`: Bottom, `+x`: Right, `-x`: Left, `+y`:
//! Back, `-y`: Front). The host applies the last view command of a run once the run lands; it is
//! display only, never saved and never an undo step. The camera turns only when the call sets
//! the orientation or makes a new job, and not with `turn_view: false`, so changing a setup's
//! stock or post leaves the view where the user put it. A host that cannot turn it leaves the
//! setup as it is.

use serde_json::{Map, Value, json};

use crate::turn::Orientation;
use crate::{EntryError, Host, refuse};

/// The setup entry's own field for this: whether to turn the view (default true).
pub(crate) const TURN_VIEW: &str = "turn_view";

/// Takes `turn_view` out of the setup entry's parameters and says which way to look, if the
/// camera should turn at all.
pub(crate) fn wanted(params: &mut Value) -> Result<Option<Orientation>, EntryError> {
    let Some(map) = params.as_object_mut() else { return Ok(None) };
    let turn = match map.remove(TURN_VIEW) {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => b,
        Some(_) => return Err(refuse(TURN_VIEW, "ja oder nein")),
    };
    if !turn {
        return Ok(None);
    }
    orientation_of(map)
}

fn orientation_of(map: &Map<String, Value>) -> Result<Option<Orientation>, EntryError> {
    match map.get("orientation") {
        Some(Value::Null) | None => Ok(map.get("new").and_then(Value::as_bool).unwrap_or(false).then_some(Orientation::PlusZ)),
        // The setup entry checks the value itself and names it when it is wrong.
        Some(v) => Ok(serde_json::from_value(v.clone()).ok()),
    }
}

/// The standard view that looks from the side the tool comes from.
pub(crate) fn standard(o: Orientation) -> &'static str {
    match o {
        Orientation::PlusZ => "top",
        Orientation::MinusZ => "bottom",
        Orientation::PlusX => "right",
        Orientation::MinusX => "left",
        Orientation::PlusY => "back",
        Orientation::MinusY => "front",
    }
}

/// Turns the view and says so in the setup entry's reply. The view is display only: a host that
/// cannot turn it (an older SolidCraft, a host without a window) never fails the setup, and the
/// reply then has no `view`.
pub(crate) fn look(host: &mut dyn Host, o: Orientation, reply: &mut Value) {
    let view = standard(o);
    if host.run("view.apply", json!({"view": view})).is_ok()
        && let Some(map) = reply.as_object_mut()
    {
        map.insert("view".into(), json!(view));
    }
}

#[cfg(test)]
mod tests;
