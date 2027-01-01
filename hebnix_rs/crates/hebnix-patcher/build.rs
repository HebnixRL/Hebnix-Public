// Packs the movies Hebnix puts into the game, which are 7 MB of uncompressed Flash.

use std::path::Path;

const MOVIES: [&str; 8] = [
    "ext-patches/hebnix-menu",
    "ext-patches/hebnix-mainmenu",
    "ext-patches/hebnix-pausemenu",
    "assets/chat-paste/chat_paste_ui",
    "assets/instant-suite/winner_menu_ui",
    "assets/workshop-menu/workshop_menu_ui",
    "assets/lan-browser/lan_browser_ui",
    "assets/garage-menu/garage_menu_ui",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    for movie in MOVIES {
        let source = format!("../hebnix-app/{movie}.swf");
        println!("cargo:rerun-if-changed={source}");
        let raw = std::fs::read(&source).unwrap_or_else(|error| panic!("{source}: {error}"));
        let packed = zstd::bulk::compress(&raw, 22).expect("failed to pack a movie");
        let name = Path::new(movie).file_name().expect("movie name");
        std::fs::write(Path::new(&out).join(name).with_extension("zst"), packed).expect("failed to write a packed movie");
    }
}
