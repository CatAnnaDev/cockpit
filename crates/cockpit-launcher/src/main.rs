#[cfg(target_os = "ios")]
mod launcher;

#[cfg(target_os = "ios")]
fn main() -> std::io::Result<()> {
    launcher::run()
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("cockpit-launcher only runs on iOS");
}
