#[cfg(target_os = "ios")]
mod app;
#[cfg(target_os = "ios")]
mod link;

#[cfg(target_os = "ios")]
fn main() {
    app::main();
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("cockpit-app only runs on iOS");
}
