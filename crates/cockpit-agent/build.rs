fn main() {
    let folder = std::env::var("CARGO_MANIFEST_DIR").expect("manifest folder");
    println!("cargo:rerun-if-changed=Info.plist");
    println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{folder}/Info.plist");
}
