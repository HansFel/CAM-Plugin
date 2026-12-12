//! What the user selected in the model (`selection.get`), so an operation can take its geometry
//! from the selection instead of a typed name: the body of the selected faces, edges or
//! vertices, the sketch and the curves of selected sketch curves, and the selected hole
//! cylinders and planar faces for the entries that use them.
//!
//! On SolidCraft 0.44 and later the dialog has a selection field, [`PICKS`]: the user picks in
//! the viewport and the entry gets the app's references (`select.set`'s form). They stand for the
//! selection: a face's name and surface come from `model.faces`, a sketch's name from
//! `sketch.inspect`, and the same rules fill the same fields.
//!
//! A field the user filled in always wins; the selection only fills an empty one. What it fills
//! is written into the operation's fields before they are planned, so a job records the resolved
//! names and plans the same operation again without the selection.

use serde_json::{Map, Value, json};

use super::{EntryError, Host, refuse};

/// The app command that reads the selection, listed in the manifest's `runtime.commands`.
pub(crate) const SELECTION_GET: &str = "selection.get";

/// The operation entries' selection field: what was picked in the viewport, in pick order.
pub(crate) const PICKS: &str = "geometry";
/// The second selection field of the entries that cut to a depth: the one face, edge or point
/// whose height is the cut's bottom ([`depth_pick`]).
pub(crate) const DEPTH_AT: &str = "depth_at";
/// The selection field where the cut's top is picked on the model (the `sketch` entry).
pub(crate) const TOP_AT: &str = "top_at";
/// The selection field where an open contour's cut begins ([`start_pick`], [`crate::open_start`]).
pub(crate) const START_AT: &str = "start_at";
/// Most picks one operation takes.
const MAX_PICKS: usize = 2_000;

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
    /// An edge of `body`: its index in `model.edges` when the app gives it, its name, and where it
    /// was clicked (model mm) when a selection field gives that.
    Edge {
        body: String,
        index: Option<u64>,
        name: Option<String>,
        clicked: Option<[f64; 3]>,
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
        Some("edge") => body.map_or(Item::Other, |body| Item::Edge {
            body,
            index: v.get("index").and_then(Value::as_u64),
            name: text("name"),
            clicked: point(v.get("point")),
        }),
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

/// The picks of the selection field, as the items [`picked`] reads: `None` when the field is
/// absent or empty. Removes the field, so the entry never sees it. For a drilling entry
/// ([`POINT_ENTRIES`]) and the setup's work zero a picked sketch circle is its centre, as a sketch
/// point.
fn given(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>) -> Result<Option<Vec<Item>>, EntryError> {
    given_at(host, entry, fields, PICKS)
}

/// As [`given`], for the selection field `key`.
fn given_at(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>, key: &str) -> Result<Option<Vec<Item>>, EntryError> {
    let refs = match fields.remove(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(refs)) => refs,
        Some(_) => return Err(refuse(key, "die Auswahl ist eine Liste von Modellteilen")),
    };
    if refs.is_empty() {
        return Ok(None);
    }
    if refs.len() > MAX_PICKS {
        return Err(refuse(key, format!("{} Teile ausgewählt; höchstens {MAX_PICKS}", refs.len())));
    }
    let mut faces: Vec<(String, Vec<Value>)> = Vec::new();
    let mut sketches: Vec<(u64, Value)> = Vec::new();
    let mut items = Vec::with_capacity(refs.len());
    for r in &refs {
        let kind = r.get("type").and_then(Value::as_str).unwrap_or_default();
        let mut v = r.clone();
        match kind {
            "body" | "edge" => {}
            "face" => {
                let (Some(body), Some(index)) = (r.get("body").and_then(Value::as_str), r.get("index").and_then(Value::as_u64)) else {
                    return Err(refuse(key, "eine ausgewählte Fläche nennt weder Körper noch Nummer; neu auswählen"));
                };
                if !faces.iter().any(|(b, _)| b == body) {
                    let reply = host.run("model.faces", json!({"body": body}))?;
                    let rows = reply
                        .get("faces")
                        .and_then(Value::as_array)
                        .cloned()
                        .ok_or_else(|| EntryError::host("model.faces", "the reply has no `faces` list"))?;
                    faces.push((body.to_owned(), rows));
                }
                let row = faces
                    .iter()
                    .find(|(b, _)| b == body)
                    .and_then(|(_, rows)| rows.iter().find(|f| f.get("index").and_then(Value::as_u64) == Some(index)))
                    .ok_or_else(|| refuse(key, format!("{body} hat keine Fläche {index} mehr; neu auswählen")))?;
                v["name"] = row.get("name").cloned().unwrap_or(Value::Null);
                v["surface"] = face_surface(row);
            }
            "profile" | "sketch_curve" | "external_sketch_curve" | "sketch_point" | "external_sketch_point" => {
                let id =
                    r.get("sketch").and_then(Value::as_u64).ok_or_else(|| refuse(key, "eine Auswahl aus einer Skizze nennt ihre Skizze nicht"))?;
                if !sketches.iter().any(|(s, _)| *s == id) {
                    let reply = host.run("sketch.inspect", json!({"sketch": id}))?;
                    sketches.push((id, reply));
                }
                let reply = sketches.iter().find(|(s, _)| *s == id).map(|(_, r)| r).unwrap_or(&Value::Null);
                let name = reply.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map_or_else(|| id.to_string(), str::to_owned);
                v["sketch_name"] = Value::String(name);
                let curve = kind.ends_with("sketch_curve");
                let point_id = match kind {
                    "sketch_point" | "external_sketch_point" => r.get("id").and_then(Value::as_str),
                    // A drilling entry takes a circle as the hole at its centre.
                    _ if curve && (POINT_ENTRIES.contains(&entry) || entry == ZERO_ENTRY) => {
                        let cid = r.get("id").and_then(Value::as_str).unwrap_or_default();
                        let row = reply
                            .get("curves")
                            .and_then(Value::as_array)
                            .and_then(|cs| cs.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(cid)));
                        match row {
                            Some(c) if c.get("type").and_then(Value::as_str) == Some("circle") => c.get("center").and_then(Value::as_str),
                            _ => return Err(refuse(key, format!("`{cid}` ist kein Kreis; Kreise oder Skizzenpunkte wählen"))),
                        }
                    }
                    _ => None,
                };
                if let Some(pid) = point_id {
                    let world = reply
                        .get("points")
                        .and_then(Value::as_array)
                        .and_then(|ps| ps.iter().find(|p| p.get("id").and_then(Value::as_str) == Some(pid)))
                        .and_then(|p| p.get("world"))
                        .ok_or_else(|| refuse(key, format!("die Skizze hat keinen Punkt `{pid}`; neu auswählen")))?;
                    v = json!({"type": "sketch_point", "position": world});
                } else if kind == "external_sketch_curve" {
                    v["type"] = Value::String("sketch_curve".into());
                }
            }
            other => return Err(refuse(key, format!("FCam verwendet hier keine Auswahl vom Typ `{other}`"))),
        }
        items.push(item(&v));
    }
    Ok(Some(items))
}

/// A `model.faces` row's surface, as `selection.get` gives it.
fn face_surface(row: &Value) -> Value {
    match (row.get("plane_normal").filter(|n| !n.is_null()), row.get("cylinder").filter(|c| !c.is_null())) {
        (Some(normal), _) => {
            json!({"type": "plane", "point": row.get("point").filter(|p| !p.is_null()).or_else(|| row.get("centroid")), "normal": normal})
        }
        (None, Some(c)) => json!({"type": "cylinder", "origin": c.get("origin"), "axis": c.get("axis"), "radius": c.get("radius")}),
        (None, None) => Value::Null,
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

/// The names of the selected planar faces, in pick order without repeats: each one is machined
/// as its own outline (several pocket floors give several pockets). A face the app gives no name
/// is refused: pick its edges instead.
pub(crate) fn plane_faces(items: &[Item]) -> Result<Vec<String>, EntryError> {
    let mut names: Vec<String> = Vec::new();
    for it in items {
        if let Item::Face { name, surface: Surface::Plane { .. }, .. } = it {
            let name = name
                .as_deref()
                .filter(|n| !n.is_empty())
                .ok_or_else(|| refuse("face", "eine ausgewählte Fläche hat keinen Namen; wähle ihre Kanten"))?;
            if !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
    }
    Ok(names)
}

/// The setup's work zero from its selection field ([`PICKS`]), axis by axis, as SolidCraftCAM
/// lets each axis come from its own pick: a planar face square to X, Y or Z gives that axis, a
/// straight model edge along an axis gives the two other axes (its line), a sketch point or a
/// circle's centre gives all three. In the fields of one axis ([`ZERO_AXIS_PICKS`]) an edge gives
/// the end it was clicked near, so a corner of the model sets the axis (FCam 0.53). An axis
/// nothing picked gives stays `None` (the typed value). An axis given twice, a slanted face or
/// edge, a curved edge and anything else are refused.
pub(crate) fn zero_pick(host: &mut dyn Host, fields: &mut Map<String, Value>) -> Result<[Option<f64>; 3], EntryError> {
    let mut axes = [None; 3];
    let mut edges: Vec<(String, Vec<Value>)> = Vec::new();
    if let Some(items) = given(host, ZERO_ENTRY, fields)? {
        for it in &items {
            for (a, v) in coordinates(host, it, PICKS, &mut edges)? {
                put(&mut axes, a, v, PICKS)?;
            }
        }
    }
    // One field per axis: whatever is picked there gives only that axis.
    for (axis, key) in ZERO_AXIS_PICKS.into_iter().enumerate() {
        let Some(items) = given_at(host, ZERO_ENTRY, fields, key)? else { continue };
        let name = ["X", "Y", "Z"][axis];
        let [it] = items.as_slice() else {
            return Err(refuse(key, format!("für {name} genau eine Fläche, Kante, Bohrung oder einen Punkt wählen")));
        };
        // An open edge gives the end it was clicked near, a corner; across the axis that is the
        // edge's own coordinate anyway.
        if let Some(end) = edge_end(host, it, key, &mut edges)? {
            put(&mut axes, axis, end[axis], key)?;
            continue;
        }
        let v = coordinates(host, it, key, &mut edges)?.into_iter().find(|(a, _)| *a == axis).map(|(_, v)| v).ok_or_else(|| {
            refuse(
                key,
                format!(
                    "die Auswahl gibt kein {name}: eine Fläche quer zu {name}, eine Kante nahe der Ecke, einen Punkt, einen Kreis oder eine Bohrung wählen"
                ),
            )
        })?;
        put(&mut axes, axis, v, key)?;
    }
    Ok(axes)
}

/// The selection fields of `setup` that each give one axis of the work zero (X, Y, Z).
pub(crate) const ZERO_AXIS_PICKS: [&str; 3] = ["zero_pick_x", "zero_pick_y", "zero_pick_z"];

/// Sets axis `a` of the zero to `v`. Two edges of one corner both give the coordinate they share:
/// the same number twice is the corner, two different ones are a contradiction, refused on `key`.
fn put(axes: &mut [Option<f64>; 3], a: usize, v: f64, key: &str) -> Result<(), EntryError> {
    let slot = axes.get_mut(a).ok_or_else(|| refuse(key, "unbekannte Achse"))?;
    if let Some(was) = *slot
        && (was - v).abs() > SAME_COORDINATE
    {
        let name = ["X", "Y", "Z"].get(a).copied().unwrap_or("?");
        return Err(refuse(
            key,
            format!("{name} ist durch zwei Auswahlen verschieden festgelegt ({was:.3} und {v:.3}); für jede Achse nur eine wählen"),
        ));
    }
    *slot = Some(v);
    Ok(())
}

/// The model coordinates (axis, value) one pick fixes for the work zero: a point or a circle all
/// three, a straight edge the two across it, a bore or boss the two across its axis, a planar face
/// the one along its normal. Refused on `key`.
fn coordinates(host: &mut dyn Host, it: &Item, key: &str, edges: &mut Vec<(String, Vec<Value>)>) -> Result<Vec<(usize, f64)>, EntryError> {
    Ok(match it {
        Item::SketchPoint { position: Some(p) } => p.iter().copied().enumerate().collect(),
        Item::Face { surface: Surface::Plane { point, normal }, .. } => {
            let a = axis_of(*normal)
                .ok_or_else(|| refuse(key, "die gewählte Fläche steht schräg; für den Nullpunkt Flächen quer zu X, Y oder Z wählen"))?;
            vec![(a, point.get(a).copied().unwrap_or_default())]
        }
        // A bore or a boss: its axis gives the two coordinates across it.
        Item::Face { surface: Surface::Cylinder { origin, axis, .. }, .. } => {
            let a = axis_of(*axis).ok_or_else(|| {
                refuse(key, "die gewählte Rundung steht schräg; für den Nullpunkt Bohrungen oder Zapfen entlang X, Y oder Z wählen")
            })?;
            origin.iter().copied().enumerate().filter(|(i, _)| *i != a).collect()
        }
        Item::Edge { body, index: Some(index), .. } => {
            let row = edge_row(host, body, *index, key, edges)?;
            const NOT_STRAIGHT: &str =
                "die gewählte Kante ist weder gerade noch ein ganzer Kreis; für den Nullpunkt gerade Kanten oder Kreiskanten wählen";
            let (Some(start), Some(end)) = (point(row.get("start")), point(row.get("end"))) else {
                return Err(refuse(key, NOT_STRAIGHT));
            };
            let along = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
            let chord = (along[0] * along[0] + along[1] * along[1] + along[2] * along[2]).sqrt();
            let length = row.get("length").and_then(Value::as_f64).unwrap_or(chord);
            if chord <= 1e-6 {
                // A closed edge: a whole circle has its middle point straight across from its
                // start, so its centre is halfway between them.
                let centre = point(row.get("mid")).and_then(|mid| circle_centre(start, mid, length)).ok_or_else(|| refuse(key, NOT_STRAIGHT))?;
                centre.into_iter().enumerate().collect()
            } else {
                if !((length - chord).abs() <= 1e-6 * length.max(1.0)) {
                    return Err(refuse(key, NOT_STRAIGHT));
                }
                let a = axis_of(along)
                    .ok_or_else(|| refuse(key, "die gewählte Kante liegt schräg; für den Nullpunkt Kanten entlang X, Y oder Z wählen"))?;
                start.iter().copied().enumerate().filter(|(i, _)| *i != a).collect()
            }
        }
        _ => return Err(refuse(key, "für den Nullpunkt ebene Flächen, Kanten, Bohrungen, Skizzenpunkte oder Kreise wählen")),
    })
}

/// The `model.edges` row of edge `index` of `body`, the body's edges read once per call into
/// `edges`. Refused on `key` when the edge is gone.
fn edge_row(host: &mut dyn Host, body: &str, index: u64, key: &str, edges: &mut Vec<(String, Vec<Value>)>) -> Result<Value, EntryError> {
    if !edges.iter().any(|(b, _)| b == body) {
        let reply = host.run("model.edges", json!({"body": body}))?;
        let rows =
            reply.get("edges").and_then(Value::as_array).cloned().ok_or_else(|| EntryError::host("model.edges", "the reply has no `edges` list"))?;
        edges.push((body.to_owned(), rows));
    }
    edges
        .iter()
        .find(|(b, _)| b == body)
        .and_then(|(_, rows)| rows.iter().find(|e| e.get("index").and_then(Value::as_u64) == Some(index)))
        .cloned()
        .ok_or_else(|| refuse(key, format!("{body} hat keine Kante {index} mehr; neu auswählen")))
}

/// The end of a picked open edge nearest where it was clicked: a corner of the model, which
/// SolidCraft does not let a plugin's field pick by itself. `None` for an edge clicked without a
/// point, and for a closed edge (a circle gives its centre, see [`coordinates`]).
fn edge_end(host: &mut dyn Host, it: &Item, key: &str, edges: &mut Vec<(String, Vec<Value>)>) -> Result<Option<[f64; 3]>, EntryError> {
    let Item::Edge { body, index: Some(index), clicked: Some(click), .. } = it else { return Ok(None) };
    let row = edge_row(host, body, *index, key, edges)?;
    let (Some(start), Some(end)) = (point(row.get("start")), point(row.get("end"))) else { return Ok(None) };
    if (0..3).all(|i| (end[i] - start[i]).abs() <= SAME_ENDS) {
        return Ok(None);
    }
    let gap = |p: [f64; 3]| (0..3).map(|i| (p[i] - click[i]).powi(2)).sum::<f64>();
    Ok(Some(if gap(start) <= gap(end) { start } else { end }))
}

/// An edge whose ends are this close (mm) is closed.
const SAME_ENDS: f64 = 1e-6;

/// Two picks give the same coordinate when they are this close (mm).
const SAME_COORDINATE: f64 = 1e-6;

/// The centre of a whole circle from its start and its middle point (half way round): halfway
/// between them. `model.edges` gives a closed edge's length as its polyline (a Ø10 circle:
/// 31.365 for π·10 = 31.416), so the length only has to fit the two points as a diameter within
/// 1 %: a closed edge that is no circle is refused.
fn circle_centre(start: [f64; 3], mid: [f64; 3], length: f64) -> Option<[f64; 3]> {
    let across = ((mid[0] - start[0]).powi(2) + (mid[1] - start[1]).powi(2) + (mid[2] - start[2]).powi(2)).sqrt();
    let round = std::f64::consts::PI * across;
    (across > 1e-6 && length <= round * (1.0 + 1e-6) && length >= round * 0.99).then(|| std::array::from_fn(|i| (start[i] + mid[i]) / 2.0))
}

/// The selection field of `setup` that sets the orientation by a face.
pub(crate) const ORIENTATION_FACE: &str = "orientation_face";

/// The orientation the face picked in [`ORIENTATION_FACE`] gives: the tool comes from the side
/// the face looks to (its outward normal), so that face is machined from above. `None` when
/// nothing is picked there.
pub(crate) fn orientation_pick(host: &mut dyn Host, fields: &mut Map<String, Value>) -> Result<Option<crate::turn::Orientation>, EntryError> {
    let Some(items) = given_at(host, ZERO_ENTRY, fields, ORIENTATION_FACE)? else { return Ok(None) };
    let [Item::Face { surface, .. }] = items.as_slice() else {
        return Err(refuse(ORIENTATION_FACE, "für die Lage genau eine ebene Fläche wählen"));
    };
    let Surface::Plane { normal, .. } = surface else {
        return Err(refuse(ORIENTATION_FACE, "die gewählte Fläche ist nicht eben; für die Lage eine ebene Fläche wählen"));
    };
    crate::turn::Orientation::from_normal(*normal).map(Some).ok_or_else(|| {
        refuse(
            ORIENTATION_FACE,
            "die gewählte Fläche steht schräg; die Maschine fräst nur Flächen quer zu X, Y oder Z des Modells (für schräge Flächen braucht es eine 4./5. Achse)",
        )
    })
}

/// The selection field of `setup` that sets the direction of the setup's X by an edge.
pub(crate) const X_AXIS_PICK: &str = "x_axis_pick";

/// The model direction the edge picked in [`X_AXIS_PICK`] gives setup +X: along the edge, towards
/// the end it was clicked near (FCam 0.53). `None` when nothing is picked there. The edge must be
/// straight and run along an axis of the model: the setup turns the part by quarter turns only.
pub(crate) fn x_axis_pick(host: &mut dyn Host, fields: &mut Map<String, Value>) -> Result<Option<crate::turn::Orientation>, EntryError> {
    let Some(items) = given_at(host, ZERO_ENTRY, fields, X_AXIS_PICK)? else { return Ok(None) };
    let [Item::Edge { body, index: Some(index), clicked, .. }] = items.as_slice() else {
        return Err(refuse(X_AXIS_PICK, "für die X-Richtung genau eine gerade Kante des Modells anklicken"));
    };
    let Some(click) = clicked else {
        return Err(refuse(X_AXIS_PICK, "die gewählte Kante nennt keinen Punkt; die Kante nahe dem Ende anklicken, zu dem X zeigen soll"));
    };
    let row = edge_row(host, body, *index, X_AXIS_PICK, &mut Vec::new())?;
    const NOT_STRAIGHT: &str = "die gewählte Kante ist nicht gerade; für die X-Richtung eine gerade Kante wählen";
    let (Some(start), Some(end)) = (point(row.get("start")), point(row.get("end"))) else { return Err(refuse(X_AXIS_PICK, NOT_STRAIGHT)) };
    let along = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let chord = (along[0] * along[0] + along[1] * along[1] + along[2] * along[2]).sqrt();
    let length = row.get("length").and_then(Value::as_f64).unwrap_or(chord);
    if !(chord > 1e-9 && (length - chord).abs() <= 1e-6 * length.max(1.0)) {
        return Err(refuse(X_AXIS_PICK, NOT_STRAIGHT));
    }
    let axis = axis_of(along).ok_or_else(|| {
        refuse(
            X_AXIS_PICK,
            "die gewählte Kante liegt schräg; die Aufspannung dreht das Teil nur in Vierteldrehungen, also eine Kante entlang X, Y oder Z wählen",
        )
    })?;
    // Towards the end clicked near: from start to end when the click is nearer the end.
    let gap = |p: [f64; 3]| (0..3).map(|i| (p[i] - click[i]).powi(2)).sum::<f64>();
    let sign = if gap(end) <= gap(start) { along[axis] } else { -along[axis] };
    Ok(Some(crate::turn::Orientation::along(axis, sign)))
}

/// The bottom of the cut from the entry's second selection field ([`DEPTH_AT`]); see
/// [`height_pick`].
pub(crate) fn depth_pick(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>) -> Result<Option<f64>, EntryError> {
    height_pick(host, entry, fields, DEPTH_AT, "die Tiefe")
}

/// The top of the cut, where it starts, from the selection field [`TOP_AT`]; see [`height_pick`].
pub(crate) fn top_pick(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>) -> Result<Option<f64>, EntryError> {
    height_pick(host, entry, fields, TOP_AT, "die Oberkante")
}

/// A height picked in the selection field `key`: the model Z (in the setup's turned frame, as
/// every reply) of the one picked horizontal planar face, straight horizontal model edge, vertex
/// or sketch point, or of a horizontal arc or circle edge (FCam 0.59: the rim of a hole or a
/// boss). `None` when nothing is picked there. More than one pick, a slanted face or edge, a
/// curved edge not lying flat and anything else are refused on `key`; `what` names the height
/// there.
fn height_pick(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>, key: &str, what: &str) -> Result<Option<f64>, EntryError> {
    // The click point of an edge is in the raw pick only.
    let clicked = fields.get(key).and_then(Value::as_array).and_then(|a| a.first()).and_then(|r| point(r.get("point")));
    let Some(items) = given_at(host, entry, fields, key)? else { return Ok(None) };
    let [it] = items.as_slice() else {
        return Err(refuse(key, format!("für {what} genau eine Fläche, Kante oder einen Punkt wählen")));
    };
    let z = match it {
        Item::SketchPoint { position: Some(p) } | Item::Vertex { point: Some(p), .. } => p[2],
        Item::Face { surface: Surface::Plane { point, normal }, .. } => {
            if axis_of(*normal) != Some(2) {
                return Err(refuse(key, format!("die gewählte Fläche steht nicht waagrecht; für {what} eine Fläche quer zur Werkzeugachse wählen")));
            }
            point[2]
        }
        Item::Edge { body, index: Some(index), .. } => {
            let reply = host.run("model.edges", json!({"body": body}))?;
            let row = reply
                .get("edges")
                .and_then(Value::as_array)
                .ok_or_else(|| EntryError::host("model.edges", "the reply has no `edges` list"))?
                .iter()
                .find(|e| e.get("index").and_then(Value::as_u64) == Some(*index))
                .cloned()
                .ok_or_else(|| refuse(key, format!("{body} hat keine Kante {index} mehr; neu auswählen")))?;
            let (Some(start), Some(end)) = (point(row.get("start")), point(row.get("end"))) else {
                return Err(refuse(key, format!("die gewählte Kante nennt ihre Enden nicht; für {what} eine andere Kante oder die Fläche wählen")));
            };
            let along = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
            let chord = (along[0] * along[0] + along[1] * along[1] + along[2] * along[2]).sqrt();
            let length = row.get("length").and_then(Value::as_f64).unwrap_or(chord);
            let straight = chord > 1e-9 && (length - chord).abs() <= 1e-6 * length.max(1.0);
            if straight {
                if along[2].abs() > 1e-6 * chord.max(1.0) {
                    return Err(refuse(key, format!("die gewählte Kante liegt nicht waagrecht; für {what} eine waagrechte Kante wählen")));
                }
            } else {
                flat_curve(&start, &end, point(row.get("mid")), clicked, length)
                    .map_err(|why| refuse(key, format!("{why}; für {what} eine waagrechte Kante oder die Fläche wählen")))?;
            }
            start[2]
        }
        _ => return Err(refuse(key, format!("für {what} eine waagrechte Fläche, eine gerade Kante oder einen Punkt wählen"))),
    };
    if !z.is_finite() {
        return Err(refuse(key, "die gewählte Höhe ist keine Zahl"));
    }
    Ok(Some(z))
}

/// Whether a curved edge (an arc or a circle) lies flat: three distinct points on it at one Z. A
/// circle is planar and three distinct points of it are never on one line, so they span its plane:
/// equal heights mean that plane is horizontal. An open arc has its start, middle and end; a full
/// circle (start = end) has only two of its own, so the point it was clicked at is the third.
fn flat_curve(start: &[f64; 3], end: &[f64; 3], mid: Option<[f64; 3]>, clicked: Option<[f64; 3]>, length: f64) -> Result<(), &'static str> {
    let tol = 1e-6 * length.max(1.0);
    let apart = |a: &[f64; 3], b: &[f64; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() > 1e-3 * length.max(1.0);
    let mid = mid.ok_or("die gewählte Kante nennt ihre Mitte nicht")?;
    let level = |p: &[f64; 3], within: f64| (p[2] - start[2]).abs() <= within;
    if apart(start, end) {
        return if level(&mid, tol) && level(end, tol) { Ok(()) } else { Err("die gewählte gebogene Kante liegt nicht waagrecht") };
    }
    // A circle: the click may be a little off the rim, so it is held to a looser height.
    let c = clicked.ok_or("der gewählte Kreis nennt keinen Klickpunkt")?;
    if !(apart(&c, start) && apart(&c, &mid)) {
        return Err("der Kreis wurde zu nah an seinem Anfang oder seiner Mitte angeklickt; ihn an anderer Stelle anklicken");
    }
    if level(&mid, tol) && level(&c, 0.01) { Ok(()) } else { Err("der gewählte Kreis liegt nicht waagrecht") }
}

/// Where an open contour's cut begins, from the selection field [`START_AT`]: the point an edge
/// was clicked at (near the end meant), or a sketch point, as model X and Y (in the setup's turned
/// frame, as every reply). `None` when nothing is picked there.
pub(crate) fn start_pick(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>) -> Result<Option<[f64; 2]>, EntryError> {
    // The click point of an edge is in the raw pick only.
    let clicked = fields.get(START_AT).and_then(Value::as_array).and_then(|a| a.first()).and_then(|r| point(r.get("point")));
    let Some(items) = given_at(host, entry, fields, START_AT)? else { return Ok(None) };
    let [it] = items.as_slice() else {
        return Err(refuse(START_AT, "für den Start genau eine Kante oder einen Skizzenpunkt wählen"));
    };
    let p = match it {
        Item::SketchPoint { position: Some(p) } | Item::Vertex { point: Some(p), .. } => *p,
        Item::Edge { .. } => clicked.ok_or_else(|| refuse(START_AT, "die gewählte Kante nennt keinen Punkt; neu auswählen"))?,
        _ => {
            return Err(refuse(
                START_AT,
                "für den Start eine Kante nahe dem Ende anklicken, an dem der Fräser beginnt, oder einen Skizzenpunkt wählen",
            ));
        }
    };
    if !(p[0].is_finite() && p[1].is_finite()) {
        return Err(refuse(START_AT, "der gewählte Startpunkt ist keine Zahl"));
    }
    Ok(Some([p[0], p[1]]))
}

/// The entry whose selection field is its work zero.
const ZERO_ENTRY: &str = "setup";

/// The model axis (0 X, 1 Y, 2 Z) `v` points along, either way; `None` for a slanted or zero `v`.
fn axis_of(v: [f64; 3]) -> Option<usize> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !(len > 0.0 && len.is_finite()) {
        return None;
    }
    v.iter().position(|c| (c / len).abs() > 0.999_999)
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

/// The picked sketch points' and circle centres' model XY as the `at` field takes it, once each
/// and in pick order. Anything else picked, or nothing, is refused.
pub(crate) fn drill_points(items: &[Item]) -> Result<String, EntryError> {
    let mut found: Vec<[f64; 2]> = Vec::new();
    for it in items {
        let Item::SketchPoint { position: Some(p) } = it else {
            return Err(refuse(PICKS, "zum Bohren nur Skizzenpunkte oder Kreise wählen"));
        };
        if !found.iter().any(|f| (f[0] - p[0]).hypot(f[1] - p[1]) < 1e-6) {
            found.push([p[0], p[1]]);
        }
    }
    if found.is_empty() {
        return Err(refuse(PICKS, "Skizzenpunkte oder Kreise wählen"));
    }
    Ok(found.iter().map(|p| format!("{}, {}", num(p[0]), num(p[1]))).collect::<Vec<_>>().join("; "))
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
const CURVE_ENTRIES: &[&str] = &["sketch", "sketch-slot", "sketch-edge"];
const PROFILE_ENTRIES: &[&str] = &["sketch", "sketch-edge"];
/// The sketch entries that also machine model edges or a model face (`edges`, `face`) when no
/// sketch is given.
const MODEL_EDGE_ENTRIES: &[&str] = &["sketch"];
/// The entries that take hole positions (`at`).
const AT_ENTRIES: &[&str] = &["model-holes", "model-bore"];
/// The entries that drill at picked sketch points and circle centres (`at`, model XY).
const POINT_ENTRIES: &[&str] = &["hole-pattern"];

/// Fills `entry`'s empty geometry fields from the picks of [`PICKS`], else from the selection:
/// `body` for the model entries, `sketch` (and `curves` or `profiles`) for the sketch entries.
/// Reads the selection only when such a field is empty and nothing was picked, and says which
/// field it could not fill.
pub(crate) fn fill(host: &mut dyn Host, entry: &str, fields: &mut Map<String, Value>) -> Result<(), EntryError> {
    let given = given(host, entry, fields)?;
    if POINT_ENTRIES.contains(&entry) {
        if let Some(items) = given
            && empty(fields, "at")
        {
            fields.insert("at".into(), Value::String(drill_points(&items)?));
        }
        return Ok(());
    }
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
    let items = match given {
        Some(items) => items,
        None => match picked(host) {
            Ok(items) => items,
            Err(_) if !wants_body && !wants_sketch => return Ok(()),
            Err(e) => return Err(e),
        },
    };
    if wants_body {
        let name = body(&items)?
            .ok_or_else(|| refuse("body", "den Körper, eine Fläche oder eine Kante im Modell auswählen (in Skripten: `body`, z. B. Body1)"))?;
        fields.insert("body".into(), Value::String(name));
        // Facing: picked planar faces are faced alone, a picked body over its whole top.
        if entry == "model-face" && empty(fields, "faces") {
            let faces = plane_faces(&items)?;
            if !faces.is_empty() {
                fields.insert("faces".into(), json!(faces));
            }
        }
    }
    if wants_at && let Some(at) = positions(&items)? {
        fields.insert("at".into(), Value::String(at));
    }
    if wants_sketch && model_edges && sketch(&items)?.is_none() {
        return fill_model_edges(host, &items, fields);
    }
    if wants_sketch {
        let name = sketch(&items)?
            .ok_or_else(|| refuse("sketch", "eine Skizze eintragen oder vorher Kurven oder ein Profil der Skizze im Modell auswählen"))?;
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
/// selected: the selected edges of one body fill `body` and `edges` (and `edge_names`, their
/// names now, so a job finds the same edges after the model changes), else one selected planar
/// face fills `body` and `face` (a face is kept by its name).
fn fill_model_edges(host: &mut dyn Host, items: &[Item], fields: &mut Map<String, Value>) -> Result<(), EntryError> {
    let edges = edge_indices(items);
    let faces = plane_faces(items)?;
    let Some(body) = body(items)?.filter(|_| !edges.is_empty() || !faces.is_empty()) else {
        return Err(refuse(
            "sketch",
            "eine Skizze eintragen oder unter „Kontur anklicken“ Skizzenkurven, ein Profil, Modellkanten oder ebene Flächen auswählen",
        ));
    };
    if !edges.is_empty() && !faces.is_empty() {
        return Err(refuse("edges", "Kanten und Flächen ausgewählt; wähle nur die Kanten oder nur die Flächen"));
    }
    fields.insert("body".into(), Value::String(body.clone()));
    match faces.as_slice() {
        // One face stays a text, as FCam up to 0.36.2 recorded it; several are a list.
        [face] => fields.insert("face".into(), Value::String(face.clone())),
        [_, ..] => fields.insert("face".into(), json!(faces)),
        [] => {
            if let Some(names) = edge_names(host, &body, &edges)? {
                fields.insert("edge_names".into(), json!(names));
            }
            fields.insert("edges".into(), Value::String(edges.iter().map(u64::to_string).collect::<Vec<_>>().join(", ")))
        }
    };
    Ok(())
}

/// The names `model.edges` gives the picked edges of `body` now, in pick order; `None` when one
/// of them has no name (an app that names no edges), and the job keeps only their numbers.
fn edge_names(host: &mut dyn Host, body: &str, edges: &[u64]) -> Result<Option<Vec<String>>, EntryError> {
    let reply = host.run("model.edges", json!({"body": body}))?;
    let rows = reply.get("edges").and_then(Value::as_array).ok_or_else(|| EntryError::host("model.edges", "the reply has no `edges` list"))?;
    let mut names = Vec::with_capacity(edges.len());
    for index in edges {
        let row = rows
            .iter()
            .find(|r| r.get("index").and_then(Value::as_u64) == Some(*index))
            .ok_or_else(|| refuse(PICKS, format!("{body} hat keine Kante {index} mehr; neu auswählen")))?;
        match row.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
            Some(name) => names.push(name.to_owned()),
            None => return Ok(None),
        }
    }
    Ok(Some(names))
}

#[cfg(test)]
mod tests;
