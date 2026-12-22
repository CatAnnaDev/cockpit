use std::fs::File;
use std::io::BufWriter;

use cockpit_proto::BuildState;
use cockpit_proto::ToPhone;
use cockpit_ui::demo::{self, TIME};
use cockpit_ui::{Dashboard, Snapshot, Touch, TouchPhase};

fn main() {
    let folder = std::env::args().nth(1).expect("output folder");
    let mut snapshot = Snapshot::new([1920, 1080]).expect("renderer");
    let scenes = ["live", "media", "safari", "macros", "home", "waiting", "building", "failed"];
    for (page, scene) in scenes.into_iter().enumerate() {
        let mut dashboard = Dashboard::default();
        if scene != "waiting" {
            demo::feed(&mut dashboard);
        }
        match scene {
            "live" => {
                for (phase, force) in [(TouchPhase::Began, 0.1), (TouchPhase::Moved, 0.6)] {
                    dashboard.touch(Touch { phase, x: 500.0, y: 80.0, force }, TIME);
                }
            }
            "building" => {
                dashboard.apply(ToPhone::Build(demo::build(BuildState::Running)), TIME);
            }
            "failed" => {
                dashboard.apply(ToPhone::Build(demo::build(BuildState::Failed)), TIME);
            }
            _ => dashboard.show_page(page),
        }
        for frame in 1..60 {
            snapshot.render(&mut dashboard, TIME - 1.0 + f64::from(frame) / 60.0);
        }
        let pixels = snapshot.render(&mut dashboard, TIME).expect("frame");
        let file = File::create(format!("{folder}/{scene}.png")).expect("png file");
        let mut encoder = png::Encoder::new(BufWriter::new(file), 1920, 1080);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().expect("header").write_image_data(pixels).expect("pixels");
    }
}
