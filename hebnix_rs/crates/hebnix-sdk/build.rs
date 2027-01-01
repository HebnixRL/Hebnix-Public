use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let key_file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../req_key.txt");
    println!("cargo:rerun-if-changed={}", key_file.display());
    println!("cargo:rerun-if-env-changed=HEBNIX_REQ_KEY");
    let key = env::var("HEBNIX_REQ_KEY")
        .ok()
        .or_else(|| fs::read_to_string(&key_file).ok())
        .unwrap_or_default();
    let key = key.trim();
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("req_key.rs"), format!("pub const KEY: &str = {key:?};\n"))
        .expect("write embedded request key");

    // the list covers every system, and only this one's pads are of use
    let list = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/gamecontrollerdb.txt");
    println!("cargo:rerun-if-changed={}", list.display());
    let system = match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => "platform:Windows",
        Ok("linux") => "platform:Linux",
        _ => "platform:",
    };
    let pads: String = fs::read_to_string(&list).expect("read gamecontrollerdb.txt").lines()
        .filter(|line| line.contains(system)).flat_map(|line| [line, "\n"]).collect();
    fs::write(out.join("gamecontrollerdb.txt"), pads).expect("write gamecontrollerdb.txt");
}