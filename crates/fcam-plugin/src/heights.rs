//! Where a cut starts and where it ends, the same way in every milling operation (FCam 0.54):
//! "Start bei" (`start`) and "Ende bei" (`end`) with their offset, pick and number fields.
//!
//! The choices are resolved each time the operation is planned, so a start at the stock's top
//! follows the stock and one at the body's top follows the model. [`apply`] turns them into the
//! fields the entries already take: `top_z` and `bottom_z` (model Z in the setup's turned frame),
//! `top` and `depth` (work Z and depth below the top), and two of its own, `top_offset` (the top
//! that far above the operation's own plane: the sketch plane, or the picked edges' or faces'
//! height) and `bottom_plane` (the cut ends on that plane). An operation kept by FCam up to 0.53
//! (without `start` or `end`) plans as before. A script gets the manifest's defaults from the
//! app (start at the stock's top), like the dialog.
//!
//! The stock's top comes from the job ([`STOCK_TOP_Z`], filled by `job::fill`); an operation
//! outside a job cannot start there.

use serde_json::{Map, Value, json};

use crate::{EntryError, Host, refuse};

/// The entries whose dialog has the height fields.
pub(crate) const ENTRIES: &[&str] = &["sketch", "sketch-slot", "sketch-edge", "model-face"];

/// The field `job::fill` puts the setup's stock top in (model Z in the setup's turned frame).
pub(crate) const STOCK_TOP_Z: &str = "stock_top_z";

/// The field `job::fill` puts the setup's stock in XY in, `[x_min, y_min, x_max, y_max]` (model
/// coordinates in the setup's turned frame). "Planen" from the stock's top faces all of it
/// (`stock_area`, FCam 0.54.1).
pub(crate) const STOCK_XY: &str = "stock_xy";

/// The value of `start` for the stock's top, the dialog's default.
pub(crate) const START_STOCK: &str = "stock";

/// Where the cut starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Start {
    /// The top of the setup's stock, plus the offset.
    Stock,
    /// The top of the operation's body (else of the whole design), plus the offset.
    Body,
    /// The operation's own plane (sketch, picked edges or faces), plus the offset.
    Face,
    /// Picked on the model ("Oberkante bei", `top_at`).
    Pick,
    /// Typed as work Z ("Oberkante Z", `top`).
    Value,
}

/// Where the cut ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum End {
    /// On the operation's own plane: the picked face is cut to size.
    Face,
    /// Picked on the model ("Tiefe bis", `depth_at`).
    Pick,
    /// `depth` below the start.
    Depth,
}

fn start_of(text: &str) -> Result<Start, EntryError> {
    Ok(match text {
        START_STOCK => Start::Stock,
        "body" => Start::Body,
        "face" => Start::Face,
        "pick" => Start::Pick,
        "value" => Start::Value,
        other => return Err(refuse("start", format!("`{other}` ist kein Start; stock, body, face, pick oder value"))),
    })
}

fn end_of(text: &str) -> Result<End, EntryError> {
    Ok(match text {
        "face" => End::Face,
        "pick" => End::Pick,
        "depth" => End::Depth,
        other => return Err(refuse("end", format!("`{other}` ist kein Ende; face, pick oder depth"))),
    })
}

/// A text field: none when absent, null or empty.
fn text(fields: &Map<String, Value>, key: &str) -> Result<Option<String>, EntryError> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().to_owned())),
        Some(_) => Err(refuse(key, "ist ein Text")),
    }
}

/// A number field: none when absent or null.
fn number(fields: &Map<String, Value>, key: &str) -> Result<Option<f64>, EntryError> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|n| n.is_finite()).map(Some).ok_or_else(|| refuse(key, "ist eine endliche Zahl")),
    }
}

/// Turns `start`, `start_offset` and `end` of an operation of `entry` into the fields its plan
/// takes (see the module documentation), and removes them and [`STOCK_TOP_Z`]. `host` sees the
/// model in the setup's turned frame. Does nothing for other entries; a field the choice does not
/// use is dropped, so a value left in a hidden dialog field never counts.
pub(crate) fn apply(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>) -> Result<(), EntryError> {
    let stock_top = number(fields, STOCK_TOP_Z)?;
    fields.remove(STOCK_TOP_Z);
    let stock_xy = fields.remove(STOCK_XY);
    if !ENTRIES.contains(&entry) {
        return Ok(());
    }
    let start = text(fields, "start")?.map(|s| start_of(&s)).transpose()?;
    let end = text(fields, "end")?.map(|s| end_of(&s)).transpose()?;
    let offset = number(fields, "start_offset")?.unwrap_or(0.0);
    for key in ["start", "end", "start_offset"] {
        fields.remove(key);
    }
    // "Planen" had "Aufmaß oben" up to 0.53; with a start it would no longer count.
    if entry == "model-face" && start.is_some() && fields.get("stock_top").is_some_and(|v| !v.is_null()) {
        return Err(refuse(
            "stock_top",
            "„Aufmaß oben“ gibt es seit FCam 0.54 nicht mehr: „Start bei Fläche“ (start face) mit „Versatz Start“ (start_offset)",
        ));
    }
    // A chamfer's depth comes from its width: it has no end.
    let chamfer = entry == "sketch-edge" && fields.get("kind").and_then(Value::as_str) != Some("engrave");
    if let Some(start) = start {
        match start {
            Start::Stock => {
                let z = stock_top.ok_or_else(|| {
                    refuse("start", "„Start bei Rohteil-Oberkante“ braucht einen Job mit Aufspannung; im Job planen oder einen anderen Start wählen")
                })?;
                set_top_z(fields, z + offset);
                // "Planen" from the stock's top takes all of the stock down, not only the faces.
                if entry == "model-face"
                    && let Some(area) = stock_xy
                {
                    fields.insert("stock_area".into(), area);
                }
            }
            Start::Body => {
                let body = text(fields, "body")?;
                let z = body_top(host, body.as_deref())?;
                set_top_z(fields, z + offset);
            }
            Start::Face => {
                fields.remove("top");
                fields.remove("top_z");
                fields.insert("top_offset".into(), json!(offset));
            }
            Start::Pick => {
                fields.remove("top");
                if number(fields, "top_z")?.is_none() {
                    return Err(refuse(
                        crate::selection::TOP_AT,
                        "„Start bei angeklickt“: eine Fläche, Kante oder einen Punkt für die Oberkante anklicken",
                    ));
                }
            }
            Start::Value => {
                fields.remove("top_z");
                if number(fields, "top")?.is_none() {
                    return Err(refuse("top", "„Start bei Z-Wert“: die Oberkante Z eingeben"));
                }
            }
        }
    }
    if let Some(end) = end.filter(|_| !chamfer) {
        match end {
            End::Face => {
                fields.remove("bottom_z");
                fields.remove("depth");
                fields.insert("bottom_plane".into(), json!(true));
            }
            End::Pick => {
                if number(fields, "bottom_z")?.is_none() {
                    return Err(refuse(
                        crate::selection::DEPTH_AT,
                        "„Ende bei angeklickt“: eine Fläche, Kante oder einen Punkt für die Tiefe anklicken",
                    ));
                }
                fields.remove("depth");
            }
            End::Depth => {
                fields.remove("bottom_z");
                if !number(fields, "depth")?.is_some_and(|d| d > 0.0) {
                    return Err(refuse("depth", "„Ende bei Tiefe ab Start“: eine Tiefe über 0 mm eingeben"));
                }
                if entry == "model-face" {
                    fields.insert("depth_from_top".into(), json!(true));
                }
            }
        }
    }
    Ok(())
}

fn set_top_z(fields: &mut Map<String, Value>, z: f64) {
    fields.remove("top");
    fields.insert("top_z".into(), json!(z));
}

/// The highest point of `body`, or of every body when none is named (model Z in the frame the
/// host turns to).
fn body_top(host: &mut dyn Host, body: Option<&str>) -> Result<f64, EntryError> {
    let reply = host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?;
    let rows = reply.get("bodies").and_then(Value::as_array).cloned().unwrap_or_default();
    let top = rows
        .iter()
        .filter(|b| body.is_none_or(|name| b.get("name").and_then(Value::as_str) == Some(name)))
        .filter_map(|b| b.get("bbox")?.get("max")?.get(2)?.as_f64())
        .fold(f64::NEG_INFINITY, f64::max);
    if top.is_finite() {
        Ok(top)
    } else {
        Err(refuse(
            "start",
            match body {
                Some(name) => format!("`{name}` hat keinen Kasten; für „Körper-Oberkante“ einen Körper mit Ausdehnung wählen"),
                None => "die Konstruktion hat keinen Körper; „Körper-Oberkante“ braucht einen".to_owned(),
            },
        ))
    }
}

/// The height choices an operation kept by FCam up to 0.53 (without `start`) planned with, for its
/// edit form: so saving the form again keeps the cut where it was. Does nothing for an operation
/// that has them.
pub(crate) fn legacy_choices(entry: &str, params: &mut Map<String, Value>) {
    if !ENTRIES.contains(&entry) || params.contains_key("start") {
        return;
    }
    if entry == "model-face" {
        // Up to 0.53: from `stock_top` (default 1) above the face down to `depth` below it.
        let above = params.remove("stock_top").and_then(|v| v.as_f64()).unwrap_or(1.0);
        let below = params.get("depth").and_then(Value::as_f64).unwrap_or(0.0);
        params.insert("start".into(), json!("face"));
        params.insert("start_offset".into(), json!(above));
        if below > 0.0 {
            params.insert("end".into(), json!("depth"));
            params.insert("depth".into(), json!(above + below));
        } else {
            params.insert("end".into(), json!("face"));
        }
        return;
    }
    let start = if params.get("top_z").is_some_and(|v| !v.is_null()) {
        "pick"
    } else if params.get("top").is_some_and(|v| !v.is_null()) {
        "value"
    } else {
        "face"
    };
    params.insert("start".into(), json!(start));
    let end = if params.get("bottom_z").is_some_and(|v| !v.is_null()) { "pick" } else { "depth" };
    params.insert("end".into(), json!(end));
}

/// The dialog's line "Start … → Ende …" for an operation of `entry` with the dialog's `values`
/// (FCam 0.54). `stock_top` is the setup's stock top in work Z when the job alone gives it (the
/// dialog hook does not read the model); a start or end the hook cannot work out is named in
/// words. None for other entries and without `start`.
pub(crate) fn summary(entry: &str, values: &Map<String, Value>, stock_top: Option<f64>) -> Option<String> {
    if !ENTRIES.contains(&entry) {
        return None;
    }
    let start = text(values, "start").ok()??;
    let end = text(values, "end").ok()??;
    summary_fields(
        &start,
        number(values, "start_offset").ok().flatten().unwrap_or(0.0),
        number(values, "top").ok().flatten(),
        &end,
        number(values, "depth").ok().flatten(),
        stock_top,
        entry == "sketch-edge" && values.get("kind").and_then(Value::as_str) != Some("engrave"),
    )
}

/// The height summary from plain fields, the same words as [`summary`] — for readers that hold
/// the fields already (the jobs panel's lite records) and have no values map. `None` without
/// both a `start` and an `end`, like [`summary`].
pub(crate) fn summary_fields(
    start: &str,
    offset: f64,
    top: Option<f64>,
    end: &str,
    depth: Option<f64>,
    stock_top: Option<f64>,
    chamfer: bool,
) -> Option<String> {
    let start = start_of(start).ok()?;
    let shifted = |name: &str| if offset == 0.0 { name.to_owned() } else { format!("{name} {}", signed(offset)) };
    let (start_text, start_z) = match start {
        Start::Stock => match stock_top {
            Some(z) => (format!("Z {} ({})", crate::job::mm(z + offset), shifted("Rohteil-Oberkante")), Some(z + offset)),
            None => (shifted("Rohteil-Oberkante"), None),
        },
        Start::Body => (shifted("Körper-Oberkante"), None),
        Start::Face => (shifted("Fläche / Skizzenebene"), None),
        Start::Pick => ("angeklickte Höhe".to_owned(), None),
        Start::Value => match top {
            Some(z) => (format!("Z {}", crate::job::mm(z)), Some(z)),
            None => ("Z-Wert fehlt".to_owned(), None),
        },
    };
    let end_text = if chamfer {
        "aus der Fasenbreite".to_owned()
    } else {
        match end_of(end).ok()? {
            End::Face => "Fläche / Skizzenebene".to_owned(),
            End::Pick => "angeklickte Höhe".to_owned(),
            End::Depth => match (depth.filter(|d| *d > 0.0), start_z) {
                (Some(d), Some(z)) => format!("Z {} ({} mm tiefer)", crate::job::mm(z - d), crate::job::mm(d)),
                (Some(d), None) => format!("{} mm tiefer", crate::job::mm(d)),
                (None, _) => "Tiefe fehlt".to_owned(),
            },
        }
    };
    Some(format!("Start {start_text} → Ende {end_text}"))
}

/// An offset with its sign: "+0,5", "-1".
fn signed(v: f64) -> String {
    if v < 0.0 { crate::job::mm(v) } else { format!("+{}", crate::job::mm(v)) }
}

#[cfg(test)]
mod tests;
