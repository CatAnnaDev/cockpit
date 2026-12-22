use std::net::Ipv4Addr;

use cockpit_proto::{
    Artwork, Audio, AudioDevice, Build, BuildState, Host, Icon, KeyCap, Lamp, Look, Macros, Media,
    Process, Stats, Tab, TabId, Thermals, ToPhone, Video, Web, WebAccess,
};

use crate::Dashboard;

pub const TIME: f64 = 65.0;

pub fn tick(dashboard: &mut Dashboard, now: f64) {
    let t = now as f32;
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
    dashboard.apply(ToPhone::Stats(stats), now);
    let thermals = Thermals {
        cpu_celsius: Some(62.0),
        gpu_celsius: Some(51.0),
        gpu_watts: Some(0.5),
        fan_rpm: Some(1000.0),
    };
    dashboard.apply(ToPhone::Thermals(thermals), now);
}

pub fn feed(dashboard: &mut Dashboard) {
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
        tick(dashboard, f64::from(step) / 10.0);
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
    let list = |caps: &[(&str, Icon)]| {
        let cap = |&(label, icon): &(&str, Icon)| KeyCap {
            label: label.into(),
            icon: Some(icon),
            ..KeyCap::default()
        };
        caps.iter().map(cap).collect()
    };
    let macros = Macros {
        revision: 1,
        profile: "Terminal".into(),
        buttons: list(&[
            ("New tab", Icon::Plus), ("New window", Icon::Window), ("Copy", Icon::Copy),
            ("Paste", Icon::Paste), ("Interrupt", Icon::Close), ("Clear", Icon::Trash),
            ("History", Icon::Clock), ("Enter", Icon::Check),
        ]),
        actions: list(&[
            ("Lock", Icon::Lock), ("Display off", Icon::Screen), ("Sleep", Icon::Moon),
            ("Screenshot", Icon::Camera), ("Downloads", Icon::Folder),
        ]),
    };
    dashboard.apply(ToPhone::Macros(macros), 65.0);
}

pub fn build(state: BuildState) -> Build {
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
