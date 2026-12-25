//! Changes to the music library made from the website.
//!
//! Every change is made on disk first and then applied to the in-memory catalog, one change
//! at a time. Files are never overwritten, and names are cleaned so nothing can leave the
//! music folder.

use crate::{
    catalog::{Catalog, Collection, Track, collection_name, title_for},
    midi,
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{Mutex, watch};

const MAX_COLLECTION_NAME: usize = 60;
const MAX_FILE_STEM: usize = 100;
/// Besides letters and digits, these may appear in names; everything else becomes `_`.
const NAME_PUNCTUATION: &str = " -_.,()&'!#+";
const MAX_NAME_ATTEMPTS: usize = 99;

#[derive(Debug)]
pub enum EditError {
    /// The catalog comes from PostgreSQL, so the folders are not its source of truth.
    ReadOnly,
    /// The player's own account may not change this part of the music folder.
    NotWritable,
    NotFound(&'static str),
    Invalid(String),
    Conflict(String),
    Disk(anyhow::Error),
}

impl From<io::Error> for EditError {
    fn from(err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                Self::NotWritable
            }
            _ => Self::Disk(err.into()),
        }
    }
}

#[derive(Debug)]
pub struct Added {
    pub track: Track,
    /// The same song was already in that collection, so nothing new was saved.
    pub duplicate: bool,
}

/// The live catalog. Readers take a cheap snapshot; changes replace it as a whole.
#[derive(Clone)]
pub struct Library {
    current: Arc<RwLock<Arc<Catalog>>>,
    edit: Arc<Mutex<()>>,
    changes: Arc<watch::Sender<u64>>,
    writable: Arc<AtomicBool>,
}

impl Library {
    pub fn new(catalog: Catalog) -> Self {
        let from_files = catalog.report.source == "files";
        let writable = from_files && probe_writable(&catalog.root);
        if from_files && !writable {
            tracing::warn!(
                root = %catalog.root.display(),
                "the music folder is not writable by the player; editing from the website is off"
            );
        }
        Self {
            current: Arc::new(RwLock::new(Arc::new(catalog))),
            edit: Arc::new(Mutex::new(())),
            changes: Arc::new(watch::channel(0).0),
            writable: Arc::new(AtomicBool::new(writable)),
        }
    }

    pub fn snapshot(&self) -> Arc<Catalog> {
        self.current.read().expect("library lock").clone()
    }

    /// Whether songs and collections can be changed from the website right now.
    pub fn editable(&self) -> bool {
        self.writable.load(Ordering::Relaxed) && self.snapshot().report.source == "files"
    }

    /// Counts every change, so other open pages know to reload.
    pub fn version(&self) -> u64 {
        *self.changes.borrow()
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Run one change against the current catalog. The change returns the next catalog, or
    /// `None` when nothing changed.
    async fn edit<T, F>(&self, change: F) -> Result<T, EditError>
    where
        T: Send + 'static,
        F: FnOnce(&Catalog) -> Result<(Option<Catalog>, T), EditError> + Send + 'static,
    {
        let _turn = self.edit.lock().await;
        let current = self.snapshot();
        if current.report.source != "files" {
            return Err(EditError::ReadOnly);
        }
        if !self.writable.load(Ordering::Relaxed) {
            return Err(EditError::NotWritable);
        }
        let outcome = tokio::task::spawn_blocking(move || change(&current))
            .await
            .map_err(|err| EditError::Disk(err.into()))?;
        match outcome {
            Ok((next, value)) => {
                if let Some(next) = next {
                    *self.current.write().expect("library lock") = Arc::new(next);
                    self.changes.send_modify(|version| *version += 1);
                }
                Ok(value)
            }
            Err(err) => Err(err),
        }
    }

    pub async fn create_collection(&self, name: &str) -> Result<Collection, EditError> {
        let name = name.to_owned();
        self.edit(move |current| create_collection(current, &name))
            .await
    }

    pub async fn rename_collection(&self, id: &str, name: &str) -> Result<Collection, EditError> {
        let (id, name) = (id.to_owned(), name.to_owned());
        self.edit(move |current| rename_collection(current, &id, &name))
            .await
    }

    /// Only an empty collection can be deleted.
    pub async fn delete_collection(&self, id: &str) -> Result<(), EditError> {
        let id = id.to_owned();
        self.edit(move |current| delete_collection(current, &id))
            .await
    }

    pub async fn add_track(
        &self,
        collection_id: &str,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<Added, EditError> {
        let (collection_id, file_name) = (collection_id.to_owned(), file_name.to_owned());
        self.edit(move |current| add_track(current, &collection_id, &file_name, &bytes))
            .await
    }

    pub async fn move_track(
        &self,
        track_id: &str,
        collection_id: &str,
    ) -> Result<Track, EditError> {
        let (track_id, collection_id) = (track_id.to_owned(), collection_id.to_owned());
        self.edit(move |current| move_track(current, &track_id, &collection_id))
            .await
    }
}

/// Create and remove a file the way uploads do, to learn whether the sandbox allows it.
fn probe_writable(root: &Path) -> bool {
    let attempt = || -> io::Result<()> {
        let mut temp = tempfile::Builder::new()
            .prefix(".write-test-")
            .suffix(".tmp")
            .tempfile_in(root)?;
        temp.write_all(b"ok")?;
        let target = PathBuf::from(format!("{}.ok", temp.path().display()));
        match temp.persist_noclobber(&target) {
            Ok(_) => fs::remove_file(&target),
            Err(err) => Err(err.error),
        }
    };
    attempt().is_ok()
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

/// A name that is safe as one path component: letters, digits and a little punctuation, no
/// leading or trailing dots or spaces, and at least one letter or digit.
fn clean_name(input: &str, max_chars: usize) -> Option<String> {
    let mut out = String::new();
    for ch in input.chars() {
        let ch = if ch.is_alphanumeric() || NAME_PUNCTUATION.contains(ch) {
            ch
        } else if ch.is_whitespace() {
            ' '
        } else {
            '_'
        };
        if ch == ' ' && out.ends_with(' ') {
            continue;
        }
        out.push(ch);
    }
    let edge = |c: char| matches!(c, ' ' | '.' | '_');
    let shortened: String = out.trim_matches(edge).chars().take(max_chars).collect();
    let name = shortened.trim_matches(edge).to_owned();
    name.chars().any(char::is_alphanumeric).then_some(name)
}

/// The folder name for a collection. It must read back as the same name the website shows.
fn collection_folder_name(requested: &str) -> Result<String, EditError> {
    let invalid =
        || EditError::Invalid("Give the collection a name with a letter or number in it.".into());
    let mut name = clean_name(requested, MAX_COLLECTION_NAME).ok_or_else(invalid)?;
    if !name.contains(' ') {
        // Old folders use dashes for spaces, and the library shows those as spaces.
        name = clean_name(&name.replace('-', " "), MAX_COLLECTION_NAME).ok_or_else(invalid)?;
    }
    if collection_name(&name) != name {
        return Err(EditError::Invalid(
            "That name is reserved. Try a different one.".into(),
        ));
    }
    Ok(name)
}

fn ensure_name_free(current: &Catalog, name: &str, except: Option<&str>) -> Result<(), EditError> {
    let lower = name.to_lowercase();
    let taken = current
        .folders()
        .iter()
        .filter(|f| Some(f.id.as_str()) != except)
        .any(|f| f.name.to_lowercase() == lower || f.key.to_lowercase() == lower)
        || current
            .collections
            .iter()
            .filter(|c| Some(c.id.as_str()) != except)
            .any(|c| c.name.to_lowercase() == lower);
    if taken {
        return Err(EditError::Conflict(
            "There is already a collection with that name.".into(),
        ));
    }
    Ok(())
}

/// The folder for `key`, checked to be a real directory inside the music root.
fn checked_dir(root: &Path, key: &str) -> Result<PathBuf, EditError> {
    let dir = if key.is_empty() {
        root.to_path_buf()
    } else {
        root.join(key)
    };
    let meta = fs::symlink_metadata(&dir).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => EditError::NotFound("collection"),
        _ => err.into(),
    })?;
    if !meta.is_dir() {
        return Err(EditError::Invalid(
            "That collection is not a folder.".into(),
        ));
    }
    let canonical = dir.canonicalize()?;
    if !canonical.starts_with(root) {
        return Err(EditError::Invalid(
            "That collection is outside the music folder.".into(),
        ));
    }
    Ok(canonical)
}

fn numbered(stem: &str, extension: &str, attempt: usize) -> String {
    if attempt <= 1 {
        format!("{stem}.{extension}")
    } else {
        format!("{stem} ({attempt}).{extension}")
    }
}

fn split_name(file_name: &str) -> (String, String) {
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("mid");
    (stem.to_owned(), extension.to_owned())
}

/// The cleaned name, without extension, for an uploaded file.
fn upload_stem(file_name: &str) -> Result<String, EditError> {
    let base = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_name)
        .trim();
    let path = Path::new(base);
    let is_midi = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mid") || e.eq_ignore_ascii_case("midi"));
    if !is_midi {
        return Err(EditError::Invalid(
            "Only .mid and .midi files can be added.".into(),
        ));
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    Ok(clean_name(stem, MAX_FILE_STEM).unwrap_or_else(|| "Untitled".into()))
}

enum Written {
    Created(String),
    /// A file with exactly these bytes is already there under this name.
    Identical(String),
}

/// Save `bytes` as `stem.mid`, or `stem (2).mid` and so on if that name is taken by a
/// different file. An existing file is never replaced.
fn write_unique(dir: &Path, stem: &str, bytes: &[u8]) -> io::Result<Written> {
    for attempt in 1..=MAX_NAME_ATTEMPTS {
        let name = numbered(stem, "mid", attempt);
        let target = dir.join(&name);
        match fs::symlink_metadata(&target) {
            Ok(meta) => {
                if meta.is_file() && meta.len() == bytes.len() as u64 && fs::read(&target)? == bytes
                {
                    return Ok(Written::Identical(name));
                }
                continue;
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        // Complete the file under a hidden temporary name, then link it into place.
        let mut temp = tempfile::Builder::new()
            .prefix(".upload-")
            .suffix(".tmp")
            .tempfile_in(dir)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        set_mode(temp.path(), 0o644)?;
        match temp.persist_noclobber(&target) {
            Ok(_) => return Ok(Written::Created(name)),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Move a file without replacing anything. Falls back to a rename where links are not allowed.
fn move_file_noclobber(source: &Path, target: &Path) -> io::Result<()> {
    match fs::hard_link(source, target) {
        Ok(()) => {
            if let Err(err) = fs::remove_file(source) {
                let _ = fs::remove_file(target); // keep exactly one copy
                return Err(err);
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => {
            if fs::symlink_metadata(target).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(source, target)
        }
    }
}

fn create_collection(
    current: &Catalog,
    requested: &str,
) -> Result<(Option<Catalog>, Collection), EditError> {
    let name = collection_folder_name(requested)?;
    ensure_name_free(current, &name, None)?;
    let dir = current.root.join(&name);
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            return Err(EditError::Conflict(
                "There is already a folder with that name.".into(),
            ));
        }
        Err(err) => return Err(err.into()),
    }
    set_mode(&dir, 0o755)?;
    let mut next = current.clone();
    let folder = next.add_folder(&name, &name);
    let collection = next
        .collection(&folder.id)
        .cloned()
        .expect("new folder is a collection");
    Ok((Some(next), collection))
}

fn rename_collection(
    current: &Catalog,
    id: &str,
    requested: &str,
) -> Result<(Option<Catalog>, Collection), EditError> {
    let folder = current
        .folder(id)
        .cloned()
        .ok_or(EditError::NotFound("collection"))?;
    if folder.key.is_empty() {
        return Err(EditError::Invalid(
            "Loose songs in the library folder can't be renamed.".into(),
        ));
    }
    let leaf = collection_folder_name(requested)?;
    let unchanged = current
        .collection(id)
        .cloned()
        .expect("folder is a collection");
    let parent = Path::new(&folder.key)
        .parent()
        .filter(|p| !p.as_os_str().is_empty());
    let new_key = match parent {
        Some(parent) => parent.join(&leaf).to_string_lossy().into_owned(),
        None => leaf.clone(),
    };
    if leaf == folder.name || new_key == folder.key {
        return Ok((None, unchanged));
    }
    ensure_name_free(current, &leaf, Some(id))?;
    let from = checked_dir(&current.root, &folder.key)?;
    let to = from
        .parent()
        .ok_or(EditError::Invalid(
            "That collection can't be renamed.".into(),
        ))?
        .join(&leaf);
    let only_case_changes = new_key.to_lowercase() == folder.key.to_lowercase();
    if !only_case_changes && fs::symlink_metadata(&to).is_ok() {
        return Err(EditError::Conflict(
            "There is already a folder with that name.".into(),
        ));
    }
    fs::rename(&from, &to)?;
    let mut next = current.clone();
    next.rename_folder(id, &new_key, &leaf);
    let collection = next
        .collection(id)
        .cloned()
        .expect("folder is a collection");
    Ok((Some(next), collection))
}

fn delete_collection(current: &Catalog, id: &str) -> Result<(Option<Catalog>, ()), EditError> {
    let folder = current
        .folder(id)
        .cloned()
        .ok_or(EditError::NotFound("collection"))?;
    if folder.key.is_empty() {
        return Err(EditError::Invalid(
            "That collection can't be deleted.".into(),
        ));
    }
    let inside = Path::new(&folder.key);
    let in_use = current.tracks.iter().any(|t| t.collection_id == id)
        || current
            .folders()
            .iter()
            .any(|f| f.id != id && Path::new(&f.key).starts_with(inside));
    if in_use {
        return Err(EditError::Conflict(
            "Move the songs out of this collection before deleting it.".into(),
        ));
    }
    let dir = checked_dir(&current.root, &folder.key)?;
    match fs::remove_dir(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::DirectoryNotEmpty => {
            return Err(EditError::Conflict(
                "That folder still holds other files, so it was left in place.".into(),
            ));
        }
        Err(err) => return Err(err.into()),
    }
    let mut next = current.clone();
    next.remove_folder(id);
    Ok((Some(next), ()))
}

fn add_track(
    current: &Catalog,
    collection_id: &str,
    file_name: &str,
    bytes: &[u8],
) -> Result<(Option<Catalog>, Added), EditError> {
    if bytes.is_empty() {
        return Err(EditError::Invalid("That file is empty.".into()));
    }
    if bytes.len() as u64 > midi::FILE_LIMIT {
        return Err(EditError::Invalid("That file is larger than 8 MB.".into()));
    }
    let stem = upload_stem(file_name)?;
    let timeline = midi::parse(bytes).map_err(|err| {
        tracing::info!(%err, "rejected an uploaded file");
        EditError::Invalid("That doesn't look like a valid MIDI file.".into())
    })?;
    if timeline.events.is_empty() || timeline.duration.is_zero() {
        return Err(EditError::Invalid(
            "That MIDI file has no notes to play.".into(),
        ));
    }
    let folder = current
        .folder(collection_id)
        .cloned()
        .ok_or(EditError::NotFound("collection"))?;
    let dir = checked_dir(&current.root, &folder.key)?;
    let written = write_unique(&dir, &stem, bytes).map_err(|err| match err.kind() {
        io::ErrorKind::AlreadyExists => {
            EditError::Conflict("That collection already has too many songs with that name.".into())
        }
        _ => err.into(),
    })?;
    let (name, identical) = match written {
        Written::Created(name) => (name, false),
        Written::Identical(name) => (name, true),
    };
    let relative = Path::new(&folder.key).join(&name);
    if identical && let Some(track) = current.tracks.iter().find(|t| t.path == relative) {
        let added = Added {
            track: track.clone(),
            duplicate: true,
        };
        return Ok((None, added));
    }
    let track = Track {
        id: String::new(),
        title: title_for(&name),
        collection_id: folder.id.clone(),
        collection: folder.name.clone(),
        duration: timeline.duration.as_secs_f64(),
        bpm: timeline.bpm,
        rating: None,
        play_count: None,
        path: relative,
    };
    let mut next = current.clone();
    let track = next.add_track(track);
    let added = Added {
        track,
        duplicate: false,
    };
    Ok((Some(next), added))
}

fn move_track(
    current: &Catalog,
    track_id: &str,
    collection_id: &str,
) -> Result<(Option<Catalog>, Track), EditError> {
    let track = current
        .get(track_id)
        .cloned()
        .ok_or(EditError::NotFound("song"))?;
    let to = current
        .folder(collection_id)
        .cloned()
        .ok_or(EditError::NotFound("collection"))?;
    if track.collection_id == to.id {
        return Err(EditError::Invalid(
            "That song is already in that collection.".into(),
        ));
    }
    let source = current.root.join(&track.path);
    let is_file = fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_file());
    if !is_file {
        return Err(EditError::NotFound("song"));
    }
    let dir = checked_dir(&current.root, &to.key)?;
    let file_name = track
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(EditError::NotFound("song"))?
        .to_owned();
    let (stem, extension) = split_name(&file_name);
    for attempt in 1..=MAX_NAME_ATTEMPTS {
        let name = numbered(&stem, &extension, attempt);
        match move_file_noclobber(&source, &dir.join(&name)) {
            Ok(()) => {
                // The star rating lives next to the song.
                let sidecar = source.with_file_name(format!("{file_name}.json"));
                if fs::symlink_metadata(&sidecar).is_ok_and(|meta| meta.is_file())
                    && let Err(err) =
                        move_file_noclobber(&sidecar, &dir.join(format!("{name}.json")))
                {
                    tracing::warn!(%err, "could not move a rating file along with its song");
                }
                let relative = Path::new(&to.key).join(&name);
                let mut next = current.clone();
                let moved = next
                    .move_track(track_id, &to, relative)
                    .ok_or(EditError::NotFound("song"))?;
                return Ok((Some(next), moved));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Err(EditError::Conflict(
        "That collection already has too many songs with that name.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A valid one-note MIDI file; a different `note` makes a different file.
    fn midi_bytes(note: u8) -> Vec<u8> {
        let track = [0, 0x90, note, 90, 0x60, 0x80, note, 0, 0, 0xff, 0x2f, 0];
        midi::tests::fixture(&[&track])
    }

    fn make_library(folders: &[(&str, &[(&str, u8)])]) -> (tempfile::TempDir, Library) {
        let music = tempfile::tempdir().unwrap();
        for (folder, files) in folders {
            fs::create_dir_all(music.path().join(folder)).unwrap();
            for (name, note) in *files {
                fs::write(music.path().join(folder).join(name), midi_bytes(*note)).unwrap();
            }
        }
        let library = Library::new(Catalog::scan(music.path()).unwrap());
        (music, library)
    }

    fn id_of(library: &Library, name: &str) -> String {
        library
            .snapshot()
            .collections
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no collection named {name}"))
            .id
            .clone()
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// What a visitor would see, without the IDs that a rescan may number differently.
    #[allow(clippy::type_complexity)]
    fn summary(catalog: &Catalog) -> (Vec<(String, usize)>, Vec<(String, String, String)>) {
        let mut collections: Vec<_> = catalog
            .collections
            .iter()
            .map(|c| (c.name.clone(), c.track_count))
            .collect();
        collections.sort();
        let mut tracks: Vec<_> = catalog
            .tracks
            .iter()
            .map(|t| {
                (
                    t.title.clone(),
                    t.collection.clone(),
                    t.path.to_string_lossy().into_owned(),
                )
            })
            .collect();
        tracks.sort();
        (collections, tracks)
    }

    #[test]
    fn names_become_one_safe_path_component() {
        assert_eq!(
            clean_name("../../etc/passwd", 60).as_deref(),
            Some("etc_passwd")
        );
        assert_eq!(
            clean_name("Café  Noël — Vol. 2", 60).as_deref(),
            Some("Café Noël _ Vol. 2")
        );
        assert_eq!(
            clean_name("tab\there\u{0}x", 50).as_deref(),
            Some("tab here_x")
        );
        for empty in ["", "   ", "...", "🎹🎹", "/\\:"] {
            assert_eq!(clean_name(empty, 10), None, "{empty:?}");
        }
        assert_eq!(
            clean_name(&"a".repeat(200), 60).unwrap().chars().count(),
            60
        );

        assert_eq!(collection_folder_name("Pop-Hits").unwrap(), "Pop Hits");
        assert_eq!(
            collection_folder_name("Jazz - Late Night").unwrap(),
            "Jazz - Late Night"
        );
        assert_eq!(
            collection_folder_name("  Party   mix ").unwrap(),
            "Party mix"
        );
        assert!(
            collection_folder_name("BACH").is_err(),
            "reserved legacy alias"
        );
        assert!(collection_folder_name("  ").is_err());

        assert_eq!(
            upload_stem(r"C:\Users\me\Silent Night.MID").unwrap(),
            "Silent Night"
        );
        assert_eq!(upload_stem("../../x/evil.midi").unwrap(), "evil");
        assert_eq!(upload_stem("???.mid").unwrap(), "Untitled");
        for bad in ["notes.txt", "song", ".mid", "song.mid.exe"] {
            assert!(upload_stem(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_new_collection_is_a_folder_that_shows_up_while_empty() {
        let (music, library) = make_library(&[("Carols", &[("a.mid", 60)])]);
        assert!(library.editable());
        // The write check leaves nothing behind.
        assert_eq!(files_in(music.path()), ["Carols"]);

        let created = library
            .create_collection("  Dinner   Party ")
            .await
            .unwrap();
        assert_eq!(created.name, "Dinner Party");
        assert_eq!(created.track_count, 0);
        assert!(music.path().join("Dinner Party").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(music.path().join("Dinner Party"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        let names: Vec<_> = library
            .snapshot()
            .collections
            .iter()
            .map(|c| c.name.clone())
            .collect();
        assert_eq!(names, ["Carols", "Dinner Party"]);
        assert_eq!(library.version(), 1);

        for clash in ["dinner party", "CAROLS", "Dinner-Party"] {
            assert!(
                matches!(
                    library.create_collection(clash).await,
                    Err(EditError::Conflict(_))
                ),
                "{clash}"
            );
        }
        assert!(matches!(
            library.create_collection("///").await,
            Err(EditError::Invalid(_))
        ));
        assert_eq!(library.version(), 1, "failed changes are not announced");
        assert_eq!(files_in(music.path()), ["Carols", "Dinner Party"]);
    }

    #[tokio::test]
    async fn uploads_are_checked_saved_safely_and_never_overwrite() {
        let (music, library) = make_library(&[("Carols", &[("a.mid", 60)])]);
        let carols = id_of(&library, "Carols");
        let dir = music.path().join("Carols");

        // A hostile name only ever lands inside the chosen folder.
        let added = library
            .add_track(&carols, "../../Evil Name.midi", midi_bytes(61))
            .await
            .unwrap();
        assert!(!added.duplicate);
        assert_eq!(added.track.title, "Evil Name");
        assert!(added.track.duration > 0.0);
        assert_eq!(fs::read(dir.join("Evil Name.mid")).unwrap(), midi_bytes(61));
        assert_eq!(files_in(&dir), ["Evil Name.mid", "a.mid"]);
        assert_eq!(files_in(music.path()), ["Carols"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("Evil Name.mid"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o644);
        }
        let snapshot = library.snapshot();
        assert_eq!(snapshot.get(&added.track.id).unwrap().collection, "Carols");
        assert_eq!(snapshot.collection(&carols).unwrap().track_count, 2);
        assert_eq!(snapshot.report.midi_files, 2);
        assert_eq!(library.version(), 1);

        // The same song again is recognised, not saved twice.
        let again = library
            .add_track(&carols, "Evil Name.mid", midi_bytes(61))
            .await
            .unwrap();
        assert!(again.duplicate);
        assert_eq!(again.track.id, added.track.id);
        assert_eq!(files_in(&dir), ["Evil Name.mid", "a.mid"]);
        assert_eq!(library.version(), 1);

        // A different song with the same name gets a number instead of replacing the first.
        let other = library
            .add_track(&carols, "Evil Name.mid", midi_bytes(70))
            .await
            .unwrap();
        assert!(!other.duplicate);
        assert_eq!(other.track.title, "Evil Name (2)");
        assert_eq!(fs::read(dir.join("Evil Name.mid")).unwrap(), midi_bytes(61));
        assert_eq!(
            fs::read(dir.join("Evil Name (2).mid")).unwrap(),
            midi_bytes(70)
        );

        // Bad uploads change nothing at all.
        let before = files_in(&dir);
        let no_notes = midi::tests::fixture(&[&[0, 0xff, 0x2f, 0]]);
        let oversize = vec![0_u8; midi::FILE_LIMIT as usize + 1];
        for (name, bytes) in [
            ("broken.mid", b"not midi".to_vec()),
            ("empty.mid", Vec::new()),
            ("silent.mid", no_notes),
            ("huge.mid", oversize),
            ("notes.txt", midi_bytes(62)),
        ] {
            assert!(
                matches!(
                    library.add_track(&carols, name, bytes).await,
                    Err(EditError::Invalid(_))
                ),
                "{name}"
            );
        }
        assert!(matches!(
            library
                .add_track("folder-nope", "x.mid", midi_bytes(62))
                .await,
            Err(EditError::NotFound("collection"))
        ));
        assert_eq!(files_in(&dir), before, "no files or temporary leftovers");
        assert_eq!(library.version(), 2);
    }

    #[tokio::test]
    async fn moving_a_song_keeps_its_id_and_takes_its_rating_along() {
        let (music, _) = make_library(&[
            ("Carols", &[("a.mid", 60), ("b.mid", 62)]),
            ("Jazz", &[("b.mid", 64)]),
        ]);
        fs::write(music.path().join("Carols/a.mid.json"), br#"{"stars":4}"#).unwrap();
        let library = Library::new(Catalog::scan(music.path()).unwrap());
        let (carols, jazz) = (id_of(&library, "Carols"), id_of(&library, "Jazz"));
        let find = |title: &str, collection: &str| {
            library
                .snapshot()
                .tracks
                .iter()
                .find(|t| t.title == title && t.collection == collection)
                .unwrap()
                .clone()
        };
        let a = find("a", "Carols");
        assert_eq!(a.rating, Some(4));

        let moved = library.move_track(&a.id, &jazz).await.unwrap();
        assert_eq!(
            moved.id, a.id,
            "the ID stays valid for queues and open pages"
        );
        assert_eq!(moved.collection, "Jazz");
        assert_eq!(moved.path, Path::new("Jazz/a.mid"));
        assert_eq!(files_in(&music.path().join("Carols")), ["b.mid"]);
        assert_eq!(
            files_in(&music.path().join("Jazz")),
            ["a.mid", "a.mid.json", "b.mid"]
        );
        let rescanned = Catalog::scan(music.path()).unwrap();
        let rating = rescanned.tracks.iter().find(|t| t.title == "a").unwrap();
        assert_eq!(rating.rating, Some(4), "the rating moved with the song");

        // A name clash keeps both files.
        let b = find("b", "Carols");
        let moved = library.move_track(&b.id, &jazz).await.unwrap();
        assert_eq!(moved.title, "b (2)");
        assert_eq!(
            fs::read(music.path().join("Jazz/b.mid")).unwrap(),
            midi_bytes(64)
        );
        assert_eq!(
            fs::read(music.path().join("Jazz/b (2).mid")).unwrap(),
            midi_bytes(62)
        );
        assert!(files_in(&music.path().join("Carols")).is_empty());
        assert_eq!(
            library.snapshot().collection(&carols).unwrap().track_count,
            0
        );

        let jazz_song = find("a", "Jazz");
        assert!(matches!(
            library.move_track(&jazz_song.id, &jazz).await,
            Err(EditError::Invalid(_))
        ));
        assert!(matches!(
            library.move_track("file-nope", &jazz).await,
            Err(EditError::NotFound("song"))
        ));
        assert!(matches!(
            library.move_track(&jazz_song.id, "folder-nope").await,
            Err(EditError::NotFound("collection"))
        ));
    }

    #[tokio::test]
    async fn renaming_a_collection_renames_the_folder_and_keeps_ids() {
        let (music, library) = make_library(&[
            ("Carols", &[("a.mid", 60), ("b.mid", 62)]),
            ("Jazz", &[("c.mid", 64)]),
            ("Old-Style", &[("d.mid", 66)]),
        ]);
        let carols = id_of(&library, "Carols");
        let song = library.snapshot().collection(&carols).unwrap().track_ids[0].clone();

        let renamed = library
            .rename_collection(&carols, "Winter Carols")
            .await
            .unwrap();
        assert_eq!(
            (renamed.id.as_str(), renamed.name.as_str()),
            (carols.as_str(), "Winter Carols")
        );
        assert_eq!(renamed.track_count, 2);
        assert!(!music.path().join("Carols").exists());
        assert_eq!(
            files_in(&music.path().join("Winter Carols")),
            ["a.mid", "b.mid"]
        );
        let snapshot = library.snapshot();
        let track = snapshot.get(&song).unwrap();
        assert_eq!(track.collection, "Winter Carols");
        assert!(music.path().join(&track.path).is_file());
        assert_eq!(library.version(), 1);

        // Clashes are refused, even when only the capital letters differ.
        for clash in ["jazz", "OLD STYLE"] {
            assert!(
                matches!(
                    library.rename_collection(&carols, clash).await,
                    Err(EditError::Conflict(_))
                ),
                "{clash}"
            );
        }
        // Saving the name that is already shown changes nothing, even for an old dashed folder.
        let old = id_of(&library, "Old Style");
        library.rename_collection(&old, "Old Style").await.unwrap();
        library
            .rename_collection(&carols, "Winter Carols")
            .await
            .unwrap();
        assert!(music.path().join("Old-Style").is_dir());
        assert_eq!(library.version(), 1);

        // Capital letters alone may change.
        let again = library
            .rename_collection(&carols, "winter carols")
            .await
            .unwrap();
        assert_eq!(again.name, "winter carols");
        assert!(files_in(music.path()).contains(&"winter carols".to_string()));
        assert!(
            music
                .path()
                .join(&library.snapshot().get(&song).unwrap().path)
                .is_file()
        );
        assert!(matches!(
            library.rename_collection("folder-nope", "Anything").await,
            Err(EditError::NotFound("collection"))
        ));
    }

    #[tokio::test]
    async fn only_empty_collections_can_be_deleted() {
        let (music, _) = make_library(&[("Carols", &[("a.mid", 60)])]);
        fs::create_dir(music.path().join("Notes")).unwrap();
        fs::write(music.path().join("Notes/readme.txt"), "keep me").unwrap();
        let library = Library::new(Catalog::scan(music.path()).unwrap());
        let scratch = library.create_collection("Scratch").await.unwrap();

        library.delete_collection(&scratch.id).await.unwrap();
        assert!(!music.path().join("Scratch").exists());
        assert!(library.snapshot().collection(&scratch.id).is_none());

        let carols = id_of(&library, "Carols");
        assert!(matches!(
            library.delete_collection(&carols).await,
            Err(EditError::Conflict(_))
        ));
        // Empty of songs, but other files are in the folder: leave it alone.
        let notes = id_of(&library, "Notes");
        assert!(matches!(
            library.delete_collection(&notes).await,
            Err(EditError::Conflict(_))
        ));
        assert!(music.path().join("Notes/readme.txt").is_file());
        assert!(music.path().join("Carols/a.mid").is_file());
        assert!(matches!(
            library.delete_collection("folder-nope").await,
            Err(EditError::NotFound("collection"))
        ));
    }

    #[tokio::test]
    async fn after_many_edits_the_live_catalog_matches_a_fresh_scan() {
        let (music, library) = make_library(&[
            ("Carols", &[("a.mid", 60), ("b.mid", 62)]),
            ("Jazz", &[("c.mid", 64)]),
        ]);
        let party = library.create_collection("Party Mix").await.unwrap();
        for (name, note) in [("One.mid", 70), ("Two.midi", 71), ("One.mid", 72)] {
            library
                .add_track(&party.id, name, midi_bytes(note))
                .await
                .unwrap();
        }
        library
            .add_track(&party.id, "Two.mid", midi_bytes(71))
            .await
            .unwrap(); // a duplicate
        let song = library
            .snapshot()
            .collection(&id_of(&library, "Carols"))
            .unwrap()
            .track_ids[0]
            .clone();
        library.move_track(&song, &party.id).await.unwrap();
        library
            .rename_collection(&id_of(&library, "Jazz"), "Jazz Standards")
            .await
            .unwrap();
        let temp = library.create_collection("Temp").await.unwrap();
        library.delete_collection(&temp.id).await.unwrap();

        let live = library.snapshot();
        let fresh = Catalog::scan(music.path()).unwrap();
        assert_eq!(summary(&live), summary(&fresh));
        assert_eq!(live.report.midi_files, fresh.report.midi_files);
        assert_eq!(live.report.playable_tracks, fresh.report.playable_tracks);
        assert_eq!(fresh.report.issues.len(), 0);
    }

    #[tokio::test]
    async fn a_library_read_from_postgres_refuses_every_edit() {
        let music = tempfile::tempdir().unwrap();
        fs::create_dir(music.path().join("Carols")).unwrap();
        fs::write(music.path().join("Carols/a.mid"), midi_bytes(60)).unwrap();
        let mut catalog = Catalog::scan(music.path()).unwrap();
        catalog.report.source = "postgres";
        let library = Library::new(catalog);
        assert!(!library.editable());
        let carols = id_of(&library, "Carols");
        assert!(matches!(
            library.create_collection("New").await,
            Err(EditError::ReadOnly)
        ));
        assert!(matches!(
            library.add_track(&carols, "b.mid", midi_bytes(61)).await,
            Err(EditError::ReadOnly)
        ));
        assert!(matches!(
            library.rename_collection(&carols, "Other").await,
            Err(EditError::ReadOnly)
        ));
        assert_eq!(files_in(&music.path().join("Carols")), ["a.mid"]);
        assert_eq!(files_in(music.path()), ["Carols"]);
    }

    #[tokio::test]
    async fn every_change_is_announced_to_watchers() {
        let (_music, library) = make_library(&[("Carols", &[("a.mid", 60)])]);
        let mut changes = library.subscribe();
        library.create_collection("New").await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), changes.changed())
            .await
            .expect("announced")
            .unwrap();
        assert_eq!(*changes.borrow_and_update(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_folder_the_player_may_not_write_does_not_turn_editing_off() {
        use std::os::unix::fs::PermissionsExt;
        let (music, library) =
            make_library(&[("Open", &[("a.mid", 60)]), ("Locked", &[("b.mid", 62)])]);
        let (open, locked) = (id_of(&library, "Open"), id_of(&library, "Locked"));
        let locked_dir = music.path().join("Locked");
        fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o555)).unwrap();
        // Running as root ignores permissions, so there is nothing to check.
        if fs::write(locked_dir.join(".probe"), b"x").is_ok() {
            fs::remove_file(locked_dir.join(".probe")).unwrap();
            return;
        }
        let refused = library.add_track(&locked, "c.mid", midi_bytes(70)).await;
        assert!(
            matches!(refused, Err(EditError::NotWritable)),
            "{refused:?}"
        );
        assert!(library.editable(), "other folders can still be edited");
        let added = library
            .add_track(&open, "c.mid", midi_bytes(71))
            .await
            .unwrap();
        assert!(!added.duplicate);
        assert!(music.path().join("Open/c.mid").is_file());
        assert_eq!(files_in(&locked_dir), ["b.mid"]);
        fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simultaneous_uploads_with_one_name_all_survive() {
        let (music, library) = make_library(&[("Carols", &[])]);
        let carols = id_of(&library, "Carols");
        let uploads: Vec<_> = (0..12_u8)
            .map(|n| {
                let (library, carols) = (library.clone(), carols.clone());
                tokio::spawn(async move {
                    library
                        .add_track(&carols, "Same.mid", midi_bytes(40 + n))
                        .await
                        .unwrap()
                })
            })
            .collect();
        for upload in uploads {
            assert!(!upload.await.unwrap().duplicate);
        }
        let mut expected: Vec<String> = vec!["Same.mid".into()];
        expected.extend((2..=12).map(|n| format!("Same ({n}).mid")));
        expected.sort();
        let dir = music.path().join("Carols");
        assert_eq!(files_in(&dir), expected, "no upload replaced another");
        // Each of the twelve different songs is still there, byte for byte.
        let mut notes: Vec<Vec<u8>> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| fs::read(e.unwrap().path()).unwrap())
            .collect();
        notes.sort();
        let mut sent: Vec<Vec<u8>> = (0..12_u8).map(|n| midi_bytes(40 + n)).collect();
        sent.sort();
        assert_eq!(notes, sent);
        assert_eq!(
            library.snapshot().collection(&carols).unwrap().track_count,
            12
        );
        assert_eq!(library.version(), 12);
    }
}
