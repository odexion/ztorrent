//! What can go wrong between a torrent and the disk it lives on: files moved or
//! deleted behind its back, a disk that fills up, a folder that cannot be
//! written to. Each is found here and put into words the list can show.

use crate::paths::safe_join;
use crate::torrent::{PART_SUFFIX, Torrent, strip_part};
use std::path::{Path, PathBuf};
use ztorrent_lt_sys::fault;

/// Space that has to be free before a torrent stopped by a full disk goes on by
/// itself, unless it needs less. Going on at the first free byte would only fill
/// the disk again.
pub const ROOM_TO_RESUME: u64 = 512 * 1024 * 1024;

/// The files of a torrent that should be on disk, copied out so they can be
/// looked for on another thread: a network drive can take seconds to answer.
#[derive(Clone, Debug)]
pub struct Expected {
    save_path: PathBuf,
    /// Relative path, and whether libtorrent may be keeping its data in the
    /// torrent's `.parts` file instead.
    files: Vec<(String, bool)>,
    parts_file: Option<PathBuf>,
}

/// Every wanted file some of which has been downloaded, as last recorded.
pub fn expected(t: &Torrent) -> Expected {
    expected_in(t, Path::new(&t.rec.save_path))
}

/// The same files, were the torrent's folder `save_path`.
fn expected_in(t: &Torrent, save_path: &Path) -> Expected {
    let save_path = save_path.to_path_buf();
    let files = t
        .rec
        .files
        .iter()
        .flatten()
        .enumerate()
        .filter(|(i, f)| f.length > 0 && f.downloaded > 0 && t.priority(*i) != 0)
        // A file skipped until now has only the ends that shared a piece with its
        // neighbours, and those are in the .parts file, not under its own name.
        .map(|(_, f)| (strip_part(&f.path).to_string(), f.downloaded < 2 * t.rec.piece_length))
        .collect();
    let parts_file = t.rec.info_hash.as_ref().map(|h| save_path.join(format!(".{h}.parts")));
    Expected { save_path, files, parts_file }
}

/// The save folder to use when the user says a torrent's files are in `chosen`,
/// or which of them are not there. Choosing the torrent's own folder is as natural
/// as choosing the one it is in, so that works too.
pub fn locate(t: &Torrent, chosen: &Path) -> Result<PathBuf, String> {
    let inside = expected_in(t, chosen);
    let gone = inside.gone();
    if gone.is_empty() {
        return Ok(chosen.to_path_buf());
    }
    if let Some(parent) = chosen.parent()
        && expected_in(t, parent).gone().is_empty()
    {
        return Ok(parent.to_path_buf());
    }
    let what = match gone[..] {
        [one] => one.to_string(),
        _ if gone.len() == inside.files.len() => "its files".to_string(),
        _ => format!("{} of its files, {} among them,", gone.len(), gone[0]),
    };
    let verb = if gone.len() == 1 { "is" } else { "are" };
    Err(format!("{what} {verb} not in {}", chosen.display()))
}

impl Expected {
    /// The files that are not on disk.
    fn gone(&self) -> Vec<&str> {
        let has_parts = self.parts_file.as_ref().is_some_and(|p| p.exists());
        self.files
            .iter()
            .filter(|(rel, maybe_parts)| !(*maybe_parts && has_parts) && !on_disk(&self.save_path, rel))
            .map(|(rel, _)| rel.as_str())
            .collect()
    }

    /// None when everything is where it should be, otherwise what to tell the user.
    pub fn missing(&self) -> Option<String> {
        if self.files.is_empty() {
            return None;
        }
        let gone = self.gone();
        let folder = self.save_path.display();
        if gone.is_empty() {
            None
        } else if !self.save_path.exists() {
            Some(format!("Folder not found: {folder}. Connect its drive and press Start, or use Set Location if it moved."))
        } else if gone.len() == self.files.len() {
            Some(format!("Files not found in {folder}. Use Set Location if they moved, or Force Re-Check to download again."))
        } else if let [one] = gone[..] {
            Some(format!("File not found: {one}. Put it back and press Start, or Force Re-Check to download it again."))
        } else {
            Some(format!("{} files not found, {} among them. Put them back and press Start, or Force Re-Check to download again.", gone.len(), gone[0]))
        }
    }
}

fn on_disk(save_path: &Path, rel: &str) -> bool {
    // A path that leaves the folder is never ours to look for, so never missing.
    let Some(path) = safe_join(save_path, rel) else { return true };
    let part = PathBuf::from(format!("{}{PART_SUFFIX}", path.display()));
    // The final name is looked at again last: the file may have been given it
    // between the two looks.
    path.exists() || part.exists() || path.exists()
}

/// A disk error in words. `raw` is the system's own message, which names the file.
pub fn describe(code: i64, raw: &str, save_path: &str) -> String {
    match code {
        fault::DISK_FULL => format!("Disk full. Free up space where {save_path} is and it goes on by itself."),
        fault::NOT_FOUND => format!("File not found. It was moved, renamed or deleted. {raw}"),
        fault::NO_PERMISSION => format!("Not allowed to use {save_path}. Check the folder's permissions, then press Start. {raw}"),
        fault::FILE_TOO_LARGE => format!("This disk's format cannot hold a file this large. {raw}"),
        _ => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ztorrent_core::{FileSnap, TorrentRecord};

    fn torrent(dir: &Path, files: &[(&str, u64)]) -> Torrent {
        Torrent::new(TorrentRecord {
            info_hash: Some("ab".repeat(20)),
            save_path: dir.to_string_lossy().into_owned(),
            piece_length: 10,
            files: Some(files.iter().map(|(p, d)| FileSnap { path: p.to_string(), length: 100, downloaded: *d, ..Default::default() }).collect()),
            ..Default::default()
        })
    }

    #[test]
    fn missing_files_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("T")).unwrap();
        std::fs::write(dir.path().join("T/a"), b"x").unwrap();
        std::fs::write(dir.path().join("T/b.part"), b"x").unwrap();
        let mut t = torrent(dir.path(), &[("T/a", 100), ("T/b", 50), ("T/never-started", 0)]);
        assert_eq!(expected(&t).missing(), None, "final name, .part name, and nothing downloaded yet");

        std::fs::remove_file(dir.path().join("T/a")).unwrap();
        assert!(expected(&t).missing().unwrap().starts_with("File not found: T/a."));
        t.rec.priorities.insert(0, 0);
        assert_eq!(expected(&t).missing(), None, "a file no longer wanted is not missed");
        t.rec.priorities.clear();

        std::fs::remove_file(dir.path().join("T/b.part")).unwrap();
        assert!(expected(&t).missing().unwrap().starts_with("Files not found in "));
        t.rec.save_path = dir.path().join("unplugged").to_string_lossy().into_owned();
        assert!(expected(&t).missing().unwrap().starts_with("Folder not found: "));
    }

    #[test]
    fn the_ends_of_a_skipped_file_live_in_the_parts_file() {
        let dir = tempfile::tempdir().unwrap();
        let t = torrent(dir.path(), &[("T/a", 12)]);
        assert!(expected(&t).missing().is_some());
        std::fs::write(dir.path().join(format!(".{}.parts", "ab".repeat(20))), b"x").unwrap();
        assert_eq!(expected(&t).missing(), None);
    }
}
