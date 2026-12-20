//! The game's own Flash menus, with the LAN controls added. The Workshop menu
//! gets a tickbox per map, a search box, and right-click / Y to host; the LAN
//! browser gets a sync button (right-click / Y) that fetches the hosted map.
//! A movie is stored as the RawData of an export in its GFX package. Only the
//! vanilla movie is patched; the original package is kept in the backups
//! folder and put back on restore.
use super::{backup_guard, game_path, upk_package::UpkPackage};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

pub(super) struct Movie {
    pub(super) package: &'static str,
    pub(super) export: &'static str,
    /// the patched movie, built from the vanilla one (see assets/*/README.md)
    pub(super) patched: &'static [u8],
    /// sha256 of the vanilla movie this was built from
    pub(super) vanilla: &'static str,
}


const MOVIES: [Movie; 2] = [
    Movie {
        package: "GFX_WorkshopMenu_SF.upk",
        export: "GFX_WorkshopMenu.WorkshopMenu",
        patched: include_bytes!("../../hebnix-app/assets/workshop-menu/workshop_menu_ui.swf"),
        vanilla: "c0fcdf7ae15e167708ce92a52a01fe9d448e3718231f793dc1f114b1c4aa0ec4",
    },
    Movie {
        package: "GFX_ServerBrowserMenu_SF.upk",
        export: "GFX_ServerBrowserMenu.ServerBrowserMenu",
        patched: include_bytes!("../../hebnix-app/assets/lan-browser/lan_browser_ui.swf"),
        vanilla: "49cb7605a97ae0a5da10b975fca1220f0a61d281fca98c976c260613a65913ac",
    },
];

/// Earlier Hebnix builds of these movies, with and without the downloader (it
/// could be turned off before v28).
/// They differ from the current build in the constant pool, which the ABC
/// merge cannot carry over, so they are replaced outright.
const OLD_BUILDS: [&str; 8] = [
    // workshop menu v32, whose downloader search only filtered the maps Hebnix had listed
    "0eebd200f0408b8ccc3f70dc44b5ea7257d9dfaa3971f4cf850488afd60ea803",
    // workshop menu v31
    "53810c75ac32b7c7c51cd6c1576fd4266ebbca0a9c2df13f3a84a04f3a63f25e",
    // workshop menu v26
    "6e04c6d0cc9c8869c8193587d13e3ca4c712211596606d51b27c706eb6787a7d",
    "e2068f6d87aa6104dd99f97172316ad691d2994de8c54f9e2f4778057a690bdf",
    // workshop menu v27, also shipped as v30
    "30f5385a098aaf86a0c6094a2f4f149b81adeb9d61e82d481482f1f06bf50fc9",
    "22721be897c265656226a4c86b0ff67e8dec790fb57b4ef715ac9ebc7debe5f7",
    // workshop menu v28
    "7a5bcdb9f4bca33dfea35f1a37c007bdf07001a6823c9cefaaabccc0db555462",
    // workshop menu v29
    "8e256378a082401468014d7708a2264c2cd64b443f7e53c0c0e346348ee1a66b",
];

pub(super) fn managed_movie(file: &str, upk: &UpkPackage, index: usize) -> Option<&'static Movie> {
    MOVIES.iter().find(|movie| {
        file.eq_ignore_ascii_case(movie.package)
            && upk.find_object(movie.export) == i32::try_from(index + 1).ok()
    })
}

/// the movie as the uncompressed FWS form, with its length field matching its size
fn normal(swf: &[u8]) -> Vec<u8> {
    let mut swf = swf.to_vec();
    if swf.len() >= 8 {
        if matches!(&swf[..3], b"CFX" | b"CWS") {
            swf[..3].copy_from_slice(b"CWS");
        } else {
            swf[..3].copy_from_slice(b"FWS");
            let len = swf.len() as u32;
            swf[4..8].copy_from_slice(&len.to_le_bytes());
        }
    }
    swf
}

/// where `export`'s movie sits in `package`: export index, property tag offset,
/// start of the array data and its size
fn locate(upk: &UpkPackage, package: &str, export: &str) -> Result<(usize, usize, usize, usize), String> {
    let index = upk
        .find_object(export)
        .and_then(|object| usize::try_from(object).ok()?.checked_sub(1))
        .filter(|&index| index < upk.exports.len())
        .ok_or_else(|| format!("{export} not found in {package}"))?;
    let (props, _) = upk.serialized_props(&upk.exports[index])?;
    let raw = props
        .iter()
        .find(|p| p.name == "RawData" && p.tag_type == "ArrayProperty")
        .ok_or_else(|| format!("{package} has no RawData"))?;
    if raw.value_offset != raw.tag_offset + 24 {
        return Err(format!("{package} has an unexpected layout"));
    }
    Ok((index, raw.tag_offset, raw.value_offset, raw.size))
}

pub(super) fn read_movie(upk: &UpkPackage, package: &str, export: &str) -> Result<Vec<u8>, String> {
    let (index, _, value, size) = locate(upk, package, export)?;
    let entry = &upk.exports[index];
    let bytes = &upk.image[entry.serial_offset..entry.serial_offset + entry.serial_size];
    bytes
        .get(value + 4..value + size)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| format!("{package} is truncated"))
}

pub(super) fn swap_movie(upk: &mut UpkPackage, package: &str, export: &str, swf: &[u8]) -> Result<(), String> {
    let (index, tag, value, size) = locate(upk, package, export)?;
    let entry = &upk.exports[index];
    let old = upk.image[entry.serial_offset..entry.serial_offset + entry.serial_size].to_vec();
    let mut swf = normal(swf);
    let signature = if swf.starts_with(b"CWS") { b"CFX" } else { b"GFX" };
    swf[..3].copy_from_slice(signature);
    let len = swf.len() as u32;
    let mut bytes = old[..value].to_vec();
    bytes[tag + 16..tag + 20].copy_from_slice(&(len + 4).to_le_bytes());
    bytes.extend(len.to_le_bytes());
    bytes.extend(swf);
    bytes.extend_from_slice(&old[value + size..]);
    upk.replace_title_export(index, &bytes)
}

pub(super) fn digest(swf: &[u8]) -> String {
    Sha256::digest(normal(swf))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Movie {
    fn is_patched(&self, current: &str) -> bool {
        current == digest(self.patched) || OLD_BUILDS.contains(&current)
    }

    pub(super) fn has_known_movie(&self, upk: &UpkPackage) -> bool {
        self.movie(upk).is_ok_and(|swf| {
            let current = digest(&swf);
            current == self.vanilla || self.is_patched(&current)
        })
    }

    /// Append-only updates can leave the original movie in the package.
    /// Only recover bytes that match this patch's exact vanilla digest.
    fn retained_vanilla(&self, upk: &UpkPackage) -> Option<Vec<u8>> {
        for (at, signature) in upk.image.windows(3).enumerate() {
            if signature != b"GFX" && signature != b"FWS" {
                continue;
            }
            let Some(header) = upk.image.get(at..at + 8) else {
                continue;
            };
            let size = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
            if size < 8 {
                continue;
            }
            let Some(bytes) = at.checked_add(size).and_then(|end| upk.image.get(at..end)) else {
                continue;
            };
            if digest(bytes) == self.vanilla {
                return Some(bytes.to_vec());
            }
        }
        None
    }

    fn locate(&self, upk: &UpkPackage) -> Result<(usize, usize, usize, usize), String> {
        locate(upk, self.package, self.export)
    }

    pub(super) fn movie(&self, upk: &UpkPackage) -> Result<Vec<u8>, String> {
        read_movie(upk, self.package, self.export)
    }

    /// the package with the movie swapped, saved to a new file
    pub(super) fn with_movie(
        &self,
        upk: &mut UpkPackage,
        swf: &[u8],
        out: &Path,
    ) -> Result<(), String> {
        self.replace_movie(upk, swf)?;
        upk.save_fast(out)
    }

    pub(super) fn replace_movie(&self, upk: &mut UpkPackage, swf: &[u8]) -> Result<(), String> {
        swap_movie(upk, self.package, self.export, swf)
    }

    /// whether the live package holds the patched movie
    pub(super) fn status(&self, cooked: &Path) -> bool {
        UpkPackage::load(&game_path::resolve(cooked, self.package))
            .and_then(|upk| {
                let swf = self.movie(&upk)?;
                if self.is_patched(&digest(&swf)) {
                    return Ok(true);
                }
                Ok(self.clean_movie(&self.backup_path(&cooked.join("Backups")))
                    .is_some_and(|vanilla| self.remove_from_movie(&swf, &vanilla).is_ok_and(|edit| edit.is_some())))
            })
            .unwrap_or(false)
    }

    fn remove_from_movie(&self, current: &[u8], vanilla: &[u8]) -> Result<Option<Vec<u8>>, String> {
        super::title_patcher::movie::apply_template(current, self.patched, vanilla)
    }

    /// one marker per movie, so one movie's check can't vouch for the other's backup
    pub(super) fn marker(&self) -> String {
        format!("{}.build.sha256", self.package)
    }

    fn is_backup(&self, name: &str) -> bool {
        name == format!("{}.bak", self.package)
    }

    /// not named like the package: the game scans subfolders and would load a
    /// same-named backup instead of the live file ("Ambiguous package name")
    fn backup_path(&self, backups: &Path) -> std::path::PathBuf {
        let old = backups.join(self.package);
        let backup = backups.join(format!("{}.bak", self.package));
        if old.is_file() && !backup.is_file() {
            let _ = fs::rename(old, &backup);
        }
        backup
    }

    pub(super) fn clean_movie(&self, path: &Path) -> Option<Vec<u8>> {
        let package = UpkPackage::load(path).ok()?;
        let movie = self.movie(&package).ok()?;
        (digest(&movie) == self.vanilla).then_some(movie)
    }

    pub(super) fn recover_original(&self, cooked: &Path, backups: &Path, live: &UpkPackage) -> Option<Vec<u8>> {
        let name = format!("{}.bak", self.package);
        self.clean_movie(&backups.join(&name))
            .or_else(|| self.retained_vanilla(live))
            .or_else(|| {
                let recovery = super::game_update::Recovery::load(cooked).ok()??;
                self.clean_movie(&recovery.archive(cooked).join(&name))
            })
            .or_else(|| self.clean_movie(&super::title_patcher::original_movie_package(cooked, self.package)))
    }

    /// Recover only the movie, keeping the live package's other exports.
    pub(super) fn apply(&self, cooked: &Path, backups: &Path) -> Result<(), String> {
        let live = game_path::resolve(cooked, self.package);
        let source_digest = super::profile_pictures::file_digest(&live)?;
        let desired = self.patched;
        let cache_scope = format!("workshop-movie-v1-{}-{}", self.package, digest(desired));
        let backup = self.backup_path(backups);
        if backup.is_file() && backup_guard::check(cooked, backups, &self.marker(), |name| self.is_backup(name)).is_ok() {
            if let Some(bytes) = super::package_cache::get(&cache_scope, &source_digest) {
                if hebnix_sdk::process::is_rocket_league_running() { return Err("Close Rocket League before changing the in-game menu".into()); }
                if super::profile_pictures::file_digest(&live)? != source_digest { return Err("Menu package changed during cached preparation".into()); }
                if digest(&bytes) != source_digest { super::upk_history::replace(&live, &bytes)?; }
                return Ok(());
            }
        }
        let mut upk = UpkPackage::load(&live)?;
        let current = self.movie(&upk)?;
        let current_hash = digest(&current);
        let already_current = current_hash == digest(desired);
        if already_current
            && backup_guard::check(cooked, backups, &self.marker(), |name| self.is_backup(name))
                .is_ok()
            && self.clean_movie(&backup).is_some()
        {
            if let Ok(bytes) = fs::read(&live) {
                if digest(&bytes) == source_digest { super::package_cache::remember(&cache_scope, &source_digest, &bytes); }
            }
            return Ok(());
        }
        let vanilla = if current_hash == self.vanilla {
            Some(current.clone())
        } else {
            self.clean_movie(&backup)
                .or_else(|| self.clean_movie(&backups.join(self.package)))
                .or_else(|| self.retained_vanilla(&upk))
                .or_else(|| {
                    let recovery = super::game_update::Recovery::load(cooked).ok()??;
                    if !self.is_patched(&current_hash) {
                        return None;
                    }
                    self.clean_movie(&recovery.archive(cooked).join(format!("{}.bak", self.package)))
                })
                .or_else(|| {
                    let (index, _, offset, _) = self.locate(&upk).ok()?;
                    let movie = super::title_patcher::legacy_workshop_movie(
                        cooked, self.package, &upk, index, offset,
                    )?;
                    (digest(&movie) == self.vanilla).then_some(movie)
                })
                .or_else(|| self.clean_movie(&super::title_patcher::original_movie_package(cooked, self.package)))
        }
        .ok_or_else(|| format!(
            "{} has no recoverable original movie compatible with this patch (installed movie SHA-256 {}). With Rocket League closed, verify the game files in your launcher, then use Update Workshop patch.",
            self.package, current_hash
        ))?;

        let merged = if already_current {
            None
        } else if current_hash == self.vanilla || self.is_patched(&current_hash) {
            Some(desired.to_vec())
        } else {
            let baseline = self.remove_from_movie(&current, &vanilla).ok().flatten();
            super::title_patcher::movie::apply_template(
                baseline.as_deref().unwrap_or(&current), &vanilla, desired,
            ).map_err(|error| format!("{}: {error}", self.package))?
        };
        backup_guard::prepare(cooked, backups, &self.marker(), |name| self.is_backup(name))?;
        if self.clean_movie(&backup).is_none() {
            let temp = backup.with_extension("recovery.tmp");
            let saved = if current_hash == self.vanilla {
                fs::copy(&live, &temp)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            } else {
                self.with_movie(&mut upk, &vanilla, &temp)
            };
            let result = saved.and_then(|()| {
                self.clean_movie(&temp)
                    .ok_or_else(|| format!("Recovered {} failed validation", self.package))?;
                fs::rename(&temp, &backup).map_err(|e| {
                    format!("Could not save the restore copy of {}: {e}", self.package)
                })
            });
            let _ = fs::remove_file(&temp);
            result?;
        }
        if let Some(merged) = merged {
            if super::profile_pictures::file_digest(&live)? != source_digest { return Err("Menu package changed during preparation".into()); }
            self.install_movie(cooked, &mut upk, &merged)?;
        }
        Ok(())
    }

    pub(super) fn install_movie(
        &self,
        cooked: &Path,
        upk: &mut UpkPackage,
        desired: &[u8],
    ) -> Result<(), String> {
        let live = game_path::resolve(cooked, self.package);
        let temp = cooked.join(format!("{}.workshop.tmp", self.package));
        let before = fs::read(&live).map_err(|error| error.to_string())?;
        let result = self.with_movie(upk, desired, &temp).and_then(|()| {
            let saved = UpkPackage::load(&temp)?;
            if digest(&self.movie(&saved)?) == digest(desired) {
                drop(saved);
                let staged = fs::read(&temp).map_err(|error| error.to_string())?;
                let scope = format!("workshop-movie-v1-{}-{}", self.package, digest(desired));
                super::package_cache::remember(&scope, &digest(&before), &staged);
                if hebnix_sdk::process::is_rocket_league_running() { return Err("Close Rocket League before installing menu changes".into()); }
                if fs::read(&live).map_err(|error| error.to_string())? != before {
                    return Err(format!("{} changed while preparing the menu patch", self.package));
                }
                fs::rename(&temp, &live)
                    .map_err(|e| format!("Could not write {}: {e}", self.package))
            } else {
                Err(format!("Patched {} failed validation", self.package))
            }
        });
        let _ = fs::remove_file(&temp);
        result
    }

    /// Restore only the backed-up movie and keep other package exports.
    pub(super) fn restore(&self, cooked: &Path, backups: &Path) -> Result<(), String> {
        let backup = self.backup_path(backups);
        let mut live = UpkPackage::load(&game_path::resolve(cooked, self.package))?;
        let current = self.movie(&live)?;
        let current_hash = digest(&current);
        if current_hash != self.vanilla {
            let Some(vanilla) = self.recover_original(cooked, backups, &live) else {
                if backup.is_file() || self.is_patched(&current_hash) {
                    return Err(format!("No verified original menu for {} to restore", self.package));
                }
                return Ok(());
            };
            if self.is_patched(&current_hash) {
                self.install_movie(cooked, &mut live, &vanilla)?;
            } else if backup.is_file() {
                if let Some(merged) = self.remove_from_movie(&current, &vanilla)? {
                    self.install_movie(cooked, &mut live, &merged)?;
                }
            }
        }
        let _ = fs::remove_file(backup);
        let _ = fs::remove_file(backups.join(self.marker()));
        Ok(())
    }
}

/// every menu is tried even when an earlier one fails; the errors come back together
fn each(op: impl Fn(&Movie) -> Result<(), String>) -> Result<(), String> {
    let errors: Vec<String> = MOVIES.iter().filter_map(|movie| op(movie).err()).collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Set when a movie went in, so a status read before that is stale.
static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn apply(cooked: &Path, backups: &Path) -> Result<(), String> {
    let _guard = super::title_patcher::UI_PATCH_LOCK
        .lock()
        .map_err(|_| "UI patch lock unavailable")?;
    each(|movie| movie.apply(cooked, backups))
        .inspect(|()| INSTALLED.store(true, std::sync::atomic::Ordering::Relaxed))
}

/// Whether a movie went in since the last call. The startup update runs beside
/// the Workshop page's first status read.
pub fn take_installed() -> bool {
    INSTALLED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Whether a live package still holds an earlier build of a patched movie, so the
/// installed menu is older than this Hebnix's REVISION.
pub fn outdated(cooked: &Path) -> bool {
    MOVIES.iter().any(|movie| {
        UpkPackage::load(&game_path::resolve(cooked, movie.package))
            .and_then(|upk| movie.movie(&upk))
            .is_ok_and(|swf| OLD_BUILDS.contains(&digest(&swf).as_str()))
    })
}

pub fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    let _guard = super::title_patcher::UI_PATCH_LOCK
        .lock()
        .map_err(|_| "UI patch lock unavailable")?;
    each(|movie| movie.restore(cooked, backups))
}
