//! Custom titles: what the settings file says about them, and how they are shared.
use super::{Settings, FILE, SETTINGS_WRITE, runtime::titles::{ID_AT, ID_LENGTH}, values, write_settings};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

/// The longest title the game's own editor and Hebnix offer.
pub const MAX_TITLE_LENGTH: usize = 64;
/// Custom titles the game is told about, other players' included.
const MAX_TITLES: usize = 24;
const PREFIX: &str = "HbxT";

/// Titles are read from an ASCII file, one per line.
pub fn clean_title(text: &str) -> String {
    let text: String = text.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect();
    text.trim().chars().take(MAX_TITLE_LENGTH).collect::<String>().trim_end().to_owned()
}
fn hex([r, g, b]: [u8; 3]) -> String { format!("{r:02X}{g:02X}{b:02X}") }
fn rgb(value: &str) -> Option<[u8; 3]> {
    if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let part = |at: usize| u8::from_str_radix(&value[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

#[derive(Clone, Debug, PartialEq)]
pub struct CustomTitle { text: String, color: [u8; 3], glow: Option<[u8; 3]> }
impl CustomTitle {
    pub fn new(text: &str, color: [u8; 3], glow: Option<[u8; 3]>) -> Option<Self> {
        let text = clean_title(text);
        // Black is how the game writes "no glow".
        (!text.is_empty()).then_some(Self { text, color, glow: glow.filter(|glow| *glow != [0; 3]) })
    }
    /// Made from the title itself, so two players' titles never share an ID by accident.
    pub fn id(&self) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(format!("{}\n{:?}\n{}", hex(self.color), self.glow.map(hex), self.text));
        PREFIX.chars().chain(digest.iter().flat_map(|byte| format!("{byte:02X}").into_bytes()).map(char::from)).take(ID_LENGTH).collect()
    }
    pub fn text(&self) -> &str { &self.text }
    pub fn color(&self) -> String { hex(self.color) }
    pub fn glow(&self) -> Option<String> { self.glow.map(hex) }
    /// Six three-digit channels, the ID, the text.
    fn line(&self) -> String {
        let channels: String = self.color.into_iter().chain(self.glow.unwrap_or_default()).map(|value| format!("{value:03}")).collect();
        debug_assert_eq!(channels.len(), ID_AT);
        format!("{channels}{}{}", self.id(), self.text)
    }
    /// A title Hebnix spawned, as the inventory journal keeps it. None for the game's own titles.
    pub fn from_journal(title: &Value) -> Option<Self> {
        title["id"].as_str().filter(|id| id.starts_with(PREFIX) && id.len() == ID_LENGTH)?;
        Self::new(title["text"].as_str()?, rgb(title["color"].as_str()?)?, title["glow"].as_str().and_then(rgb))
    }
}

/// A spawned title as Hebnix users tell each other about it.
#[derive(Clone, Debug, PartialEq)]
pub enum SharedTitle { Stock(String), Custom(CustomTitle) }
impl SharedTitle {
    pub fn to_wire(&self) -> Value {
        match self {
            Self::Stock(id) => json!({"id": id}),
            Self::Custom(title) => json!({"text": title.text(), "color": title.color(), "glow": title.glow()}),
        }
    }
    /// From another player: nothing in it is trusted.
    pub fn from_wire(value: &Value) -> Option<Self> {
        if let Some(id) = value["id"].as_str() {
            let plain = (2..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
            return (plain && !id.starts_with(PREFIX)).then(|| Self::Stock(id.to_owned()));
        }
        let text = value["text"].as_str().filter(|text| text.len() <= 4 * MAX_TITLE_LENGTH)?;
        CustomTitle::new(text, rgb(value["color"].as_str()?)?, value["glow"].as_str().and_then(rgb)).map(Self::Custom)
    }
    fn id(&self) -> String { match self { Self::Stock(id) => id.clone(), Self::Custom(title) => title.id() } }
}

/// The titles the running game should know. Rebuilt every launch, never saved.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Titles {
    pub own: Vec<CustomTitle>,
    /// By player ID as the game writes it, such as `Epic|…|0`.
    pub shared: BTreeMap<String, SharedTitle>,
}
impl Titles {
    pub(super) fn encode(&self) -> String {
        let mut titles: Vec<&CustomTitle> = Vec::new();
        for title in self.own.iter().chain(self.shared.values().filter_map(|title| match title { SharedTitle::Custom(title) => Some(title), SharedTitle::Stock(_) => None })) {
            if titles.len() < MAX_TITLES && !titles.contains(&title) { titles.push(title); }
        }
        let mut text = format!("HbxLive.titles={}\n", titles.len());
        for (i, title) in titles.iter().enumerate() { text.push_str(&format!("HbxLive.decal-asset.TITLE-{i}={}\n", title.line())); }
        let mut any = false;
        for (player, title) in &self.shared {
            let known = match title { SharedTitle::Stock(_) => true, SharedTitle::Custom(title) => titles.contains(&title) };
            let plain = player.len() <= 80 && player.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'|' | b'_' | b'-'));
            if !known || !plain { continue; }
            any = true;
            // The game asks with the ID in capitals.
            text.push_str(&format!("HbxLive.decal-asset.PTITLE-{}={}\n", player.to_ascii_uppercase(), title.id()));
        }
        text.push_str(&format!("HbxLive.titles-shared={}\n", u8::from(any)));
        text
    }
}

/// Tell the game which titles exist. Writes only when they changed.
pub fn set_titles(cooked: &Path, titles: Titles) -> Result<(), String> {
    static WRITTEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::Relaxed;
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings: Settings = values();
    // The file can still name titles from the last time Hebnix ran.
    let stale = !WRITTEN.load(Relaxed) && cooked.parent().and_then(|parent| std::fs::read_to_string(parent.join(FILE)).ok())
        .is_some_and(|text| text.contains("\nHbxLive.titles"));
    if settings.titles != titles || stale {
        settings.titles = titles;
        write_settings(cooked, settings)?;
    }
    WRITTEN.store(true, Relaxed);
    Ok(())
}
pub fn titles() -> Titles { values().titles }
