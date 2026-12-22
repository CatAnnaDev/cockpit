mod app;
mod catalog;
mod document;
mod inspector;
mod preview;

use eframe::egui::ViewportBuilder;

fn main() -> eframe::Result {
    let value = |name: &str| std::env::args().skip_while(|argument| argument != name).nth(1);
    let launch = app::Launch {
        capture: value("--capture").map(Into::into),
        page: value("--page").and_then(|page| page.parse().ok()).unwrap_or(0),
        widget: value("--widget").and_then(|widget| widget.parse().ok()),
        shows_shortcuts: std::env::args().any(|argument| argument == "--shortcuts"),
    };
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Cockpit Builder")
            .with_inner_size([1320.0, 780.0])
            .with_min_inner_size([980.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Cockpit Builder",
        options,
        Box::new(move |context| Ok(Box::new(app::Builder::new(&context.egui_ctx, launch)?))),
    )
}
