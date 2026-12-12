//! Where a cut starts and where it ends, the same way in every milling operation (FCam 0.54):
//! "Start bei" (`start`) and "Ende bei" (`end`) with their offset, pick and number fields.
//!
//! FCam 0.59 asks the end first, as "Boden", and measures a depth from the operation's own plane
//! (the sketch plane, the picked edges' or faces' height) instead of from the start:
//! "Tiefe unter Fläche / Skizzenebene" (`below`), "durch das Teil" (`through`: the body's lowest
//! point plus `breakthrough`), and "Z-Wert" (`value`: `end_z`, work Z). The start is automatic
//! by default (the stock's top, without a job the model's top) and sits below the end in the
//! dialog. "Tiefe ab Start" (`depth`) stays for operations made with it up to 0.58; the dialog
//! offers it only to them ([`end_choices`]).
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
pub(crate) const ENTRIES: &[&str] = &["sketch", "sketch-slot", "sketch-edge", "model-face", "rect", "hole-pattern"];

/// The entries without a face or sketch plane of their own (FCam 0.59): their start is the stock
/// top, a body's top, a pick or a Z value, and their depth counts from that start.
pub(crate) const PLANELESS: &[&str] = &["rect", "hole-pattern"];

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
    /// `depth` below the operation's own plane (FCam 0.59, the default for sketches).
    Below,
    /// Picked on the model ("Tiefe bis", `depth_at`).
    Pick,
    /// Through the part: `breakthrough` below the lowest point of the body (else of every body).
    Through,
    /// Typed as work Z (`end_z`).
    Value,
    /// `depth` below the start (up to FCam 0.58).
    Depth,
}

/// The value of `end` for a depth below the start, kept for operations made with it.
pub(crate) const END_FROM_START: &str = "depth";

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
        "below" => End::Below,
        "pick" => End::Pick,
        "through" => End::Through,
        "value" => End::Value,
        END_FROM_START => End::Depth,
        other => return Err(refuse("end", format!("`{other}` ist kein Boden; face, below, pick, through, value oder depth"))),
    })
}

/// The choices of `end` the dialog offers for an operation whose end is `current`, from the
/// manifest's `all`: every one but "Tiefe ab Start", which only an operation made with it keeps.
pub(crate) fn end_choices(all: &[String], current: Option<&str>) -> Vec<String> {
    all.iter().filter(|c| c.as_str() != END_FROM_START || current == Some(END_FROM_START)).cloned().collect()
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
    let end_z = number(fields, "end_z")?;
    let zero_z = number(fields, "zero_z")?.unwrap_or(0.0);
    for key in ["start", "end", "start_offset", "end_z"] {
        fields.remove(key);
    }
    // "Planen" had "Aufmaß oben" up to 0.53; with a start it would no longer count.
    if entry == "model-face" && start.is_some() && fields.get("stock_top").is_some_and(|v| !v.is_null()) {
        return Err(refuse(
            "stock_top",
            "„Aufmaß oben“ gibt es seit FCam 0.54 nicht mehr: „Start: Fläche / Skizzenebene“ (start face) mit „Versatz Start“ (start_offset)",
        ));
    }
    if PLANELESS.contains(&entry) {
        if start == Some(Start::Face) {
            return Err(refuse(
                "start",
                "Rechteck und Bohrbild haben keine eigene Fläche: Start automatisch, Körper-Oberkante, angeklickt oder Z-Wert",
            ));
        }
        if matches!(end, Some(End::Face | End::Below)) {
            return Err(refuse(
                "end",
                "Rechteck und Bohrbild haben keine eigene Fläche: Boden als Tiefe unter dem Start, angeklickt, durch das Teil oder Z-Wert",
            ));
        }
    }
    // A chamfer's depth comes from its width: it has no end.
    let chamfer = entry == "sketch-edge" && fields.get("kind").and_then(Value::as_str) != Some("engrave");
    if let Some(start) = start {
        match start {
            Start::Stock => {
                // Without a job there is no stock: the model's top is where material begins
                // (FCam 0.59; up to 0.58 refused).
                let z = match stock_top {
                    Some(z) => z,
                    None => body_top(host, None)?,
                };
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
                        "„Start: angeklickt“: eine Fläche, Kante oder einen Punkt für die Oberkante anklicken",
                    ));
                }
            }
            Start::Value => {
                fields.remove("top_z");
                if number(fields, "top")?.is_none() {
                    return Err(refuse("top", "„Start: Z-Wert“: die Oberkante Z eingeben"));
                }
            }
        }
    }
    // The breakthrough is read here; the operation's record keeps it for the stock floor check.
    let breakthrough = number(fields, "breakthrough")?;
    fields.remove("breakthrough");
    if let Some(end) = end.filter(|_| !chamfer) {
        match end {
            End::Face => {
                fields.remove("bottom_z");
                fields.remove("depth");
                fields.insert("bottom_plane".into(), json!(true));
            }
            End::Below => {
                fields.remove("bottom_z");
                let depth = number(fields, "depth")?
                    .filter(|d| *d > 0.0)
                    .ok_or_else(|| refuse("depth", "„Boden: Tiefe unter Fläche / Skizzenebene“: eine Tiefe über 0 mm eingeben"))?;
                if entry == "model-face" {
                    // "Planen" measures `depth` below each face already (FCam up to 0.53).
                    return Ok(());
                }
                fields.remove("depth");
                fields.insert("plane_depth".into(), json!(depth));
            }
            End::Through => {
                fields.remove("depth");
                let extra = match breakthrough {
                    Some(b) if b >= 0.0 => b,
                    Some(_) => return Err(refuse("breakthrough", "der Durchbruch ist 0 mm oder mehr")),
                    None => THROUGH,
                };
                let body = text(fields, "body")?;
                let z = body_bottom(host, body.as_deref())?;
                fields.insert("bottom_z".into(), json!(z - extra));
                if entry == "hole-pattern" {
                    // A drill's full diameter, not its tip, goes the breakthrough below the part
                    // (FCam 0.60.1): the plan adds the drill's point.
                    fields.insert("through_point".into(), json!(true));
                }
            }
            End::Value => {
                fields.remove("depth");
                let z = end_z.ok_or_else(|| refuse("end_z", "„Boden: Z-Wert“: die Boden-Höhe Z eingeben"))?;
                // Under the start, said in the work Z both were given in (FCam 0.60.1); a start
                // on the operation's own plane is checked where the plan knows the plane.
                let top = match (number(fields, "top_z")?, number(fields, "top")?) {
                    (Some(model), _) => Some(model - zero_z),
                    (None, Some(work)) if !fields.contains_key("top_offset") => Some(work),
                    _ => None,
                };
                if let Some(top) = top
                    && z >= top - 1e-9
                {
                    return Err(refuse(
                        "end_z",
                        format!("der Boden Z {} liegt nicht unter dem Start Z {}: tiefer wählen", crate::job::mm(z), crate::job::mm(top)),
                    ));
                }
                fields.insert("bottom_z".into(), json!(z + zero_z));
            }
            End::Pick => {
                if number(fields, "bottom_z")?.is_none() {
                    return Err(refuse(
                        crate::selection::DEPTH_AT,
                        "„Boden: angeklickt“: im Feld „Boden bei“ eine Fläche, Kante oder einen Punkt anklicken",
                    ));
                }
                fields.remove("depth");
            }
            End::Depth => {
                fields.remove("bottom_z");
                if !number(fields, "depth")?.is_some_and(|d| d > 0.0) {
                    return Err(refuse("depth", "„Boden: Tiefe ab Start“: eine Tiefe über 0 mm eingeben"));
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

/// The breakthrough "durch das Teil" takes when none is given (mm).
pub(crate) const THROUGH: f64 = 0.5;

/// The lowest point of `body`, or of every body when none is named (model Z in the frame the
/// host turns to).
fn body_bottom(host: &mut dyn Host, body: Option<&str>) -> Result<f64, EntryError> {
    let reply = host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?;
    let rows = reply.get("bodies").and_then(Value::as_array).cloned().unwrap_or_default();
    let bottom = rows
        .iter()
        .filter(|b| body.is_none_or(|name| b.get("name").and_then(Value::as_str) == Some(name)))
        .filter_map(|b| b.get("bbox")?.get("min")?.get(2)?.as_f64())
        .fold(f64::INFINITY, f64::min);
    if bottom.is_finite() {
        Ok(bottom)
    } else {
        Err(refuse(
            "end",
            match body {
                Some(name) => format!("`{name}` hat keinen Kasten; für „durch das Teil“ einen Körper mit Ausdehnung wählen"),
                None => "die Konstruktion hat keinen Körper; „durch das Teil“ braucht einen".to_owned(),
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
    if PLANELESS.contains(&entry) {
        // Up to 0.58: from `top` (default 0, work Z) down `depth`.
        let top = params.get("top").and_then(Value::as_f64).unwrap_or(0.0);
        params.insert("start".into(), json!("value"));
        params.insert("top".into(), json!(top));
        params.insert("end".into(), json!("depth"));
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

/// The height choices of one operation as its fields give them, for the line that says them in
/// words ([`Words::line`]).
#[derive(Default)]
pub(crate) struct Words {
    pub(crate) start: String,
    pub(crate) offset: f64,
    /// "Start bei Z-Wert" (work Z).
    pub(crate) top: Option<f64>,
    pub(crate) end: String,
    pub(crate) depth: Option<f64>,
    /// "Boden: Z-Wert" (work Z).
    pub(crate) end_z: Option<f64>,
    pub(crate) breakthrough: Option<f64>,
    /// The setup's stock top in work Z, when known without the model.
    pub(crate) stock_top: Option<f64>,
    /// A chamfer: its depth comes from its width.
    pub(crate) chamfer: bool,
}

/// The dialog's line "Boden … · Start …" for an operation of `entry` with the dialog's `values`
/// (FCam 0.54, the end first since 0.59). `stock_top` is the setup's stock top in work Z when the
/// job alone gives it (the dialog hook does not read the model); a start or end the hook cannot
/// work out is named in words. None for other entries and without `start`.
pub(crate) fn summary(entry: &str, values: &Map<String, Value>, stock_top: Option<f64>) -> Option<String> {
    if !ENTRIES.contains(&entry) {
        return None;
    }
    Words {
        start: text(values, "start").ok()??,
        offset: number(values, "start_offset").ok().flatten().unwrap_or(0.0),
        top: number(values, "top").ok().flatten(),
        end: text(values, "end").ok()??,
        depth: number(values, "depth").ok().flatten(),
        end_z: number(values, "end_z").ok().flatten(),
        breakthrough: number(values, "breakthrough").ok().flatten(),
        stock_top,
        chamfer: entry == "sketch-edge" && values.get("kind").and_then(Value::as_str) != Some("engrave"),
    }
    .line()
}

impl Words {
    /// "Boden 5 mm unter Fläche / Skizzenebene · Start Z 12 (Rohteil-Oberkante)", or `None`
    /// without a known `start` and `end`. Readers that hold the fields already (the jobs panel's
    /// lite records) use it as the dialog does.
    pub(crate) fn line(&self) -> Option<String> {
        let start = start_of(&self.start).ok()?;
        let offset = self.offset;
        let shifted = |name: &str| if offset == 0.0 { name.to_owned() } else { format!("{name} {}", signed(offset)) };
        let (start_text, start_z) = match start {
            Start::Stock => match self.stock_top {
                Some(z) => (format!("Z {} ({})", crate::job::mm(z + offset), shifted("Rohteil-Oberkante")), Some(z + offset)),
                None => (shifted("Rohteil-Oberkante"), None),
            },
            Start::Body => (shifted("Körper-Oberkante"), None),
            Start::Face => (shifted("Fläche / Skizzenebene"), None),
            Start::Pick => ("angeklickte Höhe".to_owned(), None),
            Start::Value => match self.top {
                Some(z) => (format!("Z {}", crate::job::mm(z)), Some(z)),
                None => ("Z-Wert fehlt".to_owned(), None),
            },
        };
        let end_text = if self.chamfer {
            "aus der Fasenbreite".to_owned()
        } else {
            let depth = self.depth.filter(|d| *d > 0.0);
            match end_of(&self.end).ok()? {
                End::Face => "auf Fläche / Skizzenebene".to_owned(),
                End::Below => match depth {
                    Some(d) => format!("{} mm unter Fläche / Skizzenebene", crate::job::mm(d)),
                    None => "Tiefe fehlt".to_owned(),
                },
                End::Pick => "angeklickte Höhe".to_owned(),
                End::Through => format!("durch das Teil + {} mm", crate::job::mm(self.breakthrough.unwrap_or(THROUGH))),
                End::Value => match self.end_z {
                    Some(z) => format!("Z {}", crate::job::mm(z)),
                    None => "Z-Wert fehlt".to_owned(),
                },
                End::Depth => match (depth, start_z) {
                    (Some(d), Some(z)) => format!("Z {} ({} mm unter dem Start)", crate::job::mm(z - d), crate::job::mm(d)),
                    (Some(d), None) => format!("{} mm unter dem Start", crate::job::mm(d)),
                    (None, _) => "Tiefe fehlt".to_owned(),
                },
            }
        };
        Some(format!("Boden {end_text} · Start {start_text}"))
    }
}

/// An offset with its sign: "+0,5", "-1".
fn signed(v: f64) -> String {
    if v < 0.0 { crate::job::mm(v) } else { format!("+{}", crate::job::mm(v)) }
}

#[cfg(test)]
mod tests;
