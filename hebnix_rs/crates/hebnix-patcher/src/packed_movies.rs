//! The movies Hebnix puts into the game, packed by build.rs.

pub struct Packed(&'static [u8]);

impl Packed {
    /// The movie itself. Unpacked on every call, so it takes no memory between uses.
    pub fn bytes(&self) -> Vec<u8> {
        if self.0.is_empty() { return Vec::new(); }
        zstd::decode_all(self.0).expect("a movie packed by build.rs")
    }
}

macro_rules! packed {
    ($($name:ident = $file:literal;)*) => {
        $(pub static $name: Packed = Packed(include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".zst")));)*
        #[test]
        fn every_movie_unpacks() {
            for movie in [$(&$name),*] { assert_eq!(movie.bytes()[1..3], *b"WS"); }
        }
    };
}

pub static NONE: Packed = Packed(&[]);
packed! {
    HEBNIX_MENU = "hebnix-menu";
    HEBNIX_MAINMENU = "hebnix-mainmenu";
    HEBNIX_PAUSEMENU = "hebnix-pausemenu";
    CHAT_PASTE = "chat_paste_ui";
    WINNER_MENU = "winner_menu_ui";
    WORKSHOP_MENU = "workshop_menu_ui";
    LAN_BROWSER = "lan_browser_ui";
    GARAGE_MENU = "garage_menu_ui";
}
