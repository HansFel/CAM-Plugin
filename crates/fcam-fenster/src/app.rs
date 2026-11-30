//! The window: connection line, the tree of jobs (setups, operations, tools), the tool library
//! and the machines, a status line for the last action, and below the tree the toolpaths of the
//! setup whose t!("Show toolpaths") was clicked.

use crate::model::{
    Action, Job, MachineRow, Operation, Overview, Setup, ToolOwner, ToolRow, free_job_name, new_job_form, new_operation_form,
    new_operation_form_with, new_setup_form, new_tools, setup_tools, suits,
};
use crate::program::{self, Click, Program};
use crate::view::{self, ViewState};
use crate::worker::{self, PathsFor, Request, Update};
use eframe::egui::{self, RichText};

use crate::palette;
use crate::t;
use serde_json::json;
use std::sync::mpsc::{Receiver, Sender, channel};

pub struct FcamWindow {
    requests: Sender<Request>,
    updates: Receiver<Update>,
    overview: Option<Overview>,
    connection: String,
    connected: bool,
    message: Option<(bool, String)>,
    busy: bool,
    /// The row whose t!("Remove") was clicked once (an operation, a tool or a machine): the second
    /// click removes it.
    confirm_remove: Option<String>,
    on_top: bool,
    /// The setup whose toolpaths are shown below the tree.
    paths_for: Option<PathsFor>,
    view: ViewState,
    /// The program shown below the tree, made with t!("Show program") or written.
    program: Option<Program>,
    /// Case-insensitive search in the shown program; original line numbers stay visible.
    program_query: String,
    /// What is typed in the machines' name field.
    machine_name: String,
    /// The job whose name field is open for t!("Duplicate") or t!("Rename"), and what is typed there.
    job_name: Option<(String, String)>,
    /// The tool (its key as in [`FcamWindow::tool`]) whose "Nummer ändern" field is open, and
    /// what is typed there.
    renumber: Option<(String, String)>,
    /// The installed FCam plugin's version, once the app named it.
    plugin: Option<String>,
    /// The language chosen in the window: a code, or [`crate::i18n::AUTO`].
    language: String,
}

impl FcamWindow {
    /// `program`: the setup whose program is made and shown once connected.
    pub fn new(ctx: &egui::Context, port: Option<u16>, paths: Option<PathsFor>, program: Option<PathsFor>, language: String) -> FcamWindow {
        let (requests, requests_rx) = channel();
        let (updates_tx, updates) = channel();
        let again = requests.clone();
        let ctx = ctx.clone();
        if let Some(p) = &paths {
            let _ = requests.send(Request::ShowPaths(Some(p.clone())));
        }
        if let Some(p) = program {
            let _ = requests.send(Request::Act(Action::Show { job: p.job, setup: p.setup }));
        }
        std::thread::spawn(move || worker::run(port, requests_rx, again, updates_tx, move || ctx.request_repaint()));
        FcamWindow {
            requests,
            updates,
            overview: None,
            connection: t!("looking for SolidCraft …").to_owned(),
            connected: false,
            message: None,
            busy: false,
            confirm_remove: None,
            on_top: false,
            paths_for: paths,
            view: ViewState::default(),
            program: None,
            program_query: String::new(),
            machine_name: String::new(),
            job_name: None,
            renumber: None,
            plugin: None,
            language,
        }
    }

    fn take_updates(&mut self) {
        while let Ok(u) = self.updates.try_recv() {
            match u {
                Update::Connected(port) => {
                    self.connected = true;
                    self.connection = t!("connected to SolidCraft (port {port})", port = port);
                }
                Update::Disconnected(why) => {
                    self.connected = false;
                    self.connection = why;
                    self.overview = None;
                }
                Update::Data(o) => self.overview = Some(*o),
                Update::Message { ok, text } => self.message = Some((ok, text)),
                Update::Busy(b) => self.busy = b,
                Update::PathsOff => self.paths_for = None,
                Update::Simulation(enabled) => self.view.simulate = enabled,
                Update::Program(p) => {
                    self.program = Some(*p);
                    self.program_query.clear();
                }
                Update::Plugin(v) => self.plugin = v,
            }
        }
    }

    fn send(&mut self, action: Action) {
        self.confirm_remove = None;
        let _ = self.requests.send(Request::Act(action));
    }

    /// The window's language: "Automatic" (with the language it means now) or one of the
    /// catalogs; the choice is kept for the next start.
    fn language_choice(&mut self, ui: &mut egui::Ui) {
        let name = |code: &str| crate::i18n::languages().find(|(c, _)| *c == code).map_or(code.to_owned(), |(_, n)| n.to_owned());
        let auto = t!("Automatic ({language})", language = name(crate::i18n::automatic()));
        let shown = if self.language == crate::i18n::AUTO { auto.clone() } else { name(&self.language) };
        let mut chosen = None;
        egui::ComboBox::from_id_salt("sprache")
            .selected_text(format!("🌐 {shown}"))
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(self.language == crate::i18n::AUTO, &auto)
                    .on_hover_text(t!("SolidCraft's language; when it follows the system, the system's; else English"))
                    .clicked()
                {
                    chosen = Some(crate::i18n::AUTO.to_owned());
                }
                for (code, own) in crate::i18n::languages() {
                    if ui.selectable_label(self.language == code, own).clicked() {
                        chosen = Some(code.to_owned());
                    }
                }
            })
            .response
            .on_hover_text(t!("Language of the window"));
        if let Some(choice) = chosen.filter(|c| *c != self.language) {
            crate::i18n::apply(&choice);
            if let Err(e) = crate::i18n::save_choice(&choice) {
                self.message = Some((false, t!("language not saved: {e}", e = e)));
            }
            self.language = choice;
        }
    }

    /// Shows the toolpaths of `paths` below the tree from now on, or none.
    fn show_paths(&mut self, paths: Option<PathsFor>) {
        self.paths_for = paths.clone();
        let _ = self.requests.send(Request::ShowPaths(paths));
    }
}

impl eframe::App for FcamWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.take_updates();
        // The bars above and below the tree sit on the raised card tone, the tree on the panel's.
        let bar = egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(egui::Margin::symmetric(10, 6));
        egui::Panel::top("verbindung").frame(bar).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("FCam").family(egui::FontFamily::Name(crate::style::SEMIBOLD.into())).size(18.0));
                palette::status(ui, self.connected, &self.connection);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.busy {
                        ui.spinner();
                    }
                });
            });
            let fit = crate::version::fit(self.plugin.as_deref());
            let text = RichText::new(crate::version::line(self.plugin.as_deref())).small();
            match fit {
                crate::version::Fit::PluginOlder | crate::version::Fit::PluginNewer => {
                    ui.label(text.color(crate::style::WARN));
                }
                _ => {
                    ui.label(text.weak());
                }
            }
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(form) = self.overview.as_ref().map(new_job_form)
                    && ui
                        .add_enabled(self.connected && !self.busy, palette::primary(ui, t!("New job")))
                        .on_hover_text(t!("opens the setup form in SolidCraft for a new job with a free name"))
                        .clicked()
                {
                    self.send(Action::Edit { entry: "setup".into(), form });
                }
                if ui.add_enabled(self.connected, egui::Button::new(t!("Reload"))).clicked() {
                    let _ = self.requests.send(Request::Refresh);
                }
                ui.separator();
                self.language_choice(ui);
                if ui.checkbox(&mut self.on_top, t!("Always on top")).changed() {
                    let level = if self.on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                }
            });
        });
        egui::Panel::bottom("meldung").frame(bar).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| match &self.message {
                Some((true, text)) => {
                    palette::dot(ui, crate::style::OK);
                    ui.label(RichText::new(text).small());
                }
                Some((false, text)) => {
                    palette::dot(ui, crate::style::ERROR);
                    ui.label(RichText::new(text).small().color(crate::style::ERROR));
                }
                None => {
                    ui.label(
                        RichText::new(t!("“Change” opens the FCam form in SolidCraft; each change to a job is one step in the history (Undo)."))
                            .small()
                            .weak(),
                    );
                }
            });
        });
        if let Some(shown) = self.program.clone() {
            let mut click = None;
            let targets = self
                .overview
                .as_ref()
                .map(|o| {
                    // The machine the shown setup runs on: its own, else the job's.
                    let machine = o.jobs.iter().find(|j| j.name == shown.job).and_then(|j| {
                        let setup = j.setups.iter().find(|s| s.name == shown.setup);
                        setup.and_then(|s| s.runs_on.clone()).or_else(|| j.machine.clone())
                    });
                    program::targets(&o.machines.machines, machine.as_deref())
                })
                .unwrap_or_default();
            egui::Panel::bottom("programm").resizable(true).default_size(420.0).min_size(160.0).show(ui, |ui| {
                click = program::show(ui, &shown, self.busy, &mut self.program_query, &targets);
            });
            let (job, setup) = (shown.job.clone(), shown.setup.clone());
            match click {
                Some(Click::Again) => self.send(Action::Show { job, setup }),
                Some(Click::Write) => self.send(Action::Post { job, setup }),
                Some(Click::WriteTo(i)) => {
                    if let Some((_, folder)) = targets.get(i) {
                        self.message = Some(match program::write_to(&shown, folder) {
                            Ok(what) => (true, t!("program written: {what}", what = what)),
                            Err(e) => (false, e),
                        });
                    }
                }
                Some(Click::SaveAs) => match program::save_as(&shown) {
                    Ok(Some(path)) => self.message = Some((true, t!("program saved: {path}", path = path.display()))),
                    Ok(None) => {}
                    Err(e) => self.message = Some((false, e)),
                },
                Some(Click::Close) => {
                    self.program = None;
                    self.program_query.clear();
                }
                None => {}
            }
        }
        if self.paths_for.is_some() {
            let paths = self.overview.as_ref().and_then(|o| o.paths.clone());
            let mut close = false;
            egui::Panel::bottom("bahnen").resizable(true).default_size(520.0).min_size(200.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button(t!("Close toolpaths")).clicked() {
                        close = true;
                    }
                });
                if let Some(enabled) = view::show(ui, &mut self.view, paths.as_ref()) {
                    let _ = self.requests.send(Request::Simulate(enabled));
                }
            });
            if close {
                self.show_paths(None);
            }
        }
        egui::CentralPanel::default_margins().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let Some(overview) = self.overview.clone() else {
                    ui.weak(if self.connected { t!("loading …") } else { t!("Start SolidCraft with FCam 0.26 or newer.") });
                    return;
                };
                ui.add_enabled_ui(!self.busy, |ui| self.tree(ui, &overview));
            });
        });
    }
}

impl FcamWindow {
    fn tree(&mut self, ui: &mut egui::Ui, overview: &Overview) {
        if overview.jobs.is_empty() {
            ui.weak(t!("This design has no FCam job yet. Start with one click; the work zero and the stock follow in the SolidCraft form."));
            if ui.add(palette::primary(ui, t!("Create the first job"))).clicked() {
                self.send(Action::Edit { entry: "setup".into(), form: new_job_form(overview) });
            }
        }
        for job in &overview.jobs {
            self.job(ui, overview, job);
        }
        ui.add_space(6.0);
        let targets = ToolOwner::all(overview);
        palette::section(ui, palette::LIBRARY, false, |ui| {
            let title = palette::heading(t!("Tool library ({n})", n = overview.library.tools.len()));
            egui::CollapsingHeader::new(title).id_salt("bibliothek").show(ui, |ui| {
                if let Some(e) = &overview.library.error {
                    ui.colored_label(palette::REMOVE, t!("not readable: {e}", e = e));
                    return;
                }
                if ui
                    .add(palette::small_button(ui, t!("New tool"), palette::LIBRARY))
                    .on_hover_text(t!("opens the tool form in SolidCraft, for the library"))
                    .clicked()
                {
                    self.send(Action::Edit { entry: "tool".into(), form: json!({"ziel": "library"}) });
                }
                for t in &overview.library.tools {
                    self.tool(ui, &ToolOwner::Library, t, &targets, palette::LIBRARY);
                }
            });
        });
        palette::section(ui, palette::MACHINES, false, |ui| {
            let title = palette::heading(t!("Machines ({n})", n = overview.machines.machines.len()));
            egui::CollapsingHeader::new(title).id_salt("maschinen").show(ui, |ui| {
                if let Some(e) = &overview.machines.error {
                    ui.colored_label(palette::REMOVE, t!("not readable: {e}", e = e));
                    return;
                }
                self.machine_picker(ui, &overview.machines.machines);
                if overview.machines.machines.is_empty() {
                    ui.weak(t!("none"));
                }
                for m in &overview.machines.machines {
                    self.machine(ui, overview, m);
                }
            });
        });
    }

    /// One tool kept at `owner` (a job, a machine's tool set or the library), its number as a badge
    /// in `accent`, with t!("Copy to …") to each of `targets` but `owner`.
    fn tool(&mut self, ui: &mut egui::Ui, owner: &ToolOwner, t: &ToolRow, targets: &[ToolOwner], accent: egui::Color32) {
        ui.horizontal_wrapped(|ui| {
            palette::badge(ui, format!("T{}", t.number), accent);
            ui.label(t.line.strip_prefix(&format!("T{} ", t.number)).unwrap_or(&t.line));
            match &t.form {
                Some(form) => {
                    if ui
                        .add(palette::small_button(ui, t!("Change"), palette::CHANGE))
                        .on_hover_text(t!("opens the tool form in SolidCraft"))
                        .clicked()
                    {
                        self.send(Action::Edit { entry: "tool".into(), form: form.clone() });
                    }
                }
                None => {
                    ui.weak(t!("(kind not in the form)")).on_hover_text(t!("the form does not offer this kind of tool"));
                }
            }
            self.copy_menu(ui, t!("Copy to …"), owner, Some(t.number), targets);
            let key = format!("werkzeug/{}/{}", owner.label(), t.number);
            self.renumber_field(ui, owner, t.number, &key);
            let (action, hint) = match owner {
                ToolOwner::Job(job) => {
                    (Action::RemoveTool { job: Some(job.clone()), number: t.number }, t!("FCam refuses while an operation needs it"))
                }
                ToolOwner::Machine(machine) => (
                    Action::RemoveMachineTool { machine: machine.clone(), number: t.number },
                    t!("from the tool set; FCam refuses while an operation needs it"),
                ),
                ToolOwner::Library => (Action::RemoveTool { job: None, number: t.number }, t!("from the personal tool list")),
            };
            self.remove_button(ui, key, action, hint);
        });
    }

    /// t!("Renumber …") on tool `number` of `owner`: opens a field for the new number; FCam
    /// refuses a number taken there, and the operations with the tool follow.
    fn renumber_field(&mut self, ui: &mut egui::Ui, owner: &ToolOwner, number: u32, key: &str) {
        let mut send = None;
        match &mut self.renumber {
            Some((open, typed)) if open == key => {
                ui.label(t!("new number T"));
                ui.add(egui::TextEdit::singleline(typed).desired_width(48.0));
                let to = typed.trim().parse::<u32>().ok().filter(|n| (1..=9999).contains(n) && *n != number);
                let hover = match owner {
                    ToolOwner::Library => t!("only in the tool library; jobs keep their copies").to_owned(),
                    _ => t!("the operations with T{number} follow; the tool library stays as it is", number = number),
                };
                if ui.add_enabled(to.is_some(), palette::small_button(ui, t!("Renumber"), palette::CHANGE)).on_hover_text(hover).clicked()
                    && let Some(to) = to
                {
                    send = Some(Action::RenumberTool { owner: owner.clone(), from: number, to });
                }
                if ui.small_button(t!("Cancel")).clicked() {
                    self.renumber = None;
                }
            }
            _ => {
                if ui
                    .add(palette::small_button(ui, t!("Renumber …"), palette::CHANGE))
                    .on_hover_text(t!("gives the tool another number; the operations with it follow"))
                    .clicked()
                {
                    self.renumber = Some((key.to_owned(), String::new()));
                }
            }
        }
        if let Some(action) = send {
            self.renumber = None;
            self.send(action);
        }
    }

    /// A menu that copies the tools of `from` (or its tool `only`) to one of `targets`.
    fn copy_menu(&mut self, ui: &mut egui::Ui, title: &str, from: &ToolOwner, only: Option<u32>, targets: &[ToolOwner]) {
        let others: Vec<&ToolOwner> = targets.iter().filter(|t| *t != from).collect();
        if others.is_empty() {
            return;
        }
        let hover = match only {
            Some(n) => t!("replaces a T{n} there", n = n),
            None => t!("replaces the tools with the same numbers there").to_owned(),
        };
        ui.menu_button(title, |ui| {
            for to in others {
                if ui.button(to.label()).on_hover_text(&hover).clicked() {
                    self.send(Action::CopyTools { from: from.clone(), to: to.clone(), only });
                    ui.close();
                }
            }
        });
    }

    /// The name field: the machines there are as a list to pick from, those matching what is
    /// typed below it, and t!("New machine") opening the form with the typed name (or the machine of
    /// that name, when it is one).
    fn machine_picker(&mut self, ui: &mut egui::Ui, machines: &[MachineRow]) {
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("Name:"));
            ui.add(egui::TextEdit::singleline(&mut self.machine_name).hint_text(t!("choose one or type a new name")).desired_width(200.0));
            let mut picked = None;
            egui::ComboBox::from_id_salt("maschine-wahl").selected_text(t!("▼ existing")).show_ui(ui, |ui| {
                if machines.is_empty() {
                    ui.weak(t!("none yet"));
                }
                for m in machines {
                    if ui.selectable_label(false, &m.line).clicked() {
                        picked = Some(m.name.clone());
                    }
                }
            });
            if let Some(name) = picked {
                self.machine_name = name;
            }
            let (exact, _) = crate::model::machine_matches(machines, &self.machine_name);
            let label = if exact.is_some() { t!("Change machine") } else { t!("New machine") };
            let hover = match exact {
                Some(m) => t!("opens “{name}” in the machine form in SolidCraft", name = m.name),
                None => t!("opens the machine form in SolidCraft with this name").to_owned(),
            };
            if ui.add(palette::small_button(ui, label, palette::MACHINES)).on_hover_text(hover).clicked() {
                let form = crate::model::machine_form_for(machines, &self.machine_name);
                self.send(Action::Edit { entry: "machine".into(), form });
            }
        });
        let (exact, similar) = crate::model::machine_matches(machines, &self.machine_name);
        if exact.is_none() && !similar.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.weak(t!("Suggestions:"));
                let mut take = None;
                for m in similar {
                    if ui.small_button(&m.name).on_hover_text(&m.line).clicked() {
                        take = Some(m.name.clone());
                    }
                }
                if let Some(name) = take {
                    self.machine_name = name;
                }
            });
        }
    }

    fn machine(&mut self, ui: &mut egui::Ui, overview: &Overview, m: &MachineRow) {
        ui.horizontal_wrapped(|ui| {
            ui.label(&m.line);
            if let Some(form) = &m.form
                && ui
                    .add(palette::small_button(ui, t!("Change"), palette::CHANGE))
                    .on_hover_text(t!("opens the machine form in SolidCraft; a new name adds a new machine"))
                    .clicked()
            {
                self.send(Action::Edit { entry: "machine".into(), form: form.clone() });
            }
            // A copy takes the name typed above, when no machine has it.
            let name = self.machine_name.trim().to_owned();
            let free = !name.is_empty() && !overview.machines.machines.iter().any(|o| o.name.eq_ignore_ascii_case(&name));
            let label = if free { t!("Copy as “{name}”", name = name) } else { t!("Copy as …").to_owned() };
            if ui
                .add_enabled(free, palette::small_button(ui, &label, palette::MACHINES))
                .on_hover_text(t!("a new machine with the same values, tool set, folder and ending"))
                .on_disabled_hover_text(t!("type a new name at “Name:” above"))
                .clicked()
            {
                self.send(Action::CopyMachine { from: m.name.clone(), name });
            }
            self.remove_button(ui, format!("maschine/{}", m.name), Action::RemoveMachine { name: m.name.clone() }, t!("from the machine list"));
        });
        let owner = ToolOwner::Machine(m.name.clone());
        let targets = ToolOwner::all(overview);
        let title = palette::heading(t!("Tool set ({n})", n = m.tools.len()));
        egui::CollapsingHeader::new(title).id_salt(("werkzeugsatz", &m.name)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(palette::small_button(ui, t!("+ New tool"), palette::TOOLS))
                    .on_hover_text(t!("opens the tool form in SolidCraft, for this machine's tool set"))
                    .clicked()
                {
                    self.send(Action::Edit { entry: "tool".into(), form: json!({"ziel": "machine", "machine": m.name}) });
                }
                if !m.tools.is_empty() {
                    self.copy_menu(ui, t!("Copy the whole set to …"), &owner, None, &targets);
                }
            });
            if m.tools.is_empty() {
                ui.weak(t!("empty: setups on this machine cut with their job's tools"));
            }
            for t in &m.tools {
                self.tool(ui, &owner, t, &targets, palette::MACHINES);
            }
        });
    }

    /// t!("Remove"), and after a first click t!("Really remove?"), which sends `action`.
    fn remove_button(&mut self, ui: &mut egui::Ui, key: String, action: Action, hint: &str) {
        if self.confirm_remove.as_ref() == Some(&key) {
            if ui.add(palette::small_button(ui, t!("Really remove?"), palette::REMOVE)).clicked() {
                self.send(action);
            }
        } else if ui.small_button(RichText::new(t!("Remove")).color(palette::REMOVE)).on_hover_text(hint).clicked() {
            self.confirm_remove = Some(key);
        }
    }

    fn job(&mut self, ui: &mut egui::Ui, overview: &Overview, job: &Job) {
        palette::section(ui, palette::JOB, false, |ui| {
            let title = palette::heading(t!("Job “{name}”", name = job.name)).size(16.0);
            egui::CollapsingHeader::new(title).id_salt(("job", &job.name)).default_open(true).show(ui, |ui| {
                self.delete_job_button(ui, job);
                if job.error.is_none() {
                    self.job_name_row(ui, overview, job);
                }
                if let Some(e) = &job.error {
                    ui.colored_label(palette::REMOVE, e);
                    return;
                }
                self.job_machine(ui, overview, job);
                for setup in &job.setups {
                    self.setup(ui, overview, job, setup);
                }
                if ui
                    .add(palette::small_button(ui, t!("+ New setup"), palette::SETUP))
                    .on_hover_text(t!("with a free name and the control of the current setup"))
                    .clicked()
                {
                    self.send(Action::Edit { entry: "setup".into(), form: new_setup_form(job) });
                }
                palette::section(ui, palette::TOOLS, false, |ui| {
                    let title = palette::heading(t!("Tools of the job ({n})", n = job.tools.len()));
                    egui::CollapsingHeader::new(title).id_salt(("werkzeuge", &job.name)).show(ui, |ui| {
                        if ui
                            .add(palette::small_button(ui, t!("+ New tool"), palette::TOOLS))
                            .on_hover_text(t!("opens the tool form in SolidCraft, for this job"))
                            .clicked()
                        {
                            self.send(Action::Edit { entry: "tool".into(), form: json!({"job": job.name, "ziel": "job"}) });
                        }
                        let owner = ToolOwner::Job(job.name.clone());
                        let targets = ToolOwner::all(overview);
                        if !job.tools.is_empty() {
                            self.copy_menu(ui, t!("Copy all to …"), &owner, None, &targets);
                        }
                        ui.weak(t!("A setup on a machine takes that machine's tool set first, and these for the other numbers."));
                        for t in &job.tools {
                            self.tool(ui, &owner, t, &targets, palette::TOOLS);
                        }
                    });
                });
            });
        });
    }

    /// t!("Delete job"), and after a first click "Wirklich … löschen?", which deletes the whole job.
    /// The machine the job runs on, chosen from the machine list (or none).
    fn job_machine(&mut self, ui: &mut egui::Ui, overview: &Overview, job: &Job) {
        let machines = &overview.machines.machines;
        let mut chosen: Option<Option<String>> = None;
        let mut sends = Vec::new();
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("Machine:"));
            let shown = job.machine.clone().unwrap_or_else(|| t!("none").to_owned());
            egui::ComboBox::from_id_salt(("job-maschine", &job.name)).selected_text(shown).show_ui(ui, |ui| {
                if ui
                    .selectable_label(job.machine.is_none(), t!("none"))
                    .on_hover_text(t!("the job has no machine; each setup has its own control"))
                    .clicked()
                {
                    chosen = Some(None);
                }
                for m in machines {
                    let selected = job.machine.as_deref().is_some_and(|j| j.eq_ignore_ascii_case(&m.name));
                    if ui
                        .selectable_label(selected, &m.line)
                        .on_hover_text(t!("its control applies to every setup; each program is checked against it"))
                        .clicked()
                    {
                        chosen = Some(Some(m.name.clone()));
                    }
                }
                if machines.is_empty() {
                    ui.weak(t!("the machine list is empty: add one under “Machines” below"));
                }
            });
            if let Some(name) = &job.machine
                && !machines.iter().any(|m| m.name.eq_ignore_ascii_case(name))
            {
                ui.colored_label(palette::REMOVE, t!("is not in the machine list"));
            }
            if let Some(machine) = &job.machine {
                copy_machine_menu(ui, overview, job, None, machine, &mut sends);
            }
        });
        if let Some(machine) = chosen
            && machine != job.machine
        {
            self.send(Action::SetMachine { job: job.name.clone(), machine });
        }
        for action in sends {
            self.send(action);
        }
    }

    /// The machine the setup runs on: the job's, or one of the list chosen for this setup alone;
    /// and a menu that copies it to other setups and jobs.
    fn setup_machine(&mut self, ui: &mut egui::Ui, overview: &Overview, job: &Job, setup: &Setup) {
        let machines = &overview.machines.machines;
        let mut sends = Vec::new();
        let set = |machine: Option<String>| Action::SetSetupMachine { job: job.name.clone(), setup: setup.name.clone(), machine };
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("Machine:"));
            let follow = t!("as the job ({machine})", machine = job.machine.as_deref().unwrap_or(t!("none")));
            let shown = setup.machine.clone().unwrap_or_else(|| follow.clone());
            egui::ComboBox::from_id_salt(("aufspannung-maschine", &job.name, &setup.name)).selected_text(shown).show_ui(ui, |ui| {
                if ui
                    .selectable_label(setup.machine.is_none(), &follow)
                    .on_hover_text(t!("the job's machine; when the job changes it, this setup follows"))
                    .clicked()
                    && setup.machine.is_some()
                {
                    sends.push(set(None));
                }
                for m in machines {
                    let selected = setup.machine.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&m.name));
                    if ui
                        .selectable_label(selected, &m.line)
                        .on_hover_text(t!("for this setup only: its control and its tool set apply here"))
                        .clicked()
                        && !selected
                    {
                        sends.push(set(Some(m.name.clone())));
                    }
                }
            });
            if let Some(name) = &setup.machine
                && !machines.iter().any(|m| m.name.eq_ignore_ascii_case(name))
            {
                ui.colored_label(palette::REMOVE, t!("is not in the machine list"));
            }
            if let Some(machine) = setup.runs_on.as_ref().or(setup.machine.as_ref()) {
                copy_machine_menu(ui, overview, job, Some(setup), machine, &mut sends);
            }
        });
        for action in sends {
            self.send(action);
        }
    }

    /// t!("Duplicate / rename …"), which opens a name field (a free `<job> Kopie` to start with)
    /// with t!("Duplicate") (a copy of the whole job under that name) and t!("Rename").
    fn job_name_row(&mut self, ui: &mut egui::Ui, overview: &Overview, job: &Job) {
        let mut send = None;
        ui.horizontal_wrapped(|ui| match &mut self.job_name {
            Some((open, typed)) if *open == job.name => {
                ui.label(t!("New name:"));
                ui.add(egui::TextEdit::singleline(typed).desired_width(200.0));
                let name = typed.trim().to_owned();
                let taken = overview.jobs.iter().any(|j| j.name.eq_ignore_ascii_case(&name) && j.name != job.name);
                let fine = !name.is_empty() && !taken && name != job.name;
                if ui
                    .add_enabled(fine, palette::small_button(ui, t!("Duplicate"), palette::JOB))
                    .on_hover_text(t!("a new job with all setups, operations, tools and the machine"))
                    .clicked()
                {
                    send = Some(Action::CopyJob { job: job.name.clone(), name: name.clone() });
                }
                if ui.add_enabled(fine, palette::small_button(ui, t!("Rename"), palette::CHANGE)).clicked() {
                    send = Some(Action::RenameJob { job: job.name.clone(), name: name.clone() });
                }
                if taken {
                    ui.colored_label(palette::REMOVE, t!("a job has this name already"));
                }
                if ui.small_button(t!("Cancel")).clicked() {
                    self.job_name = None;
                }
            }
            _ => {
                if ui
                    .add(palette::small_button(ui, t!("Duplicate / rename …"), palette::JOB))
                    .on_hover_text(t!("opens a name field for a copy of the job or its new name"))
                    .clicked()
                {
                    self.job_name = Some((job.name.clone(), free_job_name(overview, &job.name)));
                }
            }
        });
        if let Some(action) = send {
            self.job_name = None;
            self.send(action);
        }
    }

    fn delete_job_button(&mut self, ui: &mut egui::Ui, job: &Job) {
        let key = format!("job/{}", job.name);
        ui.horizontal(|ui| {
            if self.confirm_remove.as_ref() == Some(&key) {
                if ui.add(palette::small_button(ui, &t!("Really delete job “{name}”?", name = job.name), palette::REMOVE)).clicked() {
                    self.send(Action::DeleteJob { job: job.name.clone() });
                }
                if ui.small_button(t!("Cancel")).clicked() {
                    self.confirm_remove = None;
                }
            } else if ui
                .add(palette::small_button(ui, t!("Delete job"), palette::REMOVE))
                .on_hover_text(t!("deletes the whole job with its setups, operations and tools from the design; Undo in SolidCraft brings it back"))
                .clicked()
            {
                self.confirm_remove = Some(key);
            }
        });
    }

    fn setup(&mut self, ui: &mut egui::Ui, overview: &Overview, job: &Job, setup: &Setup) {
        palette::section(ui, palette::SETUP, setup.current, |ui| {
            let title = if setup.current { t!("{name} (current)", name = setup.name) } else { setup.name.clone() };
            egui::CollapsingHeader::new(palette::heading(title)).id_salt(("setup", &job.name, &setup.name)).default_open(true).show(
                ui,
                |ui| {
                    for line in &setup.about {
                        ui.weak(line);
                    }
                    self.setup_machine(ui, overview, job, setup);
                    ui.horizontal_wrapped(|ui| {
                        if setup.form.is_object()
                            && ui
                                .add(palette::button(ui, t!("Change setup"), palette::CHANGE))
                                .on_hover_text(t!("fully filled in, in SolidCraft; the control and the work offset stay"))
                                .clicked()
                        {
                            self.send(Action::Edit { entry: "setup".into(), form: setup.form.clone() });
                        }
                        if !setup.current
                            && ui
                                .add(palette::button(ui, t!("Make current"), palette::SETUP))
                                .on_hover_text(t!("new operations go into this setup"))
                                .clicked()
                        {
                            self.send(Action::Current { job: job.name.clone(), setup: setup.name.clone() });
                        }
                        if setup.current {
                            self.new_operation_menu(ui, overview, job, setup);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        let can_post = setup.operations.iter().any(|o| !o.skip);
                        if ui
                            .add_enabled(can_post, palette::primary(ui, t!("Write program")))
                            .on_hover_text(t!("into the `cam` folder, under the job's name, with the setup sheet (FCam 0.29) beside it; also into the machine's own folder"))
                            .clicked()
                        {
                            self.send(Action::Post { job: job.name.clone(), setup: setup.name.clone() });
                        }
                        if ui
                            .add_enabled(can_post, palette::button(ui, t!("Show program"), palette::PROGRAM))
                            .on_hover_text(t!("this setup's G-code below in the window, without writing it; it can be saved there"))
                            .clicked()
                        {
                            self.send(Action::Show { job: job.name.clone(), setup: setup.name.clone() });
                        }
                        let this = PathsFor { job: job.name.clone(), setup: setup.name.clone() };
                        if self.paths_for.as_ref() == Some(&this) {
                            if ui.add(palette::button(ui, t!("Hide toolpaths"), palette::PROGRAM)).clicked() {
                                self.show_paths(None);
                            }
                        } else if ui
                            .add_enabled(can_post, palette::button(ui, t!("Show toolpaths"), palette::PROGRAM))
                            .on_hover_text(t!("this setup's planned toolpaths below in the window"))
                            .clicked()
                        {
                            self.show_paths(Some(this));
                        }
                    });
                    if setup.operations.is_empty() {
                        ui.weak(t!("no operations"));
                    }
                    let count = setup.operations.len();
                    for op in &setup.operations {
                        self.operation(ui, job, setup, op, count);
                    }
                },
            );
        });
    }
    /// The operation entries as one guided menu. New operations go only to the setup marked current.
    fn new_operation_menu(&mut self, ui: &mut egui::Ui, overview: &Overview, job: &Job, setup: &Setup) {
        let entries: [(&str, &str); 8] = [
            ("sketch", t!("Contour / pocket from a sketch or the model")),
            ("rect", t!("Rectangle: contour or pocket")),
            ("model-face", t!("Facing")),
            ("model-holes", t!("Holes from the model")),
            ("hole-pattern", t!("Hole pattern from points")),
            ("model-bore", t!("Helix, thread milling or tapping")),
            ("sketch-slot", t!("Slot from sketch curves")),
            ("sketch-edge", t!("Chamfer or engraving")),
        ];
        ui.menu_button(RichText::new(t!("+ New operation")).strong().color(crate::style::accent(ui)), |ui| {
            for (entry, label) in &entries {
                let (colour, _) = palette::operation(entry);
                let kinds = new_tools(overview, entry);
                if kinds.is_empty() {
                    // An older FCam names no tool kinds: the form chooses the tool.
                    if ui.button(RichText::new(format!("● {label}")).color(colour)).clicked() {
                        self.send(Action::Edit { entry: (*entry).into(), form: new_operation_form(job) });
                        ui.close();
                    }
                    continue;
                }
                ui.menu_button(RichText::new(format!("● {label}")).color(colour), |ui| {
                    ui.label(RichText::new(t!("Tool of the setup (machine, then job):")).small().weak());
                    let wanted: Vec<&str> = kinds.iter().map(|k| k.kind.as_str()).collect();
                    let mut any = false;
                    for t in setup_tools(job, setup) {
                        let fit = kinds.iter().find(|k| k.kind == t.kind);
                        any |= fit.is_some();
                        // "Aus Skizze" also takes its sketch from a list of the design's sketches.
                        if let Some(fit) = fit
                            && *entry == "sketch"
                            && !overview.sketches.is_empty()
                        {
                            ui.menu_button(&t.line, |ui| {
                                let form = new_operation_form_with(job, t.number, &fit.set);
                                if ui
                                    .button(t!("Choose curves or profiles in the form …"))
                                    .on_hover_text(t!("open contours: one curve is enough, “complete the contour” takes the connected ones along"))
                                    .clicked()
                                {
                                    self.send(Action::Edit { entry: (*entry).into(), form: form.clone() });
                                    ui.close();
                                }
                                ui.separator();
                                ui.label(RichText::new(t!("whole sketch:")).small().weak());
                                for s in &overview.sketches {
                                    let text =
                                        t!("{name} · {profiles} profiles · {curves} curves", name = s.name, profiles = s.profiles, curves = s.curves);
                                    if ui.button(text).on_hover_text(t!("every closed profile of this sketch")).clicked() {
                                        let mut form = form.clone();
                                        form["sketch"] = json!(s.name);
                                        self.send(Action::Edit { entry: (*entry).into(), form });
                                        ui.close();
                                    }
                                }
                            });
                            continue;
                        }
                        let row = ui.add_enabled(fit.is_some(), egui::Button::new(t.line.as_str()));
                        let row = row.on_disabled_hover_text(t!("does not fit: this needs {kinds}", kinds = wanted.join(t!(" or "))));
                        if let Some(fit) = fit
                            && row.clicked()
                        {
                            self.send(Action::Edit { entry: (*entry).into(), form: new_operation_form_with(job, t.number, &fit.set) });
                            ui.close();
                        }
                    }
                    if !any {
                        ui.colored_label(
                            palette::REMOVE,
                            t!("no fitting tool in the machine or the job; add one to the tool set or under “Tools of the job”"),
                        );
                    }
                    ui.separator();
                    if ui.button(t!("Choose the tool in the form …")).clicked() {
                        self.send(Action::Edit { entry: (*entry).into(), form: new_operation_form(job) });
                        ui.close();
                    }
                });
            }
        })
        .response
        .on_hover_text(t!("choose the operation and a fitting tool; the form opens in SolidCraft, and the operation goes into the current setup"));
    }

    /// The operation's tool as a list of the job's tools: those of a kind it cuts with can be
    /// chosen, the others are greyed. FCam checks that the operation plans with the chosen one.
    fn tool_choice(&mut self, ui: &mut egui::Ui, job: &Job, setup: &Setup, op: &Operation) {
        let tools = setup_tools(job, setup);
        let current = tools.iter().find(|t| u64::from(t.number) == op.tool);
        let shown = current.map_or_else(|| t!("T{number} – not in the job", number = op.tool), |t| t.line.clone());
        let mut chosen = None;
        egui::ComboBox::from_id_salt(("werkzeug", &job.name, &setup.name, op.number))
            .selected_text(shown)
            .truncate()
            .width(ui.available_width().clamp(160.0, 420.0))
            .show_ui(ui, |ui| {
                for t in tools {
                    let fits = suits(&op.kinds, &t.kind);
                    let selected = u64::from(t.number) == op.tool;
                    let row = ui.add_enabled(fits, egui::Button::selectable(selected, t.line.as_str()));
                    let row = row.on_disabled_hover_text(t!(
                        "does not fit: “{operation}” needs {kinds}",
                        operation = op.name,
                        kinds = op.kinds.join(t!(" or "))
                    ));
                    if row.clicked() && !selected {
                        chosen = Some(t.number);
                    }
                }
                if tools.is_empty() {
                    ui.weak(t!("neither the machine nor the job has tools"));
                }
            })
            .response
            .on_hover_text(t!("the operation's tool; greyed out: does not fit this operation"));
        if let Some(tool) = chosen {
            self.send(Action::SetTool { job: job.name.clone(), setup: setup.name.clone(), number: op.number, tool });
        }
    }

    fn operation(&mut self, ui: &mut egui::Ui, job: &Job, setup: &Setup, op: &Operation, count: usize) {
        let (j, s, n) = (job.name.clone(), setup.name.clone(), op.number);
        let (colour, kind) = palette::operation(&op.entry);
        ui.horizontal_wrapped(|ui| {
            palette::badge(ui, format!("{}", op.number), colour);
            palette::badge(ui, kind, colour);
            let mut text = RichText::new(&op.name).strong();
            if op.skip {
                text = text.strikethrough().weak();
            }
            ui.label(text).on_hover_text(if op.detail.is_empty() { op.name.clone() } else { op.detail.clone() });
        });
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            palette::badge(ui, t!("Tool"), palette::TOOLS);
            self.tool_choice(ui, job, setup, op);
        });
        if !op.detail.is_empty() {
            ui.weak(format!("    {}", op.detail));
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_space(12.0);
            if ui
                .add(palette::small_button(ui, t!("Change"), palette::CHANGE))
                .on_hover_text(t!("opens the operation in SolidCraft, making its setup current first"))
                .clicked()
            {
                // Only the app opens forms (`job kind edit` over the channel is refused as
                // interactive), so the window selects the owning setup and then opens the form;
                // FCam refuses the apply if the current setup changed meanwhile.
                if !setup.current {
                    self.send(Action::Current { job: j.clone(), setup: s.clone() });
                }
                self.send(Action::Edit { entry: op.entry.clone(), form: op.form.clone() });
            }
            let (label, hint) =
                if op.skip { (t!("Include"), t!("back into the program")) } else { (t!("Skip"), t!("stays in the job, but not in the program")) };
            if ui.add(palette::small_button(ui, label, palette::ORDER)).on_hover_text(hint).clicked() {
                self.send(Action::Skip { job: j.clone(), setup: s.clone(), number: n, skip: !op.skip });
            }
            if ui.add_enabled(n > 1, palette::small_button(ui, t!("earlier"), palette::ORDER)).on_hover_text(t!("one place earlier")).clicked() {
                self.send(Action::Move { job: j.clone(), setup: s.clone(), number: n, to: n - 1 });
            }
            if ui.add_enabled(n < count, palette::small_button(ui, t!("later"), palette::ORDER)).on_hover_text(t!("one place later")).clicked() {
                self.send(Action::Move { job: j.clone(), setup: s.clone(), number: n, to: n + 1 });
            }
            let key = format!("bearbeitung/{j}/{s}/{n}");
            self.remove_button(ui, key, Action::Remove { job: j.clone(), setup: s.clone(), number: n }, t!("from the setup"));
        });
        ui.add_space(4.0);
    }
}

/// t!("Copy to …") for `machine`, the machine of `job` (or of its `setup`): into the job's other
/// setups, as another job's machine, or into a setup of another job, each as an action in `sends`.
fn copy_machine_menu(ui: &mut egui::Ui, overview: &Overview, job: &Job, setup: Option<&Setup>, machine: &str, sends: &mut Vec<Action>) {
    let to_setup = |job: &Job, s: &Setup| Action::SetSetupMachine { job: job.name.clone(), setup: s.name.clone(), machine: Some(machine.to_owned()) };
    let to_job = |job: &Job| Action::SetMachine { job: job.name.clone(), machine: Some(machine.to_owned()) };
    ui.menu_button(t!("Copy to …"), |ui| {
        let siblings: Vec<&Setup> = job.setups.iter().filter(|s| setup.is_none_or(|own| own.name != s.name)).collect();
        if !siblings.is_empty() {
            let all = if setup.is_some() { t!("every other setup of this job") } else { t!("fixed into every setup of this job") };
            if ui.button(all).on_hover_text(t!("as the setup's own machine: it stays when the job changes its machine")).clicked() {
                sends.extend(siblings.iter().map(|s| to_setup(job, s)));
                ui.close();
            }
            for s in &siblings {
                if ui.button(t!("Setup “{name}”", name = s.name)).clicked() {
                    sends.push(to_setup(job, s));
                    ui.close();
                }
            }
            ui.separator();
        }
        if setup.is_some()
            && ui
                .button(t!("as the machine of job “{name}”", name = job.name))
                .on_hover_text(t!("setups without a machine of their own follow it"))
                .clicked()
        {
            sends.push(to_job(job));
            ui.close();
        }
        let others: Vec<&Job> = overview.jobs.iter().filter(|j| j.error.is_none() && j.name != job.name).collect();
        if others.len() > 1 && ui.button(t!("as the machine of every other job")).clicked() {
            sends.extend(others.iter().map(|j| to_job(j)));
            ui.close();
        }
        for other in others {
            ui.menu_button(t!("Job “{name}”", name = other.name), |ui| {
                if ui.button(t!("as the job's machine")).on_hover_text(t!("its setups without a machine of their own follow it")).clicked() {
                    sends.push(to_job(other));
                    ui.close();
                }
                for s in &other.setups {
                    if ui.button(t!("Setup “{name}”", name = s.name)).clicked() {
                        sends.push(to_setup(other, s));
                        ui.close();
                    }
                }
            });
        }
    });
}
