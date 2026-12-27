#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

const TOPS: [&str; 3] = ["content", "PlatformContent", "ExtraContent"];
pub const MAX_MOD_BYTES: u64 = 1 << 30;
pub const MAX_FILES: usize = 20_000;
pub const MAX_FILE_BYTES: u64 = 256 << 20;
const MAX_PATH: usize = 140;
const MAX_JSON_BYTES: usize = 64 << 10;
pub const META_FILE: &str = "mod.json";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Meta {
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
}

impl Meta {
    pub fn clean(self) -> Self {
        Meta {
            name: clip(&self.name, 60),
            author: clip(&self.author, 40),
            version: clip(&self.version, 20),
            description: clip(&self.description, 300),
        }
    }
}

fn clip(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_owned()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Unzipped {
    pub files: u32,
    pub bytes: u64,
    pub skipped: u32,
    pub meta: Meta,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Outside,
    Name,
    Type,
}

pub fn checked_path(raw: &str) -> std::result::Result<String, Refused> {
    let parts: Vec<&str> = raw.split(['/', '\\']).collect();
    if parts.len() < 2 {
        return Err(Refused::Outside);
    }
    let top = TOPS.iter().find(|t| t.eq_ignore_ascii_case(parts[0])).ok_or(Refused::Outside)?;
    if !parts.iter().all(|p| good_part(p)) {
        return Err(Refused::Name);
    }
    let path = std::iter::once(*top).chain(parts[1..].iter().copied()).collect::<Vec<_>>().join("/");
    if path.len() > MAX_PATH {
        return Err(Refused::Name);
    }
    let ext = parts[parts.len() - 1].rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).ok_or(Refused::Type)?;
    let kind = kind_of(&ext).ok_or(Refused::Type)?;
    if kind == Kind::FontFamily && !path.to_ascii_lowercase().starts_with("content/fonts/families/") {
        return Err(Refused::Type);
    }
    Ok(path)
}

fn good_part(p: &str) -> bool {
    let plain = !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b" _.()-".contains(&b));
    let short = p.as_bytes().windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit());
    let stem = p.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    plain && !short && !device && !p.ends_with(['.', ' ']) && p != "." && p != ".."
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Image,
    Mesh,
    Sound,
    Font,
    FontFamily,
}

fn kind_of(ext: &str) -> Option<Kind> {
    Some(match ext {
        "png" | "jpg" | "jpeg" | "dds" | "ktx" | "tex" => Kind::Image,
        "mesh" => Kind::Mesh,
        "ogg" | "mp3" | "wav" => Kind::Sound,
        "ttf" | "otf" | "ttc" => Kind::Font,
        "json" => Kind::FontFamily,
        _ => return None,
    })
}

fn magic_ok(kind: Kind, head: &[u8]) -> bool {
    let starts = |m: &[u8]| head.starts_with(m);
    match kind {
        Kind::Image => starts(b"\x89PNG\r\n\x1a\n") || starts(b"\xff\xd8\xff") || starts(b"DDS ") || starts(b"\xabKTX"),
        Kind::Mesh => starts(b"version "),
        Kind::Sound => {
            starts(b"OggS")
                || starts(b"ID3")
                || (head.len() > 1 && head[0] == 0xff && head[1] & 0xe0 == 0xe0)
                || (starts(b"RIFF") && head.get(8..12) == Some(b"WAVE"))
        }
        Kind::Font => starts(b"\0\x01\0\0") || starts(b"OTTO") || starts(b"ttcf") || starts(b"true"),
        Kind::FontFamily => starts(b"{") || starts(b"\xef\xbb\xbf{"),
    }
}

fn family_ok(bytes: &[u8]) -> bool {
    fn ids_ok(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(o) => o.iter().all(|(k, v)| match (k.as_str(), v) {
                ("assetId", serde_json::Value::String(s)) => s.starts_with("rbxasset://fonts/") && !s.contains(".."),
                ("assetId", _) => false,
                _ => ids_ok(v),
            }),
            serde_json::Value::Array(a) => a.iter().all(ids_ok),
            _ => true,
        }
    }
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    serde_json::from_slice::<serde_json::Value>(text).is_ok_and(|v| ids_ok(&v))
}

fn take(src: &mut impl Read, rel: &str, dest: &Path, budget: &mut u64) -> Result<bool> {
    let kind = rel
        .rsplit_once('.')
        .and_then(|(_, e)| kind_of(&e.to_ascii_lowercase()))
        .ok_or_else(|| AppError::Internal(format!("{rel} wasn't checked")))?;
    let mut head = Vec::with_capacity(16);
    src.take(16).read_to_end(&mut head)?;
    if kind == Kind::FontFamily {
        let mut all = head;
        src.take(MAX_JSON_BYTES as u64).read_to_end(&mut all)?;
        if all.len() > MAX_JSON_BYTES || !family_ok(&all) {
            return Ok(false);
        }
        head = all;
    } else if !magic_ok(kind, &head) {
        return Ok(false);
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut out = File::create_new(dest)?;
    out.write_all(&head)?;
    let limit = MAX_FILE_BYTES.min(*budget);
    let rest = io::copy(&mut src.take(limit.saturating_sub(head.len() as u64) + 1), &mut out)?;
    let size = head.len() as u64 + rest;
    if size > limit {
        return Err(too_big());
    }
    *budget -= size;
    Ok(true)
}

fn too_big() -> AppError {
    AppError::Invalid(tr!("That modpack is too big: at most 1 GB, 20,000 files and 256 MB per file."))
}

fn wrapper(names: &[String]) -> Option<String> {
    let first = names.iter().find(|n| n.contains(['/', '\\']))?.split(['/', '\\']).next()?.to_owned();
    let all = names.iter().all(|n| n.split(['/', '\\']).next() == Some(&first) && n.len() > first.len());
    (all && !TOPS.iter().any(|t| t.eq_ignore_ascii_case(&first))).then_some(first)
}

fn strip<'a>(name: &'a str, wrap: Option<&str>) -> &'a str {
    match wrap {
        Some(w) => name.get(w.len() + 1..).unwrap_or(""),
        None => name,
    }
}

pub fn unzip(zip: &Path, dest: &Path) -> Result<Unzipped> {
    let file = File::open(zip)?;
    if file.metadata()?.len() > MAX_MOD_BYTES {
        return Err(too_big());
    }
    let mut archive =
        zip::ZipArchive::new(file).map_err(|_| AppError::Invalid(tr!("That isn't a zip file RoALT can read.")))?;
    if archive.len() > MAX_FILES {
        return Err(too_big());
    }
    let names: Vec<String> =
        (0..archive.len()).filter_map(|i| archive.name_for_index(i)?.ok().map(|n| n.into_owned())).collect();
    let wrap = wrapper(&names);
    let mut out = Unzipped::default();
    let mut seen = HashSet::new();
    let mut budget = MAX_MOD_BYTES;
    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(zip::result::ZipError::UnsupportedArchive(zip::result::ZipError::PASSWORD_REQUIRED)) => {
                out.skipped += 1;
                continue;
            }
            Err(zip::result::ZipError::UnsupportedArchive(_)) => {
                return Err(AppError::Invalid(tr!(
                    "That zip is packed in a way RoALT can't read. Re-zip it as a normal zip."
                )));
            }
            Err(e) => return Err(AppError::Invalid(tr!("That zip is damaged: {why}", why = e))),
        };
        if entry.is_dir() {
            continue;
        }
        let full =
            entry.name().map_err(|e| AppError::Invalid(tr!("That zip is damaged: {why}", why = e)))?.into_owned();
        let name = strip(&full, wrap.as_deref()).to_owned();
        if name.eq_ignore_ascii_case(META_FILE) {
            let mut text = Vec::new();
            entry.by_ref().take(16 << 10).read_to_end(&mut text)?;
            out.meta = serde_json::from_slice::<Meta>(&text).unwrap_or_default().clean();
            continue;
        }
        let Ok(rel) = checked_path(&name).map_err(|why| log::debug!("mod import: {name:?} skipped: {why:?}")) else {
            out.skipped += 1;
            continue;
        };
        if !seen.insert(rel.to_ascii_lowercase()) {
            out.skipped += 1;
            continue;
        }
        if take(&mut entry, &rel, &dest.join(&rel), &mut budget)? {
            out.files += 1;
        } else {
            log::debug!("mod import: {rel:?} skipped: its bytes don't match its type");
            out.skipped += 1;
        }
    }
    out.bytes = MAX_MOD_BYTES - budget;
    Ok(out)
}

pub fn files_in(dir: &Path, max: usize) -> Result<Vec<String>> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>, max: usize) -> Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let meta = std::fs::symlink_metadata(e.path())?;
            if is_reparse(&meta) {
                return Err(AppError::Invalid(tr!("A modpack folder holds a link, which modpacks can't.")));
            }
            if meta.is_dir() {
                walk(base, &e.path(), out, max)?;
            } else if meta.is_file() {
                let rel = e
                    .path()
                    .strip_prefix(base)
                    .map_err(|e| AppError::Internal(e.to_string()))?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
            if out.len() > max {
                return Err(too_big());
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out, max)?;
    Ok(out)
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn still_ok(dir: &Path, rel: &str) -> bool {
    if checked_path(rel).as_deref() != Ok(rel) {
        return false;
    }
    let Some(kind) = rel.rsplit_once('.').and_then(|(_, e)| kind_of(&e.to_ascii_lowercase())) else { return false };
    let Ok(mut f) = File::open(dir.join(rel)) else { return false };
    let mut head = Vec::with_capacity(MAX_JSON_BYTES + 1);
    let cap = if kind == Kind::FontFamily { MAX_JSON_BYTES as u64 + 1 } else { 16 };
    if Read::by_ref(&mut f).take(cap).read_to_end(&mut head).is_err() {
        return false;
    }
    if kind == Kind::FontFamily { head.len() <= MAX_JSON_BYTES && family_ok(&head) } else { magic_ok(kind, &head) }
}

pub fn zip_to(dir: &Path, meta: &Meta, dest: &Path) -> Result<()> {
    let tmp = dest.with_extension("zip.roalt");
    let done = (|| -> Result<()> {
        let mut w = zip::ZipWriter::new(File::create(&tmp)?);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let bad = |e: zip::result::ZipError| AppError::Internal(e.to_string());
        w.start_file(META_FILE, opts).map_err(bad)?;
        w.write_all(&serde_json::to_vec_pretty(meta).map_err(|e| AppError::Internal(e.to_string()))?)?;
        for rel in files_in(dir, MAX_FILES + 1)?.into_iter().filter(|r| !r.eq_ignore_ascii_case(META_FILE)) {
            w.start_file(rel.as_str(), opts).map_err(bad)?;
            io::copy(&mut File::open(dir.join(&rel))?, &mut w)?;
        }
        w.finish().map_err(bad)?;
        crate::launcher::client_settings::retry(|| std::fs::rename(&tmp, dest))?;
        Ok(())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

pub fn file_name(name: &str) -> String {
    let clean: String =
        name.chars().map(|c| if c.is_alphanumeric() || " _-().".contains(c) { c } else { '_' }).collect();
    let clean = clean.trim().trim_end_matches('.').to_owned();
    if clean.is_empty() { "mod.zip".into() } else { format!("{clean}.zip") }
}

pub fn under(dir: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(dir.to_path_buf(), |p, part| p.join(part))
}
