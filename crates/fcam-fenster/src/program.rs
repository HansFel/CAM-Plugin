//! The G-code program of one setup, shown below the tree: FCam's posted program as it would be
//! written (`job kind post`, `save: false`) or as it was written, with how it read back against
//! its toolpaths, and saved into the `cam` folder (through FCam) or anywhere (a file dialog).

use eframe::egui::{self, Color32, RichText, TextStyle};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A posted program as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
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
}

/// The read-back result as one line: within or not, the largest deviation and what is allowed.
fn check_line(readback: &Value) -> Option<(bool, String)> {
    let within = readback.get("within")?.as_bool()?;
    let deviation = readback.get("max_deviation").and_then(Value::as_f64);
    let allowed = readback.get("allowed").and_then(Value::as_f64);
    let numbers = match (deviation, allowed) {
        (Some(d), Some(a)) => format!(": größte Abweichung {} mm (erlaubt {} mm)", mm(d), mm(a)),
        _ => String::new(),
    };
    Some(if within {
        (true, format!("zurückgelesen und mit den Bahnen verglichen{numbers}"))
    } else {
        (false, format!("weicht von den Bahnen ab{numbers}: nicht fahren"))
    })
}

/// A length in German spelling, at most four decimals, without trailing zeros.
pub fn mm(v: f64) -> String {
    let text = format!("{v:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    text.replace('.', ",")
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
pub fn show(ui: &mut egui::Ui, program: &Program, busy: bool, query: &mut String, targets: &[(String, PathBuf)]) -> Option<Click> {
    let mut click = None;
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("Programm „{}“ · {}", program.job, program.setup));
        ui.label(format!("{} · {} Zeilen", program.name, program.lines.len()));
        if let Some(s) = program.seconds {
            ui.label(format!("· etwa {}", duration(s)));
        }
    });
    ui.horizontal_wrapped(|ui| {
        match &program.written {
            Some(path) => ui.label(RichText::new(format!("geschrieben: {path}")).color(Color32::from_rgb(60, 150, 80))),
            None => ui.weak("nicht gespeichert"),
        };
        if let Some((ok, line)) = &program.check {
            let colour = if *ok { Color32::from_rgb(60, 150, 80) } else { Color32::from_rgb(200, 70, 50) };
            ui.label(RichText::new(line).color(colour));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            if ui.small_button("Neu erzeugen").on_hover_text("das Programm aus dem Job, wie er jetzt ist").clicked() {
                click = Some(Click::Again);
            }
            if ui.small_button("In cam-Ordner schreiben").on_hover_text(format!("als cam/{}, mit dem Einrichteblatt daneben", program.name)).clicked()
            {
                click = Some(Click::Write);
            }
        });
        for (i, (machine, folder)) in targets.iter().enumerate() {
            let sheet = if program.sheet.is_some() { "mit dem Einrichteblatt daneben" } else { "ohne Einrichteblatt" };
            let hover = format!("genau diesen Text als {} (Maschine „{machine}“, {sheet})", folder.join(&program.name).display());
            if ui.small_button(format!("Nach {machine} schreiben")).on_hover_text(hover).clicked() {
                click = Some(Click::WriteTo(i));
            }
        }
        if ui.small_button("Speichern unter …").on_hover_text("genau diesen Text in eine Datei deiner Wahl").clicked() {
            click = Some(Click::SaveAs);
        }
        if ui.small_button("Kopieren").on_hover_text("den ganzen Text in die Zwischenablage").clicked() {
            ui.ctx().copy_text(program.text());
        }
        if ui.small_button("Schließen").clicked() {
            click = Some(Click::Close);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(query).hint_text("G-Code suchen, z. B. G83 oder T2 …").desired_width(260.0));
        if !query.trim().is_empty() && ui.small_button("Leeren").clicked() {
            query.clear();
        }
    });
    ui.separator();
    let matching = matching_lines(program, query);
    if !query.trim().is_empty() {
        ui.weak(format!("{} von {} Zeilen; die Zeilennummern bleiben die des vollständigen Programms", matching.len(), program.lines.len()));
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
        .filter(|m| job_machine.is_none_or(|j| j.eq_ignore_ascii_case(&m.name)))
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
    std::fs::create_dir_all(folder).map_err(|e| format!("Ordner {} nicht angelegt: {e}", folder.display()))?;
    let path = folder.join(&program.name);
    std::fs::write(&path, program.text()).map_err(|e| format!("nicht gespeichert ({}): {e}", path.display()))?;
    let Some((name, page)) = &program.sheet else { return Ok(path.display().to_string()) };
    let sheet = folder.join(name);
    std::fs::write(&sheet, page).map_err(|e| format!("{} geschrieben, das Einrichteblatt nicht ({}): {e}", path.display(), sheet.display()))?;
    Ok(format!("{} mit Einrichteblatt", path.display()))
}

/// Asks where to save `program` and writes its text there; `Ok(None)` when the dialog was
/// cancelled.
pub fn save_as(program: &Program) -> Result<Option<PathBuf>, String> {
    let mut dialog = rfd::FileDialog::new().set_title("Programm speichern unter").set_file_name(&program.name);
    if let Some(ending) = program.ending() {
        dialog = dialog.add_filter(format!("Programm (*.{ending})"), &[ending]);
    }
    let Some(path) = dialog.add_filter("Alle Dateien", &["*"]).save_file() else { return Ok(None) };
    std::fs::write(&path, program.text()).map_err(|e| format!("nicht gespeichert ({}): {e}", path.display()))?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests;
