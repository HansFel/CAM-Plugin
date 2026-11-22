//! The window: connection line, the tree of jobs (setups, operations, tools), the tool library
//! and the machines, and a status line for the last action.

use crate::model::{Action, Job, Operation, Overview, Setup};
use crate::worker::{self, Request, Update};
use eframe::egui::{self, Color32, RichText};
use std::sync::mpsc::{Receiver, Sender, channel};

pub struct FcamWindow {
    requests: Sender<Request>,
    updates: Receiver<Update>,
    overview: Option<Overview>,
    connection: String,
    connected: bool,
    message: Option<(bool, String)>,
    busy: bool,
    /// The operation whose "Entfernen" was clicked once: the second click removes it.
    confirm_remove: Option<(String, String, usize)>,
    on_top: bool,
}

impl FcamWindow {
    pub fn new(ctx: &egui::Context, port: Option<u16>) -> FcamWindow {
        let (requests, requests_rx) = channel();
        let (updates_tx, updates) = channel();
        let again = requests.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || worker::run(port, requests_rx, again, updates_tx, move || ctx.request_repaint()));
        FcamWindow {
            requests,
            updates,
            overview: None,
            connection: "suche SolidCraft …".to_owned(),
            connected: false,
            message: None,
            busy: false,
            confirm_remove: None,
            on_top: false,
        }
    }

    fn take_updates(&mut self) {
        while let Ok(u) = self.updates.try_recv() {
            match u {
                Update::Connected(port) => {
                    self.connected = true;
                    self.connection = format!("verbunden mit SolidCraft (Port {port})");
                }
                Update::Disconnected(why) => {
                    self.connected = false;
                    self.connection = why;
                    self.overview = None;
                }
                Update::Data(o) => self.overview = Some(*o),
                Update::Message { ok, text } => self.message = Some((ok, text)),
                Update::Busy(b) => self.busy = b,
            }
        }
    }

    fn send(&mut self, action: Action) {
        self.confirm_remove = None;
        let _ = self.requests.send(Request::Act(action));
    }
}

impl eframe::App for FcamWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.take_updates();
        egui::Panel::top("verbindung").show(ui, |ui| {
            ui.horizontal(|ui| {
                let colour = if self.connected { Color32::from_rgb(60, 150, 80) } else { Color32::from_rgb(200, 70, 50) };
                ui.label(RichText::new(&self.connection).color(colour));
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(self.connected, egui::Button::new("Neu laden")).clicked() {
                    let _ = self.requests.send(Request::Refresh);
                }
                if ui.checkbox(&mut self.on_top, "Immer im Vordergrund").changed() {
                    let level = if self.on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                }
                if self.busy {
                    ui.spinner();
                }
            });
        });
        egui::Panel::bottom("meldung").show(ui, |ui| match &self.message {
            Some((true, text)) => {
                ui.label(RichText::new(text).color(Color32::from_rgb(60, 150, 80)));
            }
            Some((false, text)) => {
                ui.label(RichText::new(text).color(Color32::from_rgb(200, 70, 50)));
            }
            None => {
                ui.weak("Ändern öffnet das FCam-Formular in SolidCraft; jede Aktion ist ein Schritt im Verlauf (Rückgängig).");
            }
        });
        egui::CentralPanel::default_margins().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let Some(overview) = self.overview.clone() else {
                    ui.weak(if self.connected { "lade …" } else { "Starte SolidCraft mit FCam 0.26 oder neuer." });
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
            ui.weak("Diese Konstruktion hat noch keinen FCam-Job: in SolidCraft mit „Aufspannung“ und „Neuer Job“ anlegen.");
        }
        for job in &overview.jobs {
            self.job(ui, job);
        }
        ui.separator();
        egui::CollapsingHeader::new(format!("Werkzeugbibliothek ({})", overview.library.tools.len())).id_salt("bibliothek").show(ui, |ui| {
            if let Some(e) = &overview.library.error {
                ui.colored_label(Color32::from_rgb(200, 70, 50), format!("nicht lesbar: {e}"));
            }
            for t in &overview.library.tools {
                ui.label(&t.line);
            }
        });
        egui::CollapsingHeader::new(format!("Maschinen ({})", overview.machines.machines.len())).id_salt("maschinen").show(ui, |ui| {
            if let Some(e) = &overview.machines.error {
                ui.colored_label(Color32::from_rgb(200, 70, 50), format!("nicht lesbar: {e}"));
            }
            if overview.machines.machines.is_empty() && overview.machines.error.is_none() {
                ui.weak("keine; in SolidCraft mit „Maschine“ anlegen");
            }
            for m in &overview.machines.machines {
                ui.label(&m.line);
            }
        });
    }

    fn job(&mut self, ui: &mut egui::Ui, job: &Job) {
        egui::CollapsingHeader::new(RichText::new(format!("Job „{}“", job.name)).strong()).id_salt(("job", &job.name)).default_open(true).show(
            ui,
            |ui| {
                if let Some(e) = &job.error {
                    ui.colored_label(Color32::from_rgb(200, 70, 50), e);
                    return;
                }
                for setup in &job.setups {
                    self.setup(ui, job, setup);
                }
                egui::CollapsingHeader::new(format!("Werkzeuge des Jobs ({})", job.tools.len())).id_salt(("werkzeuge", &job.name)).show(ui, |ui| {
                    for t in &job.tools {
                        ui.label(&t.line);
                    }
                });
            },
        );
    }

    fn setup(&mut self, ui: &mut egui::Ui, job: &Job, setup: &Setup) {
        let title = if setup.current { format!("{} (aktuell)", setup.name) } else { setup.name.clone() };
        egui::CollapsingHeader::new(title).id_salt(("setup", &job.name, &setup.name)).default_open(true).show(ui, |ui| {
            for line in &setup.about {
                ui.weak(line);
            }
            ui.horizontal(|ui| {
                if !setup.current && ui.button("Aktuell machen").on_hover_text("neue Bearbeitungen kommen in diese Aufspannung").clicked() {
                    self.send(Action::Current { job: job.name.clone(), setup: setup.name.clone() });
                }
                let can_post = setup.operations.iter().any(|o| !o.skip);
                if ui
                    .add_enabled(can_post, egui::Button::new("Programm schreiben"))
                    .on_hover_text("in den Ordner `cam`, unter dem Namen des Jobs")
                    .clicked()
                {
                    self.send(Action::Post { job: job.name.clone(), setup: setup.name.clone() });
                }
            });
            if setup.operations.is_empty() {
                ui.weak("keine Bearbeitungen");
            }
            let count = setup.operations.len();
            for op in &setup.operations {
                self.operation(ui, job, setup, op, count);
            }
        });
    }

    fn operation(&mut self, ui: &mut egui::Ui, job: &Job, setup: &Setup, op: &Operation, count: usize) {
        let (j, s, n) = (job.name.clone(), setup.name.clone(), op.number);
        ui.horizontal_wrapped(|ui| {
            let mut text = RichText::new(format!("{} {} · T{}", op.number, op.name, op.tool));
            if op.skip {
                text = text.strikethrough().weak();
            }
            ui.label(text).on_hover_text(if op.detail.is_empty() { op.name.clone() } else { op.detail.clone() });
        });
        if !op.detail.is_empty() {
            ui.weak(format!("    {}", op.detail));
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_space(12.0);
            if ui.small_button("Ändern").on_hover_text("öffnet das Formular in SolidCraft").clicked() {
                self.send(Action::Edit { entry: op.entry.clone(), form: op.form.clone() });
            }
            let (label, hint) =
                if op.skip { ("Einschließen", "wieder ins Programm") } else { ("Überspringen", "bleibt im Job, aber nicht im Programm") };
            if ui.small_button(label).on_hover_text(hint).clicked() {
                self.send(Action::Skip { job: j.clone(), setup: s.clone(), number: n, skip: !op.skip });
            }
            if ui.add_enabled(n > 1, egui::Button::new("früher").small()).on_hover_text("eine Stelle früher").clicked() {
                self.send(Action::Move { job: j.clone(), setup: s.clone(), number: n, to: n - 1 });
            }
            if ui.add_enabled(n < count, egui::Button::new("später").small()).on_hover_text("eine Stelle später").clicked() {
                self.send(Action::Move { job: j.clone(), setup: s.clone(), number: n, to: n + 1 });
            }
            let key = (j.clone(), s.clone(), n);
            if self.confirm_remove.as_ref() == Some(&key) {
                if ui.small_button(RichText::new("Wirklich entfernen?").color(Color32::from_rgb(200, 70, 50))).clicked() {
                    self.send(Action::Remove { job: j.clone(), setup: s.clone(), number: n });
                }
            } else if ui.small_button("Entfernen").clicked() {
                self.confirm_remove = Some(key);
            }
        });
        ui.add_space(4.0);
    }
}
