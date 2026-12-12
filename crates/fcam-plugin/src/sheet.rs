//! The setup sheet ("Einrichteblatt"): one printable HTML page written beside a posted program, for
//! the person at the machine. It says how the part is clamped and where the zero is, which tools
//! go in which pocket with their stick-out and holder, the operations in order with their deepest
//! point and time, how far the program moves, and how the program read back against its paths.
//!
//! Everything on it comes from the same planning the program is written from. The page is plain
//! HTML with its style inline and no scripts, links or pictures, so it opens and prints offline.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fcam_core::{Tool, ToolKind};
use serde_json::Value;

use crate::job::mm;
use crate::stock::StockShape;
use crate::turn::Frame;

/// One operation of the setup as the sheet lists it.
pub(crate) struct SheetOperation {
    pub(crate) number: usize,
    pub(crate) name: String,
    /// Depth, stepdown, stock left, finishing pass: as the tree says it.
    pub(crate) detail: String,
    pub(crate) tools: Vec<u32>,
    pub(crate) skip: bool,
    /// Estimated machining time (s); none for a skipped operation.
    pub(crate) seconds: Option<f64>,
    /// The lowest Z the operation cuts at (work coordinates).
    pub(crate) lowest: Option<f64>,
}

/// What the sheet is made from.
pub(crate) struct Sheet<'a> {
    pub(crate) job: &'a str,
    pub(crate) setup: &'a str,
    pub(crate) program_file: &'a str,
    /// The control, as it is called.
    pub(crate) control: &'a str,
    /// `G54` … or the control's own offset.
    pub(crate) work_offset: String,
    /// How each operation is approached, in words (FCam 0.60.0).
    pub(crate) approach: String,
    pub(crate) orientation: Frame,
    /// The zero in model coordinates, and how it was found (the tree's note).
    pub(crate) zero: [f64; 3],
    pub(crate) zero_note: String,
    /// The setup's stock as the tree says it, and resolved, when it resolves.
    pub(crate) stock_label: String,
    pub(crate) stock: Option<StockShape>,
    pub(crate) coolant: bool,
    /// The job's tools the program uses, in the order it first uses them.
    pub(crate) tools: Vec<&'a Tool>,
    /// Per tool number, the spindle speeds and cutting feeds the program runs it at, each once, in
    /// the order they come: a tool with cutting data by material has no speed of its own.
    pub(crate) cutting: BTreeMap<u32, (Vec<f64>, Vec<f64>)>,
    pub(crate) operations: Vec<SheetOperation>,
    /// Lowest and highest corner of every move of the program (work coordinates).
    pub(crate) travel: Option<([f64; 3], [f64; 3])>,
    /// The program's estimated time (s), tool changes and moves between operations included.
    pub(crate) seconds: Option<f64>,
    /// The post's read-back: `allowed`, `max_deviation`, `within`.
    pub(crate) readback: Option<&'a Value>,
}

/// The sheet's file beside program `program_file`: its name without the ending, then
/// `.einrichteblatt.html`.
pub(crate) fn file_name(program_file: &str) -> String {
    let stem = program_file.rsplit_once('.').map_or(program_file, |(stem, _)| stem);
    let stem = if stem.is_empty() { program_file } else { stem };
    format!("{stem}.einrichteblatt.html")
}

/// The stock's lowest and highest corner in work coordinates: the box round it, turned into the
/// setup's frame about the zero.
pub(crate) fn stock_in_work(shape: &StockShape, zero: [f64; 3], turn: Frame) -> ([f64; 3], [f64; 3]) {
    let (min, max) = match *shape {
        StockShape::Box { min, max } => (min, max),
        StockShape::Round { center, radius, z0, z1 } | StockShape::Tube { center, outer: radius, z0, z1, .. } => {
            ([center[0] - radius, center[1] - radius, z0], [center[0] + radius, center[1] + radius, z1])
        }
    };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for corner in 0..8 {
        let p = [
            if corner & 1 == 0 { min[0] } else { max[0] },
            if corner & 2 == 0 { min[1] } else { max[1] },
            if corner & 4 == 0 { min[2] } else { max[2] },
        ];
        let w = turn.to_setup([p[0] - zero[0], p[1] - zero[1], p[2] - zero[2]]);
        for a in 0..3 {
            lo[a] = lo[a].min(w[a]);
            hi[a] = hi[a].max(w[a]);
        }
    }
    (lo, hi)
}

/// A tool kind as the person at the machine calls it.
pub(crate) fn kind_label(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::FlatEndmill => "Schaftfräser",
        ToolKind::BallEndmill => "Kugelfräser",
        ToolKind::BullNose => "Torusfräser",
        ToolKind::Chamfer => "Fasenfräser",
        ToolKind::VBit => "Gravierstichel",
        ToolKind::TSlot => "T-Nutenfräser",
        ToolKind::ThreadMill => "Gewindefräser",
        ToolKind::Drill => "Bohrer",
        ToolKind::CentreDrill => "Zentrierbohrer",
        ToolKind::Reamer => "Reibahle",
        ToolKind::Tap => "Gewindebohrer",
        ToolKind::Plasma => "Plasmabrenner",
    }
}

/// A time as minutes and seconds: `45 s`, `3 min 20 s`, `1 h 5 min`.
pub(crate) fn duration(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    match (s / 3600, (s % 3600) / 60, s % 60) {
        (0, 0, sec) => format!("{sec} s"),
        (0, min, 0) => format!("{min} min"),
        (0, min, sec) => format!("{min} min {sec} s"),
        (h, min, _) => format!("{h} h {min} min"),
    }
}

/// Text for HTML: `&`, `<`, `>` and `"` escaped.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// A signed length with its sign always written: `+3`, `−2,5`, `0`.
fn signed(v: f64) -> String {
    let text = mm(v.abs());
    if text == "0" {
        text
    } else if v < 0.0 {
        format!("−{text}")
    } else {
        format!("+{text}")
    }
}

/// Each speed the program runs a tool at, `12000 / 9000`; the tool's own value when the program
/// has none; `–` without either.
fn speeds(program: Option<&[f64]>, own: Option<f64>) -> String {
    match program.filter(|values| !values.is_empty()) {
        Some(values) => values.iter().map(|v| mm(*v)).collect::<Vec<_>>().join(" / "),
        None => own.map_or_else(|| "–".to_owned(), mm),
    }
}

/// Adds `value` to `values` unless it is there already.
pub(crate) fn add_once(values: &mut Vec<f64>, value: f64) {
    if value.is_finite() && value > 0.0 && !values.iter().any(|v| (v - value).abs() < 1e-9) {
        values.push(value);
    }
}

/// What the sheet warns about: a tool that does not stand out far enough for the deepest cut it
/// makes below the stock's top.
pub(crate) fn warnings(sheet: &Sheet) -> Vec<String> {
    let mut out = Vec::new();
    let Some(top) = sheet.stock.as_ref().map(|s| stock_in_work(s, sheet.zero, sheet.orientation).1[2]) else {
        return out;
    };
    for tool in &sheet.tools {
        let Some(stick_out) = tool.stick_out else { continue };
        let lowest =
            sheet.operations.iter().filter(|op| !op.skip && op.tools.contains(&tool.number)).filter_map(|op| op.lowest).fold(f64::INFINITY, f64::min);
        if lowest.is_finite() && top - lowest > stick_out + 1e-9 {
            out.push(format!(
                "T{}: schneidet {} mm unter der Rohteil-Oberkante, steht aber nur {} mm aus dem Halter",
                tool.number,
                mm(top - lowest),
                mm(stick_out)
            ));
        }
    }
    out
}

const STYLE: &str = "body{font-family:system-ui,Segoe UI,Arial,sans-serif;font-size:11pt;margin:16mm;color:#111}\
h1{font-size:18pt;margin:0 0 2pt}h2{font-size:12.5pt;margin:14pt 0 4pt;border-bottom:1px solid #999}\
.sub{color:#444;margin:0 0 6pt}table{border-collapse:collapse;width:100%}\
th,td{border:1px solid #bbb;padding:3pt 5pt;text-align:left;vertical-align:top}th{background:#eee}\
td.n{text-align:right;white-space:nowrap}.kv th{width:32%}.skip{color:#888;text-decoration:line-through}\
.warn{color:#a00;font-weight:600}.foot{margin-top:16pt;color:#555;font-size:9pt}\
@media print{body{margin:10mm}h2{break-after:avoid}tr{break-inside:avoid}}";

/// The whole page.
pub(crate) fn html(sheet: &Sheet) -> String {
    let mut h = String::new();
    let title = format!("Einrichteblatt {}", sheet.program_file);
    let _ = write!(
        h,
        "<!doctype html>\n<html lang=\"de\"><head><meta charset=\"utf-8\"><title>{}</title><style>{STYLE}</style></head><body>\n",
        escape(&title)
    );
    let _ = writeln!(h, "<h1>Einrichteblatt</h1>");
    let _ = writeln!(
        h,
        "<p class=\"sub\">Programm <b>{}</b> · Job „{}“ · Aufspannung „{}“</p>",
        escape(sheet.program_file),
        escape(sheet.job),
        escape(sheet.setup)
    );

    // The setup: control, offset, how the part lies, the zero and the stock.
    let _ = writeln!(h, "<h2>Aufspannung</h2><table class=\"kv\">");
    let row = |h: &mut String, k: &str, v: &str| {
        let _ = writeln!(h, "<tr><th>{}</th><td>{v}</td></tr>", escape(k));
    };
    row(&mut h, "Steuerung", &escape(sheet.control));
    row(&mut h, "Nullpunktspeicher", &escape(&sheet.work_offset));
    row(&mut h, "Anfahrt", &escape(&sheet.approach));
    row(&mut h, "Teil liegt", &escape(&sheet.orientation.label()));
    let [x, y, z] = sheet.zero;
    row(&mut h, "Nullpunkt im Modell", &escape(&format!("X {} Y {} Z {}{}", mm(x), mm(y), mm(z), sheet.zero_note)));
    row(&mut h, "Rohteil", &escape(&sheet.stock_label));
    if let Some(shape) = &sheet.stock {
        let (lo, hi) = stock_in_work(shape, sheet.zero, sheet.orientation);
        let size = format!("{} × {} × {} mm", mm(hi[0] - lo[0]), mm(hi[1] - lo[1]), mm(hi[2] - lo[2]));
        let diameter = match shape {
            StockShape::Round { radius, .. } => format!(" · Ø{}", mm(2.0 * radius)),
            StockShape::Tube { outer, inner, .. } => format!(" · Ø{}/{}", mm(2.0 * outer), mm(2.0 * inner)),
            StockShape::Box { .. } => String::new(),
        };
        row(&mut h, "Rohteilmaße", &escape(&format!("{size}{diameter}")));
        row(
            &mut h,
            "Nullpunkt am Rohteil",
            &escape(&format!(
                "X {} von der Kante X−, {} bis zur Kante X+ · Y {} von der Kante Y−, {} bis zur Kante Y+ · Z {} unter der Oberkante, {} über der Unterseite",
                mm(-lo[0]),
                mm(hi[0]),
                mm(-lo[1]),
                mm(hi[1]),
                mm(hi[2]),
                mm(-lo[2])
            )),
        );
        row(
            &mut h,
            "Rohteil in Werkstückkoordinaten",
            &escape(&format!(
                "X {} … {} · Y {} … {} · Z {} … {}",
                signed(lo[0]),
                signed(hi[0]),
                signed(lo[1]),
                signed(hi[1]),
                signed(lo[2]),
                signed(hi[2])
            )),
        );
    } else {
        row(&mut h, "Rohteilmaße", "ohne Modell nicht bestimmt");
    }
    row(&mut h, "Kühlung", if sheet.coolant { "ja" } else { "nein" });
    let _ = writeln!(h, "</table>");

    // The tools, in the order the program changes to them.
    let _ = writeln!(
        h,
        "<h2>Werkzeuge</h2><table><tr><th>T</th><th>Art</th><th>Ø</th><th>Schneide</th><th>Ausspannung</th><th>Halter</th><th>Drehzahl</th><th>Vorschub</th><th>tiefster Punkt</th><th>Beschreibung</th></tr>"
    );
    for tool in &sheet.tools {
        let mut kind = kind_label(tool.kind).to_owned();
        if let Some(r) = tool.corner_radius {
            let _ = write!(kind, " R{}", mm(r));
        }
        if let Some(a) = tool.tip_angle {
            let _ = write!(kind, " {}°", mm(a));
        }
        if let Some(p) = tool.pitch {
            let _ = write!(kind, " P{}", mm(p));
        }
        let lowest =
            sheet.operations.iter().filter(|op| !op.skip && op.tools.contains(&tool.number)).filter_map(|op| op.lowest).fold(f64::INFINITY, f64::min);
        let cutting = sheet.cutting.get(&tool.number);
        let holder = tool.holder.as_ref().map_or_else(String::new, |holder| {
            let name = if holder.description.is_empty() { String::new() } else { format!("{} · ", holder.description) };
            format!("{name}Ø{} × {}", mm(holder.diameter), mm(holder.length))
        });
        let _ = writeln!(
            h,
            "<tr><td>T{}</td><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td>{}</td></tr>",
            tool.number,
            escape(&kind),
            mm(tool.diameter),
            mm(tool.flute_length),
            tool.stick_out.map_or_else(|| "–".to_owned(), mm),
            escape(&holder),
            speeds(cutting.map(|c| c.0.as_slice()), tool.spindle_rpm),
            speeds(cutting.map(|c| c.1.as_slice()), tool.feed),
            if lowest.is_finite() { format!("Z {}", signed(lowest)) } else { "–".to_owned() },
            escape(&tool.description),
        );
    }
    let _ = writeln!(h, "</table>");

    // The operations in program order; skipped ones crossed out.
    let _ = writeln!(
        h,
        "<h2>Bearbeitungen</h2><table><tr><th>Nr.</th><th>Bearbeitung</th><th>Werkzeug</th><th>Angaben</th><th>tiefster Punkt</th><th>Zeit</th></tr>"
    );
    for op in &sheet.operations {
        let class = if op.skip { " class=\"skip\"" } else { "" };
        let tools: Vec<String> = op.tools.iter().map(|t| format!("T{t}")).collect();
        let mut detail = op.detail.trim_start_matches(" · ").to_owned();
        if op.skip {
            detail = if detail.is_empty() { "übersprungen".to_owned() } else { format!("übersprungen · {detail}") };
        }
        let _ = writeln!(
            h,
            "<tr{class}><td class=\"n\">{}</td><td>{}</td><td>{}</td><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td></tr>",
            op.number,
            escape(&op.name),
            tools.join(", "),
            escape(&detail),
            op.lowest.map_or_else(|| "–".to_owned(), |z| format!("Z {}", signed(z))),
            op.seconds.map_or_else(|| "–".to_owned(), duration),
        );
    }
    if let Some(total) = sheet.seconds {
        let _ = writeln!(
            h,
            "<tr><th colspan=\"5\">Programm gesamt (mit Werkzeugwechseln und Wegen dazwischen, geschätzt)</th><th class=\"n\">{}</th></tr>",
            duration(total)
        );
    }
    let _ = writeln!(h, "</table>");

    // How far the program moves, and the read-back.
    let _ = writeln!(h, "<h2>Programm</h2><table class=\"kv\">");
    if let Some((lo, hi)) = sheet.travel {
        row(
            &mut h,
            "Verfahrbereich (alle Wege)",
            &escape(&format!(
                "X {} … {} · Y {} … {} · Z {} … {}",
                signed(lo[0]),
                signed(hi[0]),
                signed(lo[1]),
                signed(hi[1]),
                signed(lo[2]),
                signed(hi[2])
            )),
        );
    }
    let readback = match sheet.readback {
        Some(r) if r.get("within").and_then(Value::as_bool) == Some(true) => format!(
            "zurückgelesen und mit den Bahnen verglichen: größte Abweichung {} mm (erlaubt {} mm)",
            mm(r.get("max_deviation").and_then(Value::as_f64).unwrap_or(0.0)),
            mm(r.get("allowed").and_then(Value::as_f64).unwrap_or(0.0))
        ),
        Some(_) => "zurückgelesen: weicht von den Bahnen ab – nicht fahren".to_owned(),
        None => "nicht zurückgelesen".to_owned(),
    };
    row(&mut h, "Prüfung", &escape(&readback));
    let _ = writeln!(h, "</table>");

    let warnings = warnings(sheet);
    if !warnings.is_empty() {
        let _ = writeln!(h, "<h2>Hinweise</h2><ul>");
        for w in &warnings {
            let _ = writeln!(h, "<li class=\"warn\">{}</li>", escape(w));
        }
        let _ = writeln!(h, "</ul>");
    }
    let _ = writeln!(
        h,
        "<p class=\"foot\">Erstellt von FCam {} beim Schreiben des Programms, aus derselben Planung. \
         Spannmittel, Halter und Kollisionen außerhalb von FCams Prüfungen zeigt dieses Blatt nicht: \
         vor dem Lauf an der Maschine prüfen.</p>",
        env!("CARGO_PKG_VERSION")
    );
    h.push_str("</body></html>\n");
    h
}

#[cfg(test)]
mod tests;
