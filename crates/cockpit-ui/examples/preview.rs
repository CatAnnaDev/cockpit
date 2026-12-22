use std::ffi::c_void;
use std::fs::File;
use std::io::BufWriter;
use std::net::Ipv4Addr;
use std::ptr::NonNull;
use std::time::Instant;

use cockpit_proto::{
    Artwork, Audio, AudioDevice, Build, BuildState, Host, Lamp, Look, Macros, Media, Process, Stats,
    Thermals, ToPhone, Tab, TabId, Video, Web, WebAccess};
use cockpit_ui::{Canvas, Dashboard, FontAtlas, PIXEL_FORMAT, Renderer, Touch, TouchPhase, WIDTH};
use objc2_metal::{
    MTLCommandBuffer, MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin, MTLRegion, MTLSize,
    MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};

const PIXELS: (usize, usize) = (1920, 1080);

fn feed(dashboard: &mut Dashboard) {
    dashboard.apply(
        ToPhone::Hello(Host {
            version: 1,
            name: "Mac-mini".into(),
            chip: "Apple M4".into(),
            efficiency_cores: 6,
            performance_cores: 4,
            memory_bytes: 16 << 30,
        }),
        0.0,
    );
    for step in 0..=650 {
        let t = step as f32 / 10.0;
        let wave = |speed: f32, phase: f32| ((t * speed + phase).sin() * 0.5 + 0.5).powi(2);
        let stats = Stats {
            cores: (0..10).map(|core| 0.05 + 0.9 * wave(0.21, core as f32 * 0.7)).collect(),
            gpu: 0.1 + 0.6 * wave(0.4, 1.0),
            memory_used: 11_200_000_000 + (wave(0.1, 0.0) * 1e9) as u64,
            swap_used: 932_380_672,
            net_down: 4e6 * wave(0.9, 0.0),
            net_up: 9e5 * wave(1.3, 2.0),
            disk_read: 9e7 * wave(0.6, 4.0),
            disk_write: 3e7 * wave(1.1, 3.0),
            system_watts: Some(22.0),
        };
        let now = f64::from(t);
        dashboard.apply(ToPhone::Stats(stats), now);
        dashboard.apply(
            ToPhone::Thermals(Thermals {
                cpu_celsius: Some(62.0),
                gpu_celsius: Some(51.0),
                gpu_watts: Some(0.5),
                fan_rpm: Some(1000.0),
            }),
            now,
        );
    }
    let names = [
        ("Discord", 0.36, true),
        ("WindowServer", 0.21, false),
        ("com.apple.WebKit.WebContent", 0.12, true),
        ("Stats", 0.09, true),
        ("Safari Technology Preview", 0.04, true),
        ("cockpit", 0.02, false),
        ("Finder", 0.01, true),
        ("Mail", 0.01, true),
        ("rex", 0.01, true),
    ];
    let processes = names.into_iter().zip(100..).map(|((name, cpu, killable), pid)| Process {
        pid,
        started_us: 1,
        name: name.into(),
        cpu,
        memory: (cpu * 9e8) as u64 + 20_000_000,
        killable,
    });
    dashboard.apply(ToPhone::Processes(processes.collect()), 65.0);
    let lamp = |last, on, dimming| Lamp {
        ip: Ipv4Addr::new(10, 0, 0, last),
        on,
        dimming,
        look: Some(Look::Color([0, 255, 120])),
    };
    dashboard.apply(ToPhone::Lamps(vec![lamp(6, true, Some(38)), lamp(107, false, None)]), 65.0);
    let media = Media {
        application: "Safari Technology Preview".into(),
        title: "A video title long enough to wrap onto a second line of the screen".into(),
        artist: "A channel".into(),
        playing: true,
        elapsed: 1483.0,
        duration: 2931.0,
        rate: 1.0,
    };
    dashboard.apply(ToPhone::Media(Some(media)), 65.0);
    let rgba = (0..256 * 256).flat_map(|i| [(i % 256) as u8, (i / 256) as u8, 140, 255]).collect();
    dashboard.apply(ToPhone::Artwork(Some(Artwork { side: 256, rgba })), 65.0);
    let output = AudioDevice { name: "Speakers".into(), level: Some(0.46), muted: Some(false) };
    let input = AudioDevice { name: "USB Microphone".into(), level: Some(0.94), muted: Some(false) };
    dashboard.apply(ToPhone::Audio(Audio { output, input }), 65.0);
    let sites = [
        ("A video title long enough to wrap onto a second line", "youtube.com"),
        ("The Rust Programming Language", "doc.rust-lang.org"),
        ("Metal shading language guide", "developer.apple.com"),
        ("Pull requests", "github.com"),
        ("Weather", "weather.example"),
    ];
    let tabs = sites.into_iter().zip(1..).map(|((title, site), index)| Tab {
        id: TabId { window: 1, index },
        title: title.into(),
        site: site.into(),
        active: index == 1,
    });
    let video = Video {
        tab: TabId { window: 1, index: 1 },
        title: sites[0].0.into(),
        site: sites[0].1.into(),
        playing: true,
        elapsed: 1483.0,
        duration: 2931.0,
        volume: 0.7,
        muted: false,
        speed: 1.25,
    };
    let web = Web { access: WebAccess::Full, tabs: tabs.collect(), video: Some(video) };
    dashboard.apply(ToPhone::Web(web), 65.0);
    let list = |labels: &[&str]| labels.iter().map(|&label| label.to_owned()).collect();
    let macros = Macros {
        revision: 1,
        profile: "Terminal".into(),
        buttons: list(&[
            "New tab", "New window", "Copy", "Paste", "Interrupt", "Clear",
            "History", "Enter",
        ]),
        actions: list(&["Lock", "Display off", "Sleep", "Screenshot", "Downloads"]),
    };
    dashboard.apply(ToPhone::Macros(macros), 65.0);
}

fn build(state: BuildState) -> Build {
    let failed = state == BuildState::Failed;
    Build {
        id: 1,
        project: "my_engine".into(),
        command: "cargo build --release".into(),
        state,
        done: 187,
        total: 312,
        current: if failed { String::new() } else { "wgpu-core, naga, my_render".into() },
        errors: if failed { 2 } else { 0 },
        warnings: 3,
        first_error: failed.then(|| "error[E0382]: borrow of moved value: `mesh_handles`".into()),
        elapsed_ms: 48_300,
    }
}

fn main() {
    let folder = std::env::args().nth(1).expect("output folder");
    let device = MTLCreateSystemDefaultDevice().expect("Metal device");
    let mut canvas = Canvas::new(FontAtlas::new(PIXELS.0 as f32 / WIDTH));
    let mut renderer = Renderer::new(device.clone(), &canvas.fonts).expect("renderer");
    let descriptor = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            PIXEL_FORMAT,
            PIXELS.0,
            PIXELS.1,
            false,
        )
    };
    descriptor.setUsage(MTLTextureUsage::RenderTarget);
    descriptor.setStorageMode(MTLStorageMode::Shared);
    let target = device.newTextureWithDescriptor(&descriptor).expect("target");

    for scene in ["waiting", "live", "building", "failed", "media", "safari", "macros", "home"] {
        let mut dashboard = Dashboard::default();
        if scene != "waiting" {
            feed(&mut dashboard);
        }
        match scene {
            "live" => {
                for (phase, force) in [(TouchPhase::Began, 0.1), (TouchPhase::Moved, 0.6)] {
                    dashboard.touch(Touch { phase, x: 500.0, y: 80.0, force }, 65.0);
                }
            }
            "media" => dashboard.show_page(1),
            "safari" => dashboard.show_page(2),
            "macros" => dashboard.show_page(3),
            "home" => dashboard.show_page(4),
            "building" => {
                dashboard.apply(ToPhone::Build(build(BuildState::Running)), 65.0);
            }
            "failed" => {
                dashboard.apply(ToPhone::Build(build(BuildState::Failed)), 65.0);
            }
            _ => {}
        }
        let started = Instant::now();
        for frame in 0..60 {
            dashboard.draw(&mut canvas, 64.0 + f64::from(frame) / 60.0);
        }
        let average = started.elapsed() / 60;
        if let Some(artwork) = dashboard.take_artwork() {
            renderer.set_artwork(&artwork);
        }
        renderer.render(&canvas, &target, None).expect("frame").waitUntilCompleted();
        println!("{scene}: {} vertices, {average:?} per frame", canvas.vertices.len());

        let mut pixels = vec![0u8; PIXELS.0 * PIXELS.1 * 4];
        let region = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize { width: PIXELS.0, height: PIXELS.1, depth: 1 },
        };
        unsafe {
            target.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::from(pixels.as_mut_slice()).cast::<c_void>(),
                PIXELS.0 * 4,
                region,
                0,
            );
        }
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let file = File::create(format!("{folder}/{scene}.png")).expect("png file");
        let mut encoder =
            png::Encoder::new(BufWriter::new(file), PIXELS.0 as u32, PIXELS.1 as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().expect("header").write_image_data(&pixels).expect("pixels");
    }
}
