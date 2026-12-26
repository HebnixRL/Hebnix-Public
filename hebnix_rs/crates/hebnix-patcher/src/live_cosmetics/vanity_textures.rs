//! Custom player banner and avatar border images. Each image is cooked into its
//! own pre-indexed asset slot; the live vanity hook draws it in place of the
//! texture of whichever banner or border is equipped.
use super::*;
use crate::upk_package::UpkPackage;

#[derive(Clone, Copy, PartialEq)]
pub enum Vanity {
    Banner,
    Border,
}

impl Vanity {
    /// The native canvas size of the game's own art.
    pub fn size(self) -> (u32, u32) {
        match self {
            Vanity::Banner => (420, 100),
            Vanity::Border => (120, 120),
        }
    }
    /// A stock package whose texture provides the layout for the new one.
    fn donor(self) -> (&'static str, &'static str) {
        match self {
            Vanity::Banner => ("PlayerBanner_DeepDish_SF.upk", "PlayerBanner_DeepDish.DeepDishSlice"),
            Vanity::Border => ("AvatarBorder_Default_SF.upk", "AvatarBorder_Default.StaticFrame"),
        }
    }
}

/// A copy of the donor package holding `image` at the banner or border size.
fn bake(cooked: &Path, kind: Vanity, image: &Path, staged: &Path) -> Result<(), String> {
    let mut reader = image::ImageReader::open(image)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let (width, height) = kind.size();
    let pixels = reader.decode().map_err(|e| e.to_string())?
        .resize_exact(width, height, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let (file, asset) = kind.donor();
    let mut package = UpkPackage::load(&super::super::game_path::resolve(cooked, file))?;
    let index = package.exports.iter().enumerate()
        .find(|(i, export)| package.asset_path(*i as i32 + 1).replace("_-2", "").eq_ignore_ascii_case(asset)
            && package.class_of(export).starts_with("Texture2D"))
        .map(|(i, _)| i)
        .ok_or_else(|| format!("{file} no longer has the texture {asset}"))?;
    let payload = super::super::cosmetic_thumbnail::bake_exact(&package, &package.exports[index], &pixels)?;
    package.replace_export_payload(index, &payload)?;
    std::fs::write(staged, package.repacked()?).map_err(|e| e.to_string())
}

/// Set the image for the banner or border, or with `None` go back to the
/// equipped item's own art. Works while the game is running.
pub fn set_vanity_image(cooked: &Path, kind: Vanity, image: Option<&Path>) -> Result<(), String> {
    let revision = match image {
        None => None,
        Some(image) => {
            require_live_decals(cooked).map_err(|e| e.replace("patching decals live", "using a custom image"))?;
            let base = crate::config::base_dir();
            let staging = base.join("live-vanity-staging").join(format!("{:016x}", rand::random::<u64>()));
            fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
            let (file, asset) = kind.donor();
            let staged = staging.join(file);
            let result = bake(cooked, kind, image, &staged).and_then(|()| {
                super::super::decal_patcher::publish_live_asset_from_caches(cooked, &base, &staged, asset, "Texture2D", cooked)
            });
            // Only our own file in the folder created above.
            let _ = fs::remove_file(staged);
            let _ = fs::remove_dir(staging);
            Some(result?)
        }
    };
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings = values();
    match kind {
        Vanity::Banner => settings.banner_texture = revision,
        Vanity::Border => settings.border_texture = revision,
    }
    write_settings(cooked, settings)
}
