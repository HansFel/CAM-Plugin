//! What the user selected in the model (`selection.get`), so an operation can take its geometry
//! from the selection instead of a typed name: the body of the selected faces, edges or
//! vertices, the sketch and the curves of selected sketch curves, and the selected hole
//! cylinders and planar faces for the entries that use them.
//!
//! A field the user filled in always wins; the selection only fills an empty one. What it fills
//! is written into the operation's fields before they are planned, so a job records the resolved
//! names and plans the same operation again without the selection.

use serde_json::{Map, Value, json};

use super::{EntryError, Host, refuse};

/// The app command that reads the selection, listed in the manifest's `runtime.commands`.
pub(crate) const SELECTION_GET: &str = "selection.get";

/// One selected item, as much of it as FCam uses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Item {
    Body {
        name: String,
    },
    /// A face of `body`: its persistent name when the app has one, and its surface.
    Face {
        body: String,
        name: Option<String>,
        surface: Surface,
    },
    /// An edge of `body`: its index in `model.edges` when the app gives it, and its name.
    Edge {
        body: String,
        index: Option<u64>,
        name: Option<String>,
    },
    /// A vertex of `body` at `point` (model mm).
    Vertex {
        body: String,
        point: Option<[f64; 3]>,
    },
    /// A curve `id` of the sketch named `sketch`.
    SketchCurve {
        sketch: String,
        id: String,
    },
    /// A point of a sketch at `position` (model mm), when the app gives it.
    SketchPoint {
        position: Option<[f64; 3]>,
    },
    /// Profile `index` (closed region, numbered as `sketch.inspect` lists them) of the sketch
    /// named `sketch`.
    Profile {
        sketch: String,
        index: Option<u64>,
    },
    /// Anything else (a plane, a feature, a constraint, ...): FCam has no use for it.
    Other,
}

/// A selected face's surface.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Surface {
    Plane { point: [f64; 3], normal: [f64; 3] },
    Cylinder { origin: [f64; 3], axis: [f64; 3], radius: f64 },
    Other,
}

/// The current selection; empty when nothing is selected.
pub(crate) fn picked(host: &mut dyn Host) -> Result<Vec<Item>, EntryError> {
    let reply = host.run(SELECTION_GET, json!({}))?;
    let items = reply.get("items").and_then(Value::as_array).ok_or_else(|| EntryError::host(SELECTION_GET, "the reply has no `items` list"))?;
    Ok(items.iter().map(item).collect())
}

fn item(v: &Value) -> Item {
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let body = text("body");
    match v.get("kind").or_else(|| v.get("type")).and_then(Value::as_str) {
        Some("body") => text("name").map_or(Item::Other, |name| Item::Body { name }),
        Some("face") => body.map_or(Item::Other, |body| Item::Face { body, name: text("name"), surface: surface(v.get("surface")) }),
        Some("edge") => body.map_or(Item::Other, |body| Item::Edge { body, index: v.get("index").and_then(Value::as_u64), name: text("name") }),
        Some("vertex") => body.map_or(Item::Other, |body| Item::Vertex { body, point: point(v.get("position").or_else(|| v.get("point"))) }),
        Some("sketch_curve") => match (sketch_name(v), text("id")) {
            (Some(sketch), Some(id)) => Item::SketchCurve { sketch, id },
            _ => Item::Other,
        },
        Some("sketch_point" | "sketch_midpoint") => Item::SketchPoint { position: point(v.get("position")) },
        Some("profile") => sketch_name(v).map_or(Item::Other, |sketch| Item::Profile { sketch, index: v.get("index").and_then(Value::as_u64) }),
        _ => Item::Other,
    }
}

/// A sketch as `sketch.inspect` takes it: its name, else its id.
fn sketch_name(v: &Value) -> Option<String> {
    match (v.get("sketch_name").and_then(Value::as_str), v.get("sketch")) {
        (Some(name), _) if !name.is_empty() => Some(name.to_owned()),
        (_, Some(Value::Number(id))) => Some(id.to_string()),
        (_, Some(Value::String(id))) if !id.is_empty() => Some(id.clone()),
        _ => None,
    }
}

fn point(v: Option<&Value>) -> Option<[f64; 3]> {
    let a = v?.as_array()?;
    let n = |i: usize| a.get(i).and_then(Value::as_f64).filter(|x| x.is_finite());
    Some([n(0)?, n(1)?, n(2)?])
}

fn surface(v: Option<&Value>) -> Surface {
    let Some(v) = v else { return Surface::Other };
    match v.get("type").and_then(Value::as_str) {
        Some("plane") => match (point(v.get("point").or_else(|| v.get("origin"))), point(v.get("normal"))) {
            (Some(point), Some(normal)) => Surface::Plane { point, normal },
            _ => Surface::Other,
        },
        Some("cylinder") => match (point(v.get("origin")), point(v.get("axis")), v.get("radius").and_then(Value::as_f64)) {
            (Some(origin), Some(axis), Some(radius)) if radius.is_finite() && radius > 0.0 => Surface::Cylinder { origin, axis, radius },
            _ => Surface::Other,
        },
        _ => Surface::Other,
    }
}

/// The one body the selection is about, or `None` when it names no body. Items of two different
/// bodies are refused: an operation machines one body.
pub(crate) fn body(items: &[Item]) -> Result<Option<String>, EntryError> {
    let mut found: Option<&str> = None;
    for it in items {
        let name = match it {
            Item::Body { name } => name,
            Item::Face { body, .. } | Item::Edge { body, .. } | Item::Vertex { body, .. } => body,
            _ => continue,
        };
        match found {
            Some(f) if f != name => return Err(refuse("body", format!("die Auswahl hat Teile von zwei Körpern ({f} und {name}); wähle nur einen"))),
            _ => found = Some(name),
        }
    }
    Ok(found.map(str::to_owned))
}

/// The one sketch the selected curves and profiles are in, or `None`. Two sketches are refused.
pub(crate) fn sketch(items: &[Item]) -> Result<Option<String>, EntryError> {
    let mut found: Option<&str> = None;
    for it in items {
        let name = match it {
            Item::SketchCurve { sketch, .. } | Item::Profile { sketch, .. } => sketch,
            _ => continue,
        };
        match found {
            Some(f) if f != name => {
                return Err(refuse("sketch", format!("die Auswahl hat Kurven aus zwei Skizzen ({f} und {name}); wähle nur eine")));
            }
            _ => found = Some(name),
        }
    }
    Ok(found.map(str::to_owned))
}

/// The selected sketch curves' ids, in the order they were selected, without repeats.
pub(crate) fn curves(items: &[Item]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for it in items {
        if let Item::SketchCurve { id, .. } = it
            && !ids.contains(id)
        {
            ids.push(id.clone());
        }
    }
    ids
}

/// The selected profiles' numbers, in the order they were selected, without repeats.
pub(crate) fn profiles(items: &[Item]) -> Vec<u64> {
    let mut found: Vec<u64> = Vec::new();
    for it in items {
        if let Item::Profile { index: Some(i), .. } = it
            && !found.contains(i)
        {
            found.push(*i);
        }
    }
    found
}

/// The selected model edges' indices, in the order they were selected, without repeats.
pub(crate) fn edge_indices(items: &[Item]) -> Vec<u64> {
    let mut found: Vec<u64> = Vec::new();
    for it in items {
        if let Item::Edge { index: Some(i), .. } = it
            && !found.contains(i)
        {
            found.push(*i);
        }
    }
    found
}

/// The name of the one selected planar face, or `None` when no planar face is selected. Two
/// planar faces, or one the app gives no name, are refused: pick its edges instead.
pub(crate) fn plane_face(items: &[Item]) -> Result<Option<String>, EntryError> {
    let faces: Vec<&Option<String>> = items
        .iter()
        .filter_map(|it| match it {
            Item::Face { name, surface: Surface::Plane { .. }, .. } => Some(name),
            _ => None,
        })
        .collect();
    match faces.as_slice() {
        [] => Ok(None),
        [Some(name)] if !name.is_empty() => Ok(Some(name.clone())),
        [_] => Err(refuse("face", "die ausgewählte Fläche hat keinen Namen; wähle ihre Kanten")),
        _ => Err(refuse("face", format!("{} Flächen ausgewählt; wähle eine Fläche oder ihre Kanten", faces.len()))),
    }
}

/// The selected point for a work zero: a model vertex or a sketch point. More than one is refused.
pub(crate) fn zero_point(items: &[Item]) -> Result<Option<[f64; 3]>, EntryError> {
    let points: Vec<[f64; 3]> = items
        .iter()
        .filter_map(|it| match it {
            Item::Vertex { point, .. } => *point,
            Item::SketchPoint { position } => *position,
            _ => None,
        })
        .collect();
    match points.as_slice() {
        [] => Ok(None),
        [p] => Ok(Some(*p)),
        _ => Err(refuse("zero_from_selection", format!("{} Punkte ausgewählt; für den Nullpunkt genau einen Eckpunkt wählen", points.len()))),
    }
}

/// The selected hole cylinders: origin on the axis, unit-free axis direction, radius (mm).
pub(crate) fn cylinders(items: &[Item]) -> Vec<([f64; 3], [f64; 3], f64)> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::Face { surface: Surface::Cylinder { origin, axis, radius }, .. } => Some((*origin, *axis, *radius)),
            _ => None,
        })
        .collect()
}

/// The selected holes' positions as the `at` field takes them: model XY of each selected
/// cylinder's axis, `"x, y; x, y"`, without repeats (two walls of one hole). `None` when no
/// cylinder is selected; a cylinder whose axis is not parallel to Z is refused.
pub(crate) fn positions(items: &[Item]) -> Result<Option<String>, EntryError> {
    let mut found: Vec<[f64; 2]> = Vec::new();
    for (origin, axis, _) in cylinders(items) {
        let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        if !(len > 0.0 && (axis[2] / len).abs() > 0.999_999) {
            return Err(refuse(
                "at",
                format!("die ausgewählte Bohrung bei X{} Y{} steht nicht senkrecht (Achse nicht parallel zu Z)", num(origin[0]), num(origin[1])),
            ));
        }
        let xy = [origin[0], origin[1]];
        if !found.iter().any(|p| (p[0] - xy[0]).hypot(p[1] - xy[1]) < 1e-6) {
            found.push(xy);
        }
    }
    Ok((!found.is_empty()).then(|| found.iter().map(|p| format!("{}, {}", num(p[0]), num(p[1]))).collect::<Vec<_>>().join("; ")))
}

/// A coordinate as text: at most 4 decimals, no trailing zeros, no `-0`.
fn num(x: f64) -> String {
    let r = (x * 1e4).round() / 1e4;
    let r = if r == 0.0 { 0.0 } else { r };
    let t = format!("{r:.4}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Whether `fields` lacks `key` or holds an empty value there.
fn empty(fields: &Map<String, Value>, key: &str) -> bool {
    match fields.get(key) {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        _ => false,
    }
}

/// The entries that read a body, and those that read a sketch (and which take curve ids).
const BODY_ENTRIES: &[&str] = &["model-holes", "model-bore", "model-face"];
const SKETCH_ENTRIES: &[&str] = &["sketch", "sketch-slot", "sketch-edge"];
const CURVE_ENTRIES: &[&str] = &["sketch-slot", "sketch-edge"];
const PROFILE_ENTRIES: &[&str] = &["sketch", "sketch-edge"];
/// The sketch entries that also machine model edges or a model face (`edges`, `face`) when no
/// sketch is given.
const MODEL_EDGE_ENTRIES: &[&str] = &["sketch"];
/// The entries that take hole positions (`at`).
const AT_ENTRIES: &[&str] = &["model-holes", "model-bore"];

/// Fills `entry`'s empty geometry fields from the selection: `body` for the model entries,
/// `sketch` (and `curves` or `profiles`) for the sketch entries. Reads the selection only when such a field is
/// empty, and says which field it could not fill.
pub(crate) fn fill(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>) -> Result<(), EntryError> {
    let model_edges = MODEL_EDGE_ENTRIES.contains(&entry);
    let typed_edges = model_edges && !(empty(fields, "edges") && empty(fields, "face"));
    let wants_body = (BODY_ENTRIES.contains(&entry) || typed_edges) && empty(fields, "body");
    let wants_at = AT_ENTRIES.contains(&entry) && empty(fields, "at");
    // Typed edges or a typed face stand for the sketch.
    let wants_sketch = SKETCH_ENTRIES.contains(&entry) && empty(fields, "sketch") && !typed_edges;
    if !wants_body && !wants_sketch && !wants_at {
        return Ok(());
    }
    // Hole positions are optional: a selection the host cannot give leaves them empty (every hole).
    let items = match picked(host) {
        Ok(items) => items,
        Err(_) if !wants_body && !wants_sketch => return Ok(()),
        Err(e) => return Err(e),
    };
    if wants_body {
        let name = body(&items)?
            .ok_or_else(|| refuse("body", "Körper eintragen (z. B. Body1) oder vorher eine Fläche, Kante oder den Körper im Modell auswählen"))?;
        fields.insert("body".into(), Value::String(name));
    }
    if wants_at && let Some(at) = positions(&items)? {
        fields.insert("at".into(), Value::String(at));
    }
    if wants_sketch && model_edges && sketch(&items)?.is_none() {
        return fill_model_edges(&items, fields);
    }
    if wants_sketch {
        let name =
            sketch(&items)?.ok_or_else(|| refuse("sketch", "Skizze eintragen oder vorher Kurven oder ein Profil der Skizze im Modell auswählen"))?;
        fields.insert("sketch".into(), Value::String(name));
        let ids = curves(&items);
        if CURVE_ENTRIES.contains(&entry) && empty(fields, "curves") && !ids.is_empty() {
            fields.insert("curves".into(), Value::String(ids.join(", ")));
        }
        let numbers = profiles(&items);
        if PROFILE_ENTRIES.contains(&entry) && empty(fields, "profiles") && !numbers.is_empty() {
            let numbers: Vec<String> = numbers.iter().map(u64::to_string).collect();
            fields.insert("profiles".into(), Value::String(numbers.join(", ")));
        }
    }
    Ok(())
}

/// For an entry that machines a sketch or model edges, with nothing typed and no sketch curve
/// selected: the selected edges of one body fill `body` and `edges`, else one selected planar
/// face fills `body` and `face`.
fn fill_model_edges(items: &[Item], fields: &mut Map<String, Value>) -> Result<(), EntryError> {
    let edges = edge_indices(items);
    let face = plane_face(items)?;
    let Some(body) = body(items)?.filter(|_| !edges.is_empty() || face.is_some()) else {
        return Err(refuse("sketch", "Skizze eintragen oder vorher Skizzenkurven, Modellkanten oder eine ebene Fläche auswählen"));
    };
    if !edges.is_empty() && face.is_some() {
        return Err(refuse("edges", "Kanten und eine Fläche ausgewählt; wähle nur die Kanten oder nur die Fläche"));
    }
    fields.insert("body".into(), Value::String(body));
    match face {
        Some(face) => fields.insert("face".into(), Value::String(face)),
        None => fields.insert("edges".into(), Value::String(edges.iter().map(u64::to_string).collect::<Vec<_>>().join(", "))),
    };
    Ok(())
}

#[cfg(test)]
mod tests;
