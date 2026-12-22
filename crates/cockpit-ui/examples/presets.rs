use std::fs::File;
use std::io::BufWriter;

use cockpit_ui::demo::{self, TIME};
use cockpit_ui::{Dashboard, Snapshot};

fn main() {
    let folder = std::env::args().nth(1).expect("output folder");
    let mut snapshot = Snapshot::new([1472, 828]).expect("renderer");
    for preset in cockpit_config::built_in() {
        let mut dashboard = Dashboard::default();
        demo::feed(&mut dashboard);
        let name = preset.name.to_lowercase().replace(' ', "-");
        dashboard.set_layout(1, preset.layout);
        for frame in 1..60 {
            snapshot.render(&mut dashboard, TIME - 1.0 + f64::from(frame) / 60.0);
        }
        let pixels = snapshot.render(&mut dashboard, TIME).expect("frame");
        let file = File::create(format!("{folder}/preset-{name}.png")).expect("png file");
        let mut encoder = png::Encoder::new(BufWriter::new(file), 1472, 828);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().expect("header").write_image_data(pixels).expect("pixels");
    }
}
