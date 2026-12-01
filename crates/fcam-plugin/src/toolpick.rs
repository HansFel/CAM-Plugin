//! Tools from the personal library for a job, without typing them in again.
//!
//! - An operation that names a tool number the job lacks takes that tool from the library.
//! - The hole entries (`model-holes`, `model-bore`) without a tool number choose one: the job's
//!   tools first, then the library's, each tried by planning the operation with it; the first
//!   that plans is taken. Drills go by number, milling cutters from the largest down.
//! - The `tool` entry lists the library with what each tool suits in the open design and the job
//!   (`action: list`), and takes every suitable tool into the job (`action: take_suitable`).
//!
//! "Suits" is checked, not guessed from names: a drill or reamer suits holes of its own size in
//! the model (as `model-holes` finds them), a flat end mill suits holes it can mill on a helix
//! (half the hole's size up to just under it, as `model-bore` checks), and any tool suits an
//! operation of the job when that operation plans with it. Library tools are read from the `cam`
//! folder; a host without that folder (such as the dialog's dry-run preview) has an empty library.

use fcam_core::{Tool, ToolKind};
use serde_json::{Map, Value, json};

use crate::job::{self, JobFile};
use crate::library::{self, ToolLibrary};
use crate::model::{self, EdgeList, FaceList, host_reply};
use crate::turn::{Orientation, Turned};
use crate::{EntryError, Host, entry_keys, plan_entry, refuse};

/// The entries that choose their tool when the call names none.
const CHOOSES: &[&str] = &["model-holes", "model-bore"];
/// Most trial plans one call makes, so a large library cannot stall the app.
const MAX_PLANS: usize = 200;

/// The library, or an empty one when the host has no `cam` folder to read; a library that is
/// there but broken stays an error.
pub(crate) fn library_for_job(host: &mut dyn Host) -> Result<ToolLibrary, EntryError> {
    match library::load(host) {
        Err(e) if e.command.as_deref() == Some(job::READ_FILE) => Ok(library::empty()),
        other => other,
    }
}

/// Makes sure the operation `entry` with `recorded` fields has its tool in `job`: a named tool
/// the job lacks comes from the library; a hole entry without a tool number chooses one and
/// records it in `recorded`. Returns what was done, for the reply, or `None` when nothing was.
pub(crate) fn tool_for(
    host: &mut dyn Host,
    job: &mut JobFile,
    s: usize,
    zero: [f64; 3],
    entry: &str,
    recorded: &mut Map<String, Value>,
) -> Result<Option<Value>, EntryError> {
    match recorded.get("tool_number") {
        Some(v) => {
            // A number that is not a number is refused by `job::fill`, which names the field.
            let Some(number) = v.as_u64().and_then(|n| u32::try_from(n).ok()) else { return Ok(None) };
            take_named(host, job, s, number)
        }
        None if CHOOSES.contains(&entry) => choose(host, job, s, zero, entry, recorded).map(Some),
        None => take_named(host, job, s, 1),
    }
}

/// Tool `number` from the library into `job`, when neither the job nor the machine setup `s` runs
/// on has it and the library has it.
fn take_named(host: &mut dyn Host, job: &mut JobFile, s: usize, number: u32) -> Result<Option<Value>, EntryError> {
    if job.setups.get(s).is_some_and(|setup| job.tool_in(setup, number).is_some()) {
        return Ok(None);
    }
    let lib = library_for_job(host)?;
    let Some(tool) = lib.tools.iter().find(|t| t.number == number) else { return Ok(None) };
    add_tool(job, tool.clone());
    Ok(Some(json!({"number": number, "from_library": true, "chosen": false})))
}

fn add_tool(job: &mut JobFile, tool: Tool) {
    match job.tools.iter_mut().find(|t| t.number == tool.number) {
        Some(slot) => *slot = tool,
        None => job.tools.push(tool),
    }
    job.tools.sort_by_key(|t| t.number);
}

/// A tool for a hole entry that names none: the first candidate that plans the operation.
fn choose(
    host: &mut dyn Host,
    job: &mut JobFile,
    s: usize,
    zero: [f64; 3],
    entry: &str,
    recorded: &mut Map<String, Value>,
) -> Result<Value, EntryError> {
    let kinds = job::tool_kinds(entry, recorded);
    let lib = library_for_job(host)?;
    let mut candidates: Vec<(Tool, bool)> = Vec::new();
    // The setup's tools: its machine's tool set and the job's own.
    let have: Vec<Tool> = job.setups.get(s).map(|setup| job.tools_of(setup).into_iter().cloned().collect()).unwrap_or_default();
    let mut own: Vec<&Tool> = have.iter().filter(|t| kinds.contains(&t.kind)).collect();
    // A library tool whose number the setup already uses for another tool is left out: taking it
    // would replace that tool under the other operations.
    let mut theirs: Vec<&Tool> = lib.tools.iter().filter(|t| kinds.contains(&t.kind) && !have.iter().any(|j| j.number == t.number)).collect();
    if entry == "model-bore" {
        own.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
        theirs.sort_by(|a, b| b.diameter.total_cmp(&a.diameter));
    }
    candidates.extend(own.into_iter().map(|t| (t.clone(), false)));
    candidates.extend(theirs.into_iter().map(|t| (t.clone(), true)));
    let wanted: Vec<String> = kinds.iter().map(|k| job::kind_name(*k)).collect();
    if candidates.is_empty() {
        return Err(refuse(
            "tool_number",
            format!(
                "weder der Job `{}` noch die Werkzeugliste hat ein Werkzeug der Art {}; lege eins mit „Werkzeug“ an",
                job.name,
                wanted.join(" oder ")
            ),
        ));
    }
    let mut last: Option<EntryError> = None;
    for (tool, from_library) in candidates.iter().take(MAX_PLANS) {
        let mut trial = job.clone();
        if *from_library {
            add_tool(&mut trial, tool.clone());
        }
        let mut fields = recorded.clone();
        fields.insert("tool_number".into(), json!(tool.number));
        // A smaller drill plans the holes as a pre-drill only: chosen by the user, never here,
        // where the holes are to be drilled to size.
        let outcome = planned(host, &trial, s, zero, entry, &fields).and_then(|p| {
            if p.extra.get("predrill") == Some(&json!(true)) {
                Err(refuse("tool_number", format!("T{} Ø{} würde nur vorbohren", tool.number, crate::job::mm(tool.diameter))))
            } else {
                Ok(())
            }
        });
        match outcome {
            Ok(()) => {
                recorded.insert("tool_number".into(), json!(tool.number));
                *job = trial;
                return Ok(json!({"number": tool.number, "from_library": from_library, "chosen": true}));
            }
            Err(e) => last = Some(e),
        }
    }
    let tried: Vec<String> = candidates.iter().take(MAX_PLANS).map(|(t, _)| format!("T{} Ø{}", t.number, t.diameter)).collect();
    let why = last.map(|e| format!(": {}", e.reason)).unwrap_or_default();
    Err(refuse("tool_number", format!("keins der Werkzeuge {} passt{why}", tried.join(", "))))
}

/// Whether operation `entry` with `fields` plans in setup `s` of `job` with the job's tools.
pub(crate) fn plans(
    host: &mut dyn Host,
    job: &JobFile,
    s: usize,
    zero: [f64; 3],
    entry: &str,
    fields: &Map<String, Value>,
) -> Result<(), EntryError> {
    planned(host, job, s, zero, entry, fields).map(|_| ())
}

/// [`plans`] with the plan.
pub(crate) fn planned(
    host: &mut dyn Host,
    job: &JobFile,
    s: usize,
    zero: [f64; 3],
    entry: &str,
    fields: &Map<String, Value>,
) -> Result<crate::Planned, EntryError> {
    let setup = job.setups.get(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    let mut filled = fields.clone();
    job::fill(host, job, setup, zero, entry, &entry_keys(entry), &mut filled)?;
    plan_entry(&mut Turned { host, turn: setup.orientation }, entry, filled)
}

/// One library tool and what it suits.
struct Fit {
    tool: Tool,
    /// The job has this very tool under its number.
    in_job: bool,
    /// The job uses its number for a different tool.
    clash: bool,
    reasons: Vec<String>,
}

/// Every library tool with what it suits in the model and in `job`. The model is read in the
/// job's current setup (from above without a job). Returns the fits and whether the trial
/// plans were cut short.
fn fits(host: &mut dyn Host, job: Option<&JobFile>, lib: &ToolLibrary) -> Result<(Vec<Fit>, bool), EntryError> {
    let mut out: Vec<Fit> = lib
        .tools
        .iter()
        .map(|t| {
            let theirs = job.and_then(|j| j.tools.iter().find(|x| x.number == t.number));
            Fit { tool: t.clone(), in_job: theirs == Some(t), clash: theirs.is_some_and(|x| x != t), reasons: Vec::new() }
        })
        .collect();
    let turn = job.and_then(|j| j.current().ok()).map(|s| s.orientation).unwrap_or(Orientation::PlusZ);
    for (body, diameter, count) in holes(host, turn)? {
        for fit in &mut out {
            let d = fit.tool.diameter;
            let reason = match fit.tool.kind {
                ToolKind::Drill | ToolKind::Reamer if (d - diameter).abs() <= model::SIZE_TOL => {
                    format!("Bohrungen Ø{} ({count}) in {body}", num(diameter))
                }
                ToolKind::FlatEndmill if d < diameter - 1e-6 && diameter <= 2.0 * d + 1e-6 => {
                    format!("Bohrung fräsen Ø{} ({count}) in {body}", num(diameter))
                }
                _ => continue,
            };
            fit.reasons.push(reason);
        }
    }
    let mut cut = false;
    if let Some(job) = job {
        let mut budget = MAX_PLANS;
        for (si, setup) in job.setups.iter().enumerate() {
            // A setup whose zero cannot be found now (its stock no longer holds the part, say)
            // has its operations left out; the post says why.
            let Ok(zero) = job::setup_zero(host, job, si) else { continue };
            for (oi, op) in setup.operations.iter().enumerate().filter(|(_, op)| !op.skip) {
                let number = op.params.get("tool_number").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(1);
                let kinds = job::tool_kinds(&op.entry, &op.params);
                let label = if job.setups.len() > 1 { format!("{} in „{}“", oi + 1, setup.name) } else { (oi + 1).to_string() };
                for fit in out.iter_mut().filter(|f| kinds.contains(&f.tool.kind)) {
                    if budget == 0 {
                        cut = true;
                        break;
                    }
                    budget -= 1;
                    let mut trial = job.clone();
                    let mut tool = fit.tool.clone();
                    tool.number = number;
                    add_tool(&mut trial, tool);
                    if plans(host, &trial, si, zero, &op.entry, &op.params).is_ok() {
                        fit.reasons.push(format!("Bearbeitung {label} „{}“", op.name));
                    }
                }
            }
        }
    }
    Ok((out, cut))
}

/// Every hole size in every body, as the setup's tool sees it: (body, diameter, count).
fn holes(host: &mut dyn Host, turn: Orientation) -> Result<Vec<(String, f64, usize)>, EntryError> {
    let inspected = host.run("document.inspect", json!({"bodies": "names", "timeline": false, "sketches": false}))?;
    let names: Vec<String> = inspected
        .get("bodies")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(|b| b.as_str().or_else(|| b.get("name").and_then(Value::as_str)).map(str::to_owned)).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut turned = Turned { host, turn };
    for name in names {
        let body = json!({"body": name});
        // A body the host cannot list faces of (a mesh body, say) has no holes FCam drills.
        let Ok(faces) = turned.run("model.faces", body.clone()) else { continue };
        let Ok(edges) = turned.run("model.edges", body) else { continue };
        let faces: FaceList = host_reply("model.faces", faces)?;
        let edges: EdgeList = host_reply("model.edges", edges)?;
        let (bores, _) = model::bores(&faces.faces, &edges.edges);
        for (diameter, count) in model::sizes(&bores) {
            out.push((name.clone(), diameter, count));
        }
    }
    Ok(out)
}

fn num(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    format!("{r}")
}

fn line(fit: &Fit) -> String {
    let t = &fit.tool;
    let mut text = format!("T{} {} Ø{} · Schneide {}", t.number, job::kind_name(t.kind), num(t.diameter), num(t.flute_length));
    if fit.reasons.is_empty() {
        text.push_str(" — passt zu nichts in diesem Modell und Job");
    } else {
        text.push_str(" — passt: ");
        text.push_str(&fit.reasons.join("; "));
    }
    if fit.in_job {
        text.push_str(" · im Job");
    } else if fit.clash {
        text.push_str(&format!(" · der Job hat unter T{} ein anderes Werkzeug", t.number));
    }
    text
}

fn listing(lib: &ToolLibrary, job: Option<&JobFile>, fits: &[Fit], cut: bool) -> Value {
    let tools: Vec<Value> = fits
        .iter()
        .map(|f| {
            json!({"number": f.tool.number, "kind": job::kind_name(f.tool.kind), "diameter": f.tool.diameter,
                "flute_length": f.tool.flute_length, "suits": f.reasons, "in_job": f.in_job, "clash": f.clash})
        })
        .collect();
    let mut reply = json!({
        "library": library::TOOLS_FILE,
        "count": lib.tools.len(),
        "suitable": fits.iter().filter(|f| !f.reasons.is_empty()).count(),
        "tools": tools,
        "lines": fits.iter().map(line).collect::<Vec<_>>(),
    });
    if let Some(job) = job {
        reply["job"] = json!(job.name);
    }
    if cut {
        reply["note"] = json!(format!("nach {MAX_PLANS} Probeplanungen abgebrochen; nicht jede Bearbeitung ist mit jedem Werkzeug geprüft"));
    }
    reply
}

/// `tool` with `action: list`: the library, each tool with what it suits now.
pub(crate) fn list(host: &mut dyn Host, job_name: &str) -> Result<Value, EntryError> {
    let lib = library::load(host)?;
    // Without a job of that name the list still says what each tool suits in the model.
    let job = job::load(host, job_name).ok();
    let (fits, cut) = fits(host, job.as_ref(), &lib)?;
    Ok(listing(&lib, job.as_ref(), &fits, cut))
}

/// `tool` with `action: take_suitable`: every library tool that suits something and that the
/// job does not have yet goes into the job. A tool whose number the job uses for another tool is
/// named and left out.
pub(crate) fn take_suitable(host: &mut dyn Host, job_name: &str) -> Result<Value, EntryError> {
    let lib = library::load(host)?;
    let mut job = job::load(host, job_name)?;
    let (fits, cut) = fits(host, Some(&job), &lib)?;
    let mut taken = Vec::new();
    let mut clashes = Vec::new();
    for fit in fits.iter().filter(|f| !f.reasons.is_empty() && !f.in_job) {
        if fit.clash {
            clashes.push(fit.tool.number);
        } else {
            add_tool(&mut job, fit.tool.clone());
            taken.push(fit.tool.number);
        }
    }
    if !taken.is_empty() {
        job::save(host, &job)?;
    }
    let mut reply = job::summary(&job);
    reply["taken"] = json!(taken);
    reply["lines"] = json!(fits.iter().map(line).collect::<Vec<_>>());
    if !clashes.is_empty() {
        let list: Vec<String> = clashes.iter().map(|n| format!("T{n}")).collect();
        reply["clashes"] = json!(clashes);
        reply["note"] = json!(format!("{} nicht übernommen: der Job hat unter dieser Nummer ein anderes Werkzeug", list.join(", ")));
    } else if taken.is_empty() {
        reply["note"] = json!("kein passendes Werkzeug, das der Job nicht schon hat");
    }
    if cut {
        reply["cut"] = json!(true);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests;
