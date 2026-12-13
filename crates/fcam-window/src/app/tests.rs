use super::*;

/// No worker, settings access, running SolidCraft or machine output in this rendering check.
fn isolated_window() -> FcamWindow {
    FcamWindow {
        requests: channel().0,
        updates: channel().1,
        overview: None,
        source_available: false,
        startup_program: None,
        connection: String::new(),
        connected: false,
        message: None,
        busy: false,
        confirm_remove: None,
        on_top: false,
        paths_for: None,
        follow: false,
        view: ViewState::default(),
        program: None,
        program_query: String::new(),
        machine_name: String::new(),
        job_name: None,
        renumber: None,
        plugin: None,
        list: ListLayout { place: Place::Left, shown: true },
        tools_open: false,
        tool_query: String::new(),
        tool_target: None,
        language: "en".into(),
        starting: None,
        found: None,
    }
}

fn collect_text(shape: &egui::Shape, texts: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, texts);
            }
        }
        _ => {}
    }
}

#[test]
fn setup_and_operation_diagnostics_are_rendered_beside_their_controls() {
    let setup: Setup = serde_json::from_value(json!({
        "name":"Setup", "current":true,
        "problems":["fallback"], "problem_details":[{"code":"all_skipped"}],
        "operations":[{"number":1, "name":"Contour", "entry":"rect", "tool":7, "skip":true,
            "problem":"fallback", "problem_detail":{"code":"missing_tool", "number":7}}]
    }))
    .unwrap();
    let job = Job { name: "Test job".into(), setups: vec![setup.clone()], ..Job::default() };
    let overview = Overview { jobs: vec![job.clone()], ..Overview::default() };
    for dark in [false, true] {
        for scale in [1.0, 1.5] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
            let mut window = isolated_window();
            let output = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1600.0))), ..Default::default() },
                |ui| window.setup(ui, &overview, &job, &setup),
            );
            let mut texts = Vec::new();
            for shape in &output.shapes {
                collect_text(&shape.shape, &mut texts);
            }
            output.drop_without_applying_deltas();
            let visible = texts.join("\n");
            assert!(visible.contains("All operations are skipped. Include an operation to create a program."), "{visible}");
            assert!(visible.contains("Before including this operation: T7 is missing from this setup."), "{visible}");
            assert!(texts.iter().any(|text| text == "Include"));
            assert!(!visible.contains("fallback"));
        }
    }
}
