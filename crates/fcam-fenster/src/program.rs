//! The G-code program of one setup, shown below the tree: FCam's posted program as it would be
//! written (`job kind post`, `save: false`) or as it was written, with how it read back against
//! its toolpaths, and saved into the `cam` folder (through FCam) or anywhere (a file dialog).

use crate::t;
use eframe::egui::{self, RichText, TextStyle};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// A posted program as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// The inputs actually checked before and after posting. Old plugins/snapshots have none.
    pub source: Option<Source>,
    pub job: String,
    pub setup: String,
    /// The name FCam gives it in the `cam` folder (`Platte.ngc`).
    pub name: String,
    /// Where FCam wrote it (`cam/…`), when this program came from "Programm schreiben".
    pub written: Option<String>,
    pub lines: Vec<String>,
    /// Whether it read back within its tolerance, and the line saying so.
    pub check: Option<(bool, String)>,
    pub seconds: Option<f64>,
    /// The setup sheet `(file name, page)`, when the setup's machine has a whole folder path
    /// (FCam 0.39.3 on): FCam cannot write there, so the window writes it beside the program.
    pub sheet: Option<(String, String)>,
    /// That machine's folder: "Programm schreiben" also writes the program and its sheet there.
    pub machine_folder: Option<PathBuf>,
}

/// Conservative provenance: all job inputs and contributing external lists, not rounded paths.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Source {
    pub design: Value,
    inputs: Value,
    plugin: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Freshness {
    Current,
    OutOfDate,
    Unavailable,
}

impl Source {
    pub fn from_overview(overview: &crate::model::Overview, job: &str, setup: &str, plugin: Option<&str>) -> Option<Self> {
        let design = overview.design.as_ref()?;
        design.get("document_id")?.as_str()?;
        design.get("revision")?.as_str()?;
        let inputs = &overview.program_inputs;
        let job = inputs["jobs"].as_array()?.iter().find(|j| j["name"] == job && j.get("error").is_none())?;
        job["setups"].as_array()?.iter().find(|s| s["name"] == setup)?;
        if inputs["machines"].get("error").is_some() || inputs["library"].get("error").is_some() {
            return None;
        }
        inputs["machines"]["machines"].as_array()?;
        inputs["library"]["tools"].as_array()?;
        Some(Self {
            design: design.clone(),
            inputs: json!({"job": job, "machines": inputs["machines"], "library": inputs["library"]}),
            plugin: plugin?.to_owned(),
        })
    }
}

/// What a click in the program panel asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Again,
    Write,
    /// Into the program folder of machine N of the targets [`show`] was given.
    WriteTo(usize),
    SaveAs,
    Close,
}

impl Program {
    /// The program of a `job kind post` reply; `None` when it has no G-code.
    pub fn from_reply(job: &str, setup: &str, reply: &Value) -> Option<Program> {
        let lines: Vec<String> = match reply.get("gcode")? {
            Value::Array(lines) => lines.iter().map(|l| l.as_str().map(str::to_owned)).collect::<Option<_>>()?,
            Value::String(text) => text.lines().map(str::to_owned).collect(),
            _ => return None,
        };
        let name = reply.get("program_file").and_then(Value::as_str).unwrap_or("programm.ngc").to_owned();
        Some(Program {
            source: reply.get("window_source").and_then(|v| serde_json::from_value(v.clone()).ok()),
            job: job.to_owned(),
            setup: setup.to_owned(),
            name,
            written: reply.get("file").and_then(Value::as_str).map(|f| format!("cam/{f}")),
            lines,
            check: reply.get("readback").and_then(check_line),
            seconds: reply.get("seconds").and_then(Value::as_f64),
            sheet: match (reply.get("sheet_file").and_then(Value::as_str), reply.get("sheet_html").and_then(Value::as_str)) {
                (Some(file), Some(page)) if !file.is_empty() && !file.contains(['/', '\\']) => Some((file.to_owned(), page.to_owned())),
                _ => None,
            },
            machine_folder: reply.get("machine_folder").and_then(Value::as_str).map(PathBuf::from).filter(|p| p.is_absolute()),
        })
    }

    /// The text as FCam writes it: the lines, each ended by a line feed.
    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }

    /// The program's ending without the dot (`ngc`), for the file dialog's filter.
    pub fn ending(&self) -> Option<&str> {
        Path::new(&self.name).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty())
    }

    pub fn freshness(&self, overview: Option<&crate::model::Overview>, plugin: Option<&str>) -> Freshness {
        let Some(source) = &self.source else { return Freshness::Unavailable };
        let Some(now) = overview.and_then(|o| Source::from_overview(o, &self.job, &self.setup, plugin)) else { return Freshness::Unavailable };
        if source == &now { Freshness::Current } else { Freshness::OutOfDate }
    }

    pub fn checked(&self) -> bool {
        self.check.as_ref().is_some_and(|(within, _)| *within)
    }
}

/// The read-back result as one line: within or not, the largest deviation and what is allowed.
fn check_line(readback: &Value) -> Option<(bool, String)> {
    let within = readback.get("within")?.as_bool()?;
    let deviation = readback.get("max_deviation").and_then(Value::as_f64);
    let allowed = readback.get("allowed").and_then(Value::as_f64);
    let numbers = match (deviation, allowed) {
        (Some(d), Some(a)) => t!(": largest deviation {deviation} mm (allowed {allowed} mm)", deviation = mm(d), allowed = mm(a)),
        _ => String::new(),
    };
    Some(if within {
        (true, t!("read back and compared with the toolpaths{numbers}", numbers = numbers))
    } else {
        (false, t!("differs from the toolpaths{numbers}: do not run it", numbers = numbers))
    })
}

/// A length with at most four decimals, without trailing zeros, with the window language's
/// decimal separator (the catalogs translate `"."`, German as `","`).
pub fn mm(v: f64) -> String {
    let text = format!("{v:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    text.replace('.', t!("."))
}

/// A duration as minutes and seconds.
pub fn duration(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    match (s / 60, s % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

/// Lines matching `query`, case-insensitively, with their zero-based numbers in the full program.
pub fn matching_lines<'a>(program: &'a Program, query: &str) -> Vec<(usize, &'a str)> {
    let needle = query.trim().to_lowercase();
    program
        .lines
        .iter()
        .enumerate()
        .filter(|(_, line)| needle.is_empty() || line.to_lowercase().contains(&needle))
        .map(|(n, line)| (n, line.as_str()))
        .collect()
}

/// Draws the program and returns the button clicked, if any.
/// `targets`: the machines with a whole program folder, `(name, folder)`, each a button.
pub fn show(
    ui: &mut egui::Ui,
    program: &Program,
    busy: bool,
    freshness: Freshness,
    query: &mut String,
    targets: &[(String, PathBuf)],
) -> Option<Click> {
    let mut click = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(match freshness {
            Freshness::Current => t!("Snapshot: current at last check"),
            Freshness::OutOfDate => t!("Snapshot: out of date — recalculate before machine output"),
            Freshness::Unavailable => t!("Snapshot: source unavailable — machine output disabled"),
        });
        ui.strong(t!("Program “{job}” · {setup}", job = program.job, setup = program.setup));
        ui.label(t!("{name} · {n} lines", name = program.name, n = program.lines.len()));
        if let Some(s) = program.seconds {
            ui.label(t!("· about {time}", time = duration(s)));
        }
    });
    ui.horizontal_wrapped(|ui| {
        match &program.written {
            Some(path) => ui.label(RichText::new(t!("written: {path}", path = path)).color(crate::style::OK)),
            None => ui.weak(t!("not saved")),
        };
        if let Some((ok, line)) = &program.check {
            let colour = if *ok { crate::style::OK } else { crate::style::ERROR };
            ui.label(RichText::new(line).color(colour));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(!busy && freshness != Freshness::Unavailable, |ui| {
            if ui.small_button(t!("Make again")).on_hover_text(t!("the program from the job as it is now")).clicked() {
                click = Some(Click::Again);
            }
            if ui
                .small_button(t!("Write into the cam folder"))
                .on_hover_text(t!("as cam/{name}, with the setup sheet beside it", name = program.name))
                .clicked()
            {
                click = Some(Click::Write);
            }
        });
        for (i, (machine, folder)) in targets.iter().enumerate() {
            let sheet = if program.sheet.is_some() { t!("with the setup sheet beside it") } else { t!("without a setup sheet") };
            let hover = t!(
                "recalculate and check current inputs before writing {path} (machine “{machine}”, {sheet})",
                path = folder.join(&program.name).display(),
                machine = machine,
                sheet = sheet
            );
            if ui
                .add_enabled(
                    !busy && freshness == Freshness::Current && program.checked(),
                    egui::Button::new(t!("Write to {machine}", machine = machine)),
                )
                .on_hover_text(hover)
                .clicked()
            {
                click = Some(Click::WriteTo(i));
            }
        }
        if ui
            .small_button(t!("Save snapshot as …"))
            .on_hover_text(t!("Save this snapshot unchanged; it may differ from the current design"))
            .clicked()
        {
            click = Some(Click::SaveAs);
        }
        if ui.small_button(t!("Copy")).on_hover_text(t!("the whole text to the clipboard")).clicked() {
            ui.ctx().copy_text(program.text());
        }
        if ui.small_button(t!("Close")).clicked() {
            click = Some(Click::Close);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(query).hint_text(t!("search the G-code, e.g. G83 or T2 …")).desired_width(260.0));
        if !query.trim().is_empty() && ui.small_button(t!("Clear")).clicked() {
            query.clear();
        }
    });
    ui.separator();
    let matching = matching_lines(program, query);
    if !query.trim().is_empty() {
        ui.weak(t!("{found} of {n} lines; the line numbers stay those of the whole program", found = matching.len(), n = program.lines.len()));
    }
    let row = ui.text_style_height(&TextStyle::Monospace);
    let digits = program.lines.len().max(1).to_string().len();
    egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, row, matching.len(), |ui, range| {
        for i in range {
            if let Some((number, line)) = matching.get(i).copied() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{:>digits$}", number + 1)).monospace().weak());
                    ui.label(RichText::new(line).monospace());
                });
            }
        }
    });
    click
}

/// The machines whose program folder is a whole path, `(name, folder)`, from the overview's
/// machine list (each machine's form keeps its `folder`); only the job's own machine when it has
/// one.
pub fn targets(machines: &[crate::model::MachineRow], job_machine: Option<&str>) -> Vec<(String, PathBuf)> {
    machines
        .iter()
        .filter(|m| job_machine.is_some_and(|j| j.eq_ignore_ascii_case(&m.name)))
        .filter_map(|m| {
            let folder = m.form.as_ref()?.get("folder")?.as_str()?;
            let path = PathBuf::from(folder);
            path.is_absolute().then(|| (m.name.clone(), path))
        })
        .collect()
}

/// Writes `program`'s text as its name into `folder`, and its setup sheet beside it when it has
/// one, making the folder when it is not there; says what it wrote.
pub fn write_to(program: &Program, folder: &Path) -> Result<String, String> {
    if program.source.is_none() || !program.checked() {
        return Err(t!("Machine output requires current inputs and a successful NC read-back").to_owned());
    }
    std::fs::create_dir_all(folder).map_err(|e| t!("folder {folder} not made: {e}", folder = folder.display(), e = e))?;
    let path = folder.join(&program.name);
    std::fs::write(&path, program.text()).map_err(|e| t!("not saved ({path}): {e}", path = path.display(), e = e))?;
    let Some((name, page)) = &program.sheet else { return Ok(path.display().to_string()) };
    let sheet = folder.join(name);
    std::fs::write(&sheet, page)
        .map_err(|e| t!("{path} written, the setup sheet not ({sheet}): {e}", path = path.display(), sheet = sheet.display(), e = e))?;
    Ok(t!("{path} with setup sheet", path = path.display()))
}

/// Asks where to save `program` and writes its text there; `Ok(None)` when the dialog was
/// cancelled.
pub fn save_as(program: &Program) -> Result<Option<PathBuf>, String> {
    let mut dialog = rfd::FileDialog::new().set_title(t!("Save program as")).set_file_name(&program.name);
    if let Some(ending) = program.ending() {
        dialog = dialog.add_filter(t!("Program (*.{ending})", ending = ending), &[ending]);
    }
    let Some(path) = dialog.add_filter(t!("All files"), &["*"]).save_file() else { return Ok(None) };
    std::fs::write(&path, program.text()).map_err(|e| t!("not saved ({path}): {e}", path = path.display(), e = e))?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests;
