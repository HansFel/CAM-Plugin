//! The window: connection line, the toolpaths of the setup whose "Show toolpaths" was clicked
//! over the whole middle, the job list (the tree of jobs, setups, operations and tools, the tool
//! library and the machines) docked beside it or as a window of its own over it (see
//! [`crate::layout`]), the program beside the view, and a status line for the last action.

use crate::layout::{ListLayout, Place};
use crate::model::{
    Action, InJob, Job, MachineRow, Operation, Overview, Setup, ToolOwner, ToolRow, current_job, free_job_name, from_library, in_job, new_job_form,
    new_operation_form, new_operation_form_with, new_setup_form, new_tool_form, new_tools, setup_tools, suits,
};
use crate::program::{self, Click, Program};
use crate::view::{self, ViewState};
use crate::worker::{self, PathsFor, Request, Update};
use eframe::egui::{self, RichText};

use crate::palette;
use crate::t;
use serde_json::json;
use std::sync::mpsc::{Receiver, Sender, channel};

/// The settings key that keeps whether the tool window is open.
const TOOLS_KEY: &str = "tools_window";

pub struct FcamWindow {
    requests: Sender<Request>,
    updates: Receiver<Update>,
    overview: Option<Overview>,
    source_available: bool,
    startup_program: Option<PathsFor>,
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
    /// The toolpaths follow the active setup of the current job (the default); choosing or
    /// closing toolpaths by hand turns this off.
    follow: bool,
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
    /// Where the job list sits beside the toolpath view, and whether it is shown.
    list: ListLayout,
    /// Whether the tool window is open (kept as [`TOOLS_KEY`]), what is searched there, and the
    /// job chosen there to bring tools into (none: the one with the current setup).
    tools_open: bool,
    tool_query: String,
    tool_target: Option<String>,
    /// The language chosen in the window: a code, or [`crate::i18n::AUTO`].
    language: String,
    /// When "Start SolidCraft" was clicked, until the window is connected.
    starting: Option<std::time::Instant>,
    /// The SolidCraft "Start SolidCraft" starts, looked for once while not connected.
    found: Option<Option<crate::launch::Found>>,
}

/// How long "Start SolidCraft" waits for the app before it can be clicked again.
const START_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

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
        std::thread::spawn(move || worker::run(port, requests_rx, again, updates_tx, move || ctx.request_repaint()));
        FcamWindow {
            requests,
            updates,
            overview: None,
            source_available: false,
            startup_program: program,
            connection: t!("looking for SolidCraft …").to_owned(),
            connected: false,
            message: None,
            busy: false,
            confirm_remove: None,
            on_top: false,
            follow: paths.is_none(),
            paths_for: paths,
            view: ViewState::default(),
            program: None,
            program_query: String::new(),
            machine_name: String::new(),
            job_name: None,
            renumber: None,
            plugin: None,
            list: ListLayout::saved(),
            tools_open: crate::i18n::saved_setting(TOOLS_KEY).as_deref() == Some("yes"),
            tool_query: String::new(),
            tool_target: None,
            language,
            starting: None,
            found: None,
        }
    }

    fn take_updates(&mut self) {
        while let Ok(u) = self.updates.try_recv() {
            match u {
                Update::Connected(port) => {
                    self.connected = true;
                    self.starting = None;
                    self.found = None;
                    self.connection = t!("connected to SolidCraft (port {port})", port = port);
                }
                Update::Disconnected(why) => {
                    self.source_available = false;
                    self.connected = false;
                    self.connection = why;
                    self.overview = None;
                }
                Update::Data(o) => {
                    self.source_available = true;
                    self.overview = Some(*o);
                    self.follow_active();
                    if let Some(p) = self.startup_program.take() {
                        self.send(Action::Show { job: p.job, setup: p.setup });
                    }
                }
                Update::SourceUnavailable => self.source_available = false,
                Update::Message { ok, text } => self.message = Some((ok, text)),
                Update::Busy(b) => self.busy = b,
                Update::PathsOff => {
                    self.paths_for = None;
                    self.follow = false;
                }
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
        let expected = self.overview.as_ref().and_then(|o| o.design.clone());
        let _ = self.requests.send(Request::Act { action, expected });
    }

    /// Actions one after the other, each only when the one before went through.
    fn send_chain(&mut self, actions: Vec<Action>) {
        self.confirm_remove = None;
        let _ = self.requests.send(Request::Chain(actions));
    }

    /// "Start SolidCraft" (the newest SolidCraft on the system) while no app is connected, "Open
    /// design …", and "…" to choose the program by hand. Until the app answers, the buttons wait.
    fn start_buttons(&mut self, ui: &mut egui::Ui) {
        if self.connected {
            return;
        }
        let waiting = self.starting.is_some_and(|t| t.elapsed() < START_WAIT);
        if waiting {
            ui.add_enabled(false, egui::Button::new(t!("SolidCraft is starting …")));
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            return;
        }
        let found = self.found.get_or_insert_with(crate::launch::find).clone();
        let hint = match &found {
            Some(f) => t!(
                "starts SolidCraft {version} ({path}); the window connects as soon as it is open",
                version = f.version.as_deref().unwrap_or("?"),
                path = f.path.display()
            ),
            None => t!("no SolidCraft found on this computer: asks where solidcraft.exe is").to_owned(),
        };
        if ui.add(palette::primary(ui, t!("Start SolidCraft"))).on_hover_text(hint).clicked() {
            self.start_new();
        }
        if ui.button(t!("Open design …")).on_hover_text(t!("starts SolidCraft with a design (.sc) chosen here")).clicked() {
            self.open_design();
        }
        if ui.button("…").on_hover_text(t!("choose which SolidCraft program (solidcraft.exe) to start")).clicked() {
            self.choose_solidcraft();
        }
    }

    /// The program to start: the newest SolidCraft found on the system, else the one asked for.
    fn program(&mut self) -> Option<std::path::PathBuf> {
        let found = crate::launch::find();
        self.found = Some(found.clone());
        found.map(|f| f.path).or_else(|| self.ask_program())
    }

    /// Start SolidCraft: the program found, else the one asked for (and kept).
    fn start_new(&mut self) {
        if let Some(exe) = self.program() {
            self.start_solidcraft(&exe, None);
        }
    }

    /// Asks for a design, then starts SolidCraft with it (asking for the program first when
    /// none is found).
    fn open_design(&mut self) {
        let Some(design) = crate::launch::choose_design() else { return };
        if let Some(dir) = design.parent() {
            let _ = crate::i18n::save_setting(crate::launch::DESIGN_DIR, &dir.to_string_lossy());
        }
        if let Some(exe) = self.program() {
            self.start_solidcraft(&exe, Some(&design));
        }
    }

    /// Asks for the SolidCraft program, keeps the choice and starts it.
    fn choose_solidcraft(&mut self) {
        if let Some(exe) = self.ask_program() {
            self.start_solidcraft(&exe, None);
        }
    }

    /// Asks for the SolidCraft program and keeps it among those the next search looks at.
    fn ask_program(&mut self) -> Option<std::path::PathBuf> {
        let exe = crate::launch::choose()?;
        if let Err(e) = crate::i18n::save_setting(crate::launch::SETTING, &exe.to_string_lossy()) {
            self.message = Some((false, t!("choice not saved: {e}", e = e)));
        }
        self.found = None;
        Some(exe)
    }

    fn start_solidcraft(&mut self, exe: &std::path::Path, design: Option<&std::path::Path>) {
        match crate::launch::start(exe, design) {
            Ok(()) => {
                self.starting = Some(std::time::Instant::now());
                self.message = Some((true, t!("SolidCraft started: {path}", path = exe.display())));
            }
            Err(e) => self.message = Some((false, e)),
        }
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

    /// With `follow` on, shows the toolpaths of the active setup (none when it has nothing to cut).
    fn follow_active(&mut self) {
        if !self.follow {
            return;
        }
        let active = self.overview.as_ref().and_then(crate::model::active_setup).map(|(job, setup)| PathsFor { job, setup });
        if active != self.paths_for {
            self.show_paths(active);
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
                self.start_buttons(ui);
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
                if self.list.controls(ui) {
                    self.keep_layout();
                }
                if ui.selectable_label(self.tools_open, t!("Tools")).on_hover_text(t!("the tool library in a window of its own")).clicked() {
                    self.toggle_tools();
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
            // Beside the view, on the side the list does not take when it is docked right.
            let side =
                if self.list.shown && self.list.place == Place::Right { egui::Panel::left("programm") } else { egui::Panel::right("programm") };
            side.resizable(true).default_size(440.0).min_size(240.0).show(ui, |ui| {
                let freshness = shown.freshness(self.overview.as_ref().filter(|_| self.connected && self.source_available), self.plugin.as_deref());
                click = program::show(ui, &shown, self.busy, freshness, &mut self.program_query, &targets);
            });
            match click {
                Some(Click::Again) => {
                    let _ =
                        self.requests.send(Request::Program { snapshot: Box::new(shown.clone()), destination: worker::ProgramDestination::Preview });
                }
                Some(Click::Write) => {
                    let _ = self.requests.send(Request::Program { snapshot: Box::new(shown.clone()), destination: worker::ProgramDestination::Cam });
                }
                Some(Click::WriteTo(i)) => {
                    if let Some((name, folder)) = targets.get(i) {
                        let _ = self.requests.send(Request::Program {
                            snapshot: Box::new(shown.clone()),
                            destination: worker::ProgramDestination::Machine { name: name.clone(), folder: folder.clone() },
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
        // The job list beside the view, docked or as a window of its own over it.
        if self.list.shown {
            match self.list.place {
                Place::Left | Place::Right => {
                    let panel = if self.list.place == Place::Left { egui::Panel::left("liste") } else { egui::Panel::right("liste") };
                    panel.resizable(true).default_size(420.0).min_size(260.0).show(ui, |ui| self.list_contents(ui));
                }
                Place::Floating => {
                    let mut open = true;
                    let screen = ui.ctx().content_rect();
                    egui::Window::new(t!("Jobs"))
                        .id(egui::Id::unique("liste_fenster"))
                        .open(&mut open)
                        .collapsible(true)
                        .resizable(true)
                        .default_pos(screen.left_top() + egui::vec2(16.0, 110.0))
                        .default_size([420.0, (screen.height() - 200.0).max(240.0)])
                        .show(ui.ctx(), |ui| self.list_contents(ui));
                    if !open {
                        self.list.shown = false;
                        self.keep_layout();
                    }
                }
            }
        }
        // The middle: the toolpaths of the chosen setup, over the whole free area.
        let mut close = false;
        egui::CentralPanel::default_margins().show(ui, |ui| {
            let mut follow = self.follow;
            ui.horizontal(|ui| {
                ui.checkbox(&mut follow, t!("Follow the active setup"))
                    .on_hover_text(t!("show the toolpaths of the setup being worked on; choosing toolpaths in the list turns this off"));
                if self.paths_for.is_some() && ui.small_button(t!("Close toolpaths")).clicked() {
                    close = true;
                }
            });
            if follow != self.follow {
                self.follow = follow;
                self.follow_active();
            }
            if self.paths_for.is_some() {
                let paths = self.overview.as_ref().and_then(|o| o.paths.clone());
                if let Some(enabled) = view::show(ui, &mut self.view, paths.as_ref()) {
                    let _ = self.requests.send(Request::Simulate(enabled));
                }
            } else {
                ui.centered_and_justified(|ui| {
                    ui.weak(t!("No toolpaths shown. The active setup has nothing to cut yet, or click “Show toolpaths” on a setup in the job list."));
                });
            }
        });
        if close {
            self.follow = false;
            self.show_paths(None);
        }
        let ctx = ui.ctx().clone();
        self.tool_window(&ctx);
    }
}

impl FcamWindow {
    /// The job list: the tree of jobs, setups, operations and tools, scrolling.
    fn list_contents(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let Some(overview) = self.overview.clone() else {
                ui.weak(if self.connected { t!("loading …") } else { t!("Start SolidCraft with FCam 0.26 or newer.") });
                return;
            };
            ui.add_enabled_ui(!self.busy, |ui| self.tree(ui, &overview));
        });
    }

    /// Opens or closes the tool window, kept for the next start.
    fn toggle_tools(&mut self) {
        self.tools_open = !self.tools_open;
        if let Err(e) = crate::i18n::save_setting(TOOLS_KEY, if self.tools_open { "yes" } else { "no" }) {
            self.message = Some((false, t!("layout not saved: {e}", e = e)));
        }
    }

    /// The tool library in a window of its own: movable, resizable, folded up with its title bar.
    /// Above the list the job a tool goes into (by default the one with the current setup); each
    /// tool says whether that job has it and brings it there with one click.
    fn tool_window(&mut self, ctx: &egui::Context) {
        if !self.tools_open {
            return;
        }
        let mut open = true;
        let screen = ctx.content_rect();
        egui::Window::new(t!("Tool library"))
            .id(egui::Id::unique("werkzeug_fenster"))
            .open(&mut open)
            .collapsible(true)
            .resizable(true)
            .default_pos(egui::pos2((screen.right() - 580.0).max(screen.left()), screen.top() + 110.0))
            .default_size([560.0, (screen.height() - 220.0).max(240.0)])
            .show(ctx, |ui| {
                let Some(overview) = self.overview.clone() else {
                    ui.weak(if self.connected { t!("loading …") } else { t!("Start SolidCraft with FCam 0.26 or newer.") });
                    return;
                };
                ui.add_enabled_ui(!self.busy, |ui| self.tool_window_contents(ui, &overview));
            });
        if !open {
            self.toggle_tools();
        }
    }

    fn tool_window_contents(&mut self, ui: &mut egui::Ui, overview: &Overview) {
        if let Some(e) = &overview.library.error {
            ui.colored_label(palette::REMOVE, t!("not readable: {e}", e = e));
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(palette::primary(ui, t!("+ New tool")))
                .on_hover_text(t!("opens the tool form in SolidCraft for a new tool of the library, with the lowest free number"))
                .clicked()
            {
                self.send(Action::Edit { entry: "tool".into(), form: new_tool_form(&overview.library.tools, json!({"ziel": "library"})) });
            }
            ui.add(egui::TextEdit::singleline(&mut self.tool_query).hint_text(t!("search")).desired_width(160.0));
        });
        // The job tools go into: the one chosen here while it exists, else the current one.
        let jobs: Vec<&Job> = overview.jobs.iter().filter(|j| j.error.is_none()).collect();
        let target = self.tool_target.as_ref().and_then(|name| jobs.iter().copied().find(|j| &j.name == name)).or_else(|| current_job(overview));
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("Into job:"));
            let shown = target.map_or_else(|| t!("none").to_owned(), |j| j.name.clone());
            egui::ComboBox::from_id_salt("werkzeug_ziel").selected_text(shown).show_ui(ui, |ui| {
                for j in &jobs {
                    if ui.selectable_label(target.is_some_and(|t| t.name == j.name), &j.name).clicked() {
                        self.tool_target = Some(j.name.clone());
                    }
                }
                if jobs.is_empty() {
                    ui.weak(t!("no job yet"));
                }
            });
        });
        ui.separator();
        let query = self.tool_query.trim().to_lowercase();
        let targets = ToolOwner::all(overview);
        let into = target.map(|j| (j, overview.machines.machines.as_slice()));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut shown = 0;
            for t in overview.library.tools.iter().filter(|t| query.is_empty() || t.line.to_lowercase().contains(&query)) {
                self.tool(ui, &ToolOwner::Library, t, &targets, palette::LIBRARY, into);
                shown += 1;
            }
            if shown == 0 {
                ui.weak(if overview.library.tools.is_empty() { t!("the library has no tools yet") } else { t!("no tool matches") });
            }
        });
    }

    /// Keeps the list's layout for the next start; a failure is shown in the status line.
    fn keep_layout(&mut self) {
        if let Err(e) = self.list.save() {
            self.message = Some((false, t!("layout not saved: {e}", e = e)));
        }
    }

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
        // The library has its own window; here only a way there.
        palette::section(ui, palette::LIBRARY, false, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(palette::heading(t!("Tool library ({n})", n = overview.library.tools.len())));
                let label = if self.tools_open { t!("Close tool window") } else { t!("Open tool window") };
                if ui
                    .add(palette::small_button(ui, label, palette::LIBRARY))
                    .on_hover_text(t!("the tool library in a window of its own, with a button that brings a tool into a job"))
                    .clicked()
                {
                    self.toggle_tools();
                }
                if overview.library.error.is_none()
                    && ui
                        .add(palette::small_button(ui, t!("+ New tool"), palette::LIBRARY))
                        .on_hover_text(t!("opens the tool form in SolidCraft for a new tool of the library, with the lowest free number"))
                        .clicked()
                {
                    self.send(Action::Edit { entry: "tool".into(), form: new_tool_form(&overview.library.tools, json!({"ziel": "library"})) });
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
    /// in `accent`, with t!("Copy to …") to each of `targets` but `owner`. With `into` (a library
    /// tool in the tool window): how it stands in that job, and a button that brings it there.
    fn tool(
        &mut self,
        ui: &mut egui::Ui,
        owner: &ToolOwner,
        t: &ToolRow,
        targets: &[ToolOwner],
        accent: egui::Color32,
        into: Option<(&Job, &[MachineRow])>,
    ) {
        ui.horizontal_wrapped(|ui| {
            palette::badge(ui, format!("T{}", t.number), accent);
            ui.label(t.line.strip_prefix(&format!("T{} ", t.number)).unwrap_or(&t.line));
            if let Some((job, machines)) = into {
                let bring = bring_tool(job, t.number);
                match in_job(t, job, machines) {
                    InJob::Missing => {
                        if ui
                            .add(palette::small_button(ui, t!("+ into the job"), palette::TOOLS))
                            .on_hover_text(t!("copies T{n} into job “{job}”; its operations can cut with it then", n = t.number, job = job.name))
                            .clicked()
                        {
                            self.send(bring);
                        }
                    }
                    InJob::Same => {
                        palette::dot(ui, crate::style::OK);
                        ui.weak(t!("in the job"));
                    }
                    InJob::InMachine(machine) => {
                        palette::dot(ui, crate::style::OK);
                        ui.weak(t!("in machine “{machine}”", machine = machine))
                            .on_hover_text(t!("the job runs on this machine; its setups take the tool from the machine's tool set"));
                    }
                    InJob::Taken(line) => {
                        ui.colored_label(crate::style::WARN, t!("in the job: {line}", line = line));
                        if ui
                            .add(palette::small_button(ui, t!("Replace"), palette::REMOVE))
                            .on_hover_text(t!(
                                "puts this tool in place of T{n} in job “{job}”; operations with T{n} then cut with it",
                                n = t.number,
                                job = job.name
                            ))
                            .clicked()
                        {
                            self.send(bring);
                        }
                    }
                }
            }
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
                    self.send(Action::Edit { entry: "tool".into(), form: new_tool_form(&m.tools, json!({"ziel": "machine", "machine": m.name})) });
                }
                if !m.tools.is_empty() {
                    self.copy_menu(ui, t!("Copy the whole set to …"), &owner, None, &targets);
                }
            });
            if m.tools.is_empty() {
                ui.weak(t!("empty: setups on this machine cut with their job's tools"));
            }
            for t in &m.tools {
                self.tool(ui, &owner, t, &targets, palette::MACHINES, None);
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
                            self.send(Action::Edit {
                                entry: "tool".into(),
                                form: new_tool_form(&job.tools, json!({"job": job.name, "ziel": "job"})),
                            });
                        }
                        let owner = ToolOwner::Job(job.name.clone());
                        let targets = ToolOwner::all(overview);
                        if !job.tools.is_empty() {
                            self.copy_menu(ui, t!("Copy all to …"), &owner, None, &targets);
                        }
                        ui.weak(t!("A setup on a machine takes that machine's tool set first, and these for the other numbers."));
                        for t in &job.tools {
                            self.tool(ui, &owner, t, &targets, palette::TOOLS, None);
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
                    for problem in setup.problem_messages() {
                        ui.colored_label(ui.visuals().warn_fg_color, problem);
                    }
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
                                self.follow = false;
                                self.show_paths(None);
                            }
                        } else if ui
                            .add_enabled(can_post, palette::button(ui, t!("Show toolpaths"), palette::PROGRAM))
                            .on_hover_text(t!("this setup's planned toolpaths below in the window"))
                            .clicked()
                        {
                            self.follow = false;
                            self.show_paths(Some(this));
                        }
                    });
                    if setup.operations.is_empty() {
                        ui.weak(t!("no operations"));
                    }
                    let count = setup.operations.len();
                    for op in &setup.operations {
                        self.operation(ui, &overview.library.tools, job, setup, op, count);
                    }
                },
            );
        });
    }
    /// The operation entries as one guided menu. New operations go only to the setup marked current.
    fn new_operation_menu(&mut self, ui: &mut egui::Ui, overview: &Overview, job: &Job, setup: &Setup) {
        // Only operations made from the model or its sketches (FCam 0.46.0).
        let entries: [(&str, &str); 7] = [
            ("sketch", t!("Contour / pocket from a sketch or the model")),
            ("model-face", t!("Facing")),
            ("model-holes", t!("Holes from the model")),
            ("hole-pattern", t!("Hole pattern from sketch points")),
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
                    // Fitting library tools with a number free in the setup: taken into the job,
                    // then the form opens with it.
                    let extra: Vec<(&ToolRow, &crate::model::NewTool)> = from_library(&overview.library.tools, setup_tools(job, setup))
                        .into_iter()
                        .filter_map(|t| kinds.iter().find(|k| k.kind == t.kind).map(|k| (t, k)))
                        .collect();
                    if !extra.is_empty() {
                        ui.separator();
                        ui.label(RichText::new(t!("from the tool library, into the job:")).small().weak());
                        for (t, fit) in &extra {
                            if ui
                                .button(RichText::new(t.line.as_str()).color(palette::LIBRARY))
                                .on_hover_text(t!("copies T{n} into job “{job}”, then opens the form with it", n = t.number, job = job.name))
                                .clicked()
                            {
                                let form = new_operation_form_with(job, t.number, &fit.set);
                                self.send_chain(vec![bring_tool(job, t.number), Action::Edit { entry: (*entry).into(), form }]);
                                ui.close();
                            }
                        }
                    }
                    if !any && extra.is_empty() {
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

    /// The operation's tool as a list of the setup's tools, and below them the library's tools
    /// with a number free there (taken in first, then chosen): those of a kind it cuts with can
    /// be chosen, the others are greyed. FCam checks that the operation plans with the chosen one.
    fn tool_choice(&mut self, ui: &mut egui::Ui, library: &[ToolRow], job: &Job, setup: &Setup, op: &Operation) {
        let tools = setup_tools(job, setup);
        let current = tools.iter().find(|t| u64::from(t.number) == op.tool);
        let shown = current.map_or_else(|| t!("T{number} – not in the job", number = op.tool), |t| t.line.clone());
        let mut chosen = None;
        let mut brought = None;
        let extra = from_library(library, tools);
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
                if !extra.is_empty() {
                    ui.separator();
                    ui.label(RichText::new(t!("from the tool library, into the job:")).small().weak());
                    for t in &extra {
                        let fits = suits(&op.kinds, &t.kind);
                        let row = ui.add_enabled(fits, egui::Button::new(RichText::new(t.line.as_str()).color(palette::LIBRARY)));
                        let row = row
                            .on_hover_text(t!("copies T{n} into job “{job}” and gives it to this operation", n = t.number, job = job.name))
                            .on_disabled_hover_text(t!(
                                "does not fit: “{operation}” needs {kinds}",
                                operation = op.name,
                                kinds = op.kinds.join(t!(" or "))
                            ));
                        if row.clicked() {
                            brought = Some(t.number);
                        }
                    }
                }
            })
            .response
            .on_hover_text(t!("the operation's tool; greyed out: does not fit this operation"));
        let set = |tool| Action::SetTool { job: job.name.clone(), setup: setup.name.clone(), number: op.number, tool };
        if let Some(tool) = chosen {
            self.send(set(tool));
        }
        if let Some(tool) = brought {
            self.send_chain(vec![bring_tool(job, tool), set(tool)]);
        }
    }

    fn operation(&mut self, ui: &mut egui::Ui, library: &[ToolRow], job: &Job, setup: &Setup, op: &Operation, count: usize) {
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
            self.tool_choice(ui, library, job, setup, op);
        });
        if !op.detail.is_empty() {
            ui.weak(format!("    {}", op.detail));
        }
        if let Some(problem) = op.problem_message() {
            let message = if op.skip { t!("Before including this operation: {problem}", problem = problem) } else { problem };
            ui.colored_label(ui.visuals().warn_fg_color, message);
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

/// Copies library tool `number` into `job` (the `copy` action with one tool).
fn bring_tool(job: &Job, number: u32) -> Action {
    Action::CopyTools { from: ToolOwner::Library, to: ToolOwner::Job(job.name.clone()), only: Some(number) }
}

#[cfg(test)]
mod tests;
