use crate::midi;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Component, Path, PathBuf},
};
use walkdir::WalkDir;

#[derive(Clone, Debug, Serialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub collection_id: String,
    pub collection: String,
    pub duration: f64,
    pub bpm: u32,
    pub rating: Option<i32>,
    pub play_count: Option<i32>,
    #[serde(skip)]
    pub path: PathBuf,
}

#[derive(Clone, Debug, Serialize)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub track_count: usize,
    #[serde(skip)]
    pub track_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub source: &'static str,
    pub midi_files: usize,
    pub playable_tracks: usize,
    pub sidecars_read: usize,
    pub db_songs: usize,
    pub db_playlists: usize,
    pub db_blob_rows: i64,
    pub issues: Vec<Issue>,
}

/// A directory of the music library. Every folder is a collection, even while it is empty.
#[derive(Clone, Debug)]
pub struct Folder {
    pub id: String,
    /// Directory relative to the music root; empty for loose files in the root itself.
    pub key: String,
    pub name: String,
}

/// IDs stay the same when a song or collection is moved or renamed while the player runs.
/// They are only derived from paths when the library is scanned, so a fresh scan may differ.
#[derive(Clone)]
pub struct Catalog {
    pub tracks: Vec<Track>,
    pub collections: Vec<Collection>,
    pub report: Report,
    pub root: PathBuf,
    by_id: HashMap<String, usize>,
    folders: Vec<Folder>,
    playlists: Vec<Collection>,
}

#[derive(Deserialize)]
struct Sidecar {
    #[serde(default, deserialize_with = "deserialize_rating")]
    stars: Option<i32>,
}

fn deserialize_rating<'de, D>(de: D) -> Result<Option<i32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(de)?;
    Ok(value
        .and_then(|v| match v {
            serde_json::Value::Number(n) => n.as_i64().and_then(|n| n.try_into().ok()),
            serde_json::Value::String(s) => s.parse().ok(),
            _ => None,
        })
        .filter(|n| (0..=5).contains(n)))
}

impl Report {
    fn issue(&mut self, path: impl ToString, reason: impl ToString) {
        self.issues.push(Issue {
            path: path.to_string(),
            reason: reason.to_string(),
        });
    }
}

impl Catalog {
    pub fn scan(root: &Path) -> Result<Self> {
        let root = root
            .canonicalize()
            .with_context(|| format!("open music root {}", root.display()))?;
        anyhow::ensure!(root.is_dir(), "music root is not a directory");
        let mut catalog = Self {
            tracks: Vec::new(),
            collections: Vec::new(),
            report: Report {
                source: "files",
                ..Report::default()
            },
            root,
            by_id: HashMap::new(),
            folders: Vec::new(),
            playlists: Vec::new(),
        };
        for entry in WalkDir::new(&catalog.root)
            .follow_links(false)
            .sort_by_file_name()
        {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    catalog.report.issue("library scan", err);
                    continue;
                }
            };
            if entry.file_type().is_dir() {
                // Empty folders are collections too; hidden ones are not.
                if entry.depth() > 0
                    && let Some(key) = entry
                        .path()
                        .strip_prefix(&catalog.root)
                        .ok()
                        .and_then(Path::to_str)
                    && !key.split('/').any(|part| part.starts_with('.'))
                {
                    catalog.ensure_folder(key);
                }
                continue;
            }
            if !entry.file_type().is_file()
                || !entry.path().extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("mid") || ext.eq_ignore_ascii_case("midi")
                })
            {
                continue;
            }
            catalog.report.midi_files += 1;
            let relative = entry.path().strip_prefix(&catalog.root)?;
            let Some(name) = relative.to_str() else {
                catalog
                    .report
                    .issue(relative.display(), "path is not UTF-8");
                continue;
            };
            if relative == Path::new("empty.mid") {
                catalog
                    .report
                    .issue(name, "legacy reset fixture; not listed as a track");
                continue;
            }
            let timeline = match midi::read(entry.path()) {
                Ok(value) if !value.events.is_empty() && value.duration.as_nanos() > 0 => value,
                Ok(_) => {
                    catalog.report.issue(name, "no timed MIDI channel events");
                    continue;
                }
                Err(err) => {
                    catalog.report.issue(name, format!("{err:#}"));
                    continue;
                }
            };
            let folder_key = relative.parent().and_then(Path::to_str).unwrap_or_default();
            let folder = catalog.ensure_folder(folder_key);
            let mut sidecar = entry.path().as_os_str().to_owned();
            sidecar.push(".json");
            let rating = match fs::read(sidecar) {
                Ok(data) => match serde_json::from_slice::<Sidecar>(&data) {
                    Ok(sidecar) => {
                        catalog.report.sidecars_read += 1;
                        sidecar.stars
                    }
                    Err(err) => {
                        catalog.report.issue(format!("{name}.json"), err);
                        None
                    }
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(err) => {
                    catalog.report.issue(format!("{name}.json"), err);
                    None
                }
            };
            catalog.tracks.push(Track {
                id: stable_id("file", name),
                title: title_for(
                    relative
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(name),
                ),
                collection_id: folder.id,
                collection: folder.name,
                duration: timeline.duration.as_secs_f64(),
                bpm: timeline.bpm,
                rating,
                play_count: None,
                path: relative.to_owned(),
            });
        }
        catalog.rebuild();
        Ok(catalog)
    }

    pub async fn overlay_postgres(&mut self, url: &str, legacy_root: &Path) -> Result<()> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(std::time::Duration::from_secs(8))
            .connect(url)
            .await
            .context("connect to configured PostgreSQL catalog")?;
        let mut tx = pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let songs =
            sqlx::query("SELECT id, title, rating, filelocation, numplays FROM song ORDER BY id")
                .fetch_all(&mut *tx)
                .await
                .context("read legacy song table")?;
        let playlists = sqlx::query("SELECT id, title FROM playlist ORDER BY id")
            .fetch_all(&mut *tx)
            .await
            .context("read legacy playlist table")?;
        let links = sqlx::query("SELECT listid, songid FROM songlist ORDER BY id")
            .fetch_all(&mut *tx)
            .await
            .context("read legacy songlist table")?;
        let blobs = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM songblob")
            .fetch_one(&mut *tx)
            .await
            .context("count preserved legacy MIDI blobs")?;
        tx.commit().await?;
        self.report.source = "postgres";
        self.report.db_songs = songs.len();
        self.report.db_playlists = playlists.len();
        self.report.db_blob_rows = blobs;
        let by_path: HashMap<_, _> = self
            .tracks
            .iter()
            .enumerate()
            .map(|(i, track)| (track.path.clone(), i))
            .collect();
        let mut matched = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        for row in songs {
            let id: i32 = row.try_get("id")?;
            let old: String = row.try_get("filelocation")?;
            let index =
                remap(Path::new(&old), legacy_root, &self.root).and_then(|path| by_path.get(path));
            let Some(&index) = index else {
                self.report.issue(
                    format!("DB song #{id}"),
                    "missing or unplayable file at mapped path; database row left unchanged",
                );
                continue;
            };
            if !seen.insert(index) {
                self.report.issue(format!("DB song #{id}"), "multiple song rows refer to the same file; kept the first match in the preview");
                continue;
            }
            let track = &mut self.tracks[index];
            track.id = format!("song-{id}");
            let title: String = row.try_get("title")?;
            if !title.trim().is_empty() {
                track.title = title_for(&title);
            }
            track.rating = row.try_get::<Option<i32>, _>("rating")?.or(track.rating);
            track.play_count = row.try_get("numplays")?;
            matched.insert(id, track.id.clone());
        }
        let mut saved = BTreeMap::new();
        for row in playlists {
            let id: i32 = row.try_get("id")?;
            saved.insert(
                id,
                Collection {
                    id: format!("playlist-{id}"),
                    name: row.try_get("title")?,
                    kind: "playlist",
                    track_count: 0,
                    track_ids: Vec::new(),
                },
            );
        }
        for row in links {
            let list_id: Option<i32> = row.try_get("listid")?;
            let song_id: Option<i32> = row.try_get("songid")?;
            match (
                list_id.and_then(|id| saved.get_mut(&id)),
                song_id.and_then(|id| matched.get(&id)),
            ) {
                (Some(collection), Some(track)) if !collection.track_ids.contains(track) => {
                    collection.track_ids.push(track.clone())
                }
                (Some(_), Some(_)) => self
                    .report
                    .issue(format!("DB playlist {list_id:?}"), "duplicate membership"),
                _ => self.report.issue(
                    format!("DB playlist {list_id:?}"),
                    format!(
                        "membership for song {song_id:?} has no playable track or matching playlist"
                    ),
                ),
            }
        }
        self.playlists = saved.into_values().collect();
        self.rebuild();
        Ok(())
    }

    fn rebuild(&mut self) {
        self.tracks
            .sort_by_cached_key(|t| (t.title.to_lowercase(), t.id.clone()));
        self.by_id = self
            .tracks
            .iter()
            .enumerate()
            .map(|(i, value)| (value.id.clone(), i))
            .collect();
        let mut members: HashMap<&str, Vec<String>> = HashMap::new();
        for track in &self.tracks {
            members
                .entry(track.collection_id.as_str())
                .or_default()
                .push(track.id.clone());
        }
        let mut collections = self.playlists.clone();
        for folder in &self.folders {
            let track_ids = members.remove(folder.id.as_str()).unwrap_or_default();
            if folder.key.is_empty() && track_ids.is_empty() {
                continue; // Nothing is loose in the root.
            }
            collections.push(Collection {
                id: folder.id.clone(),
                name: folder.name.clone(),
                kind: "folder",
                track_count: 0,
                track_ids,
            });
        }
        for collection in &mut collections {
            collection.track_count = collection.track_ids.len();
        }
        collections.sort_by_cached_key(|c| (c.name.to_lowercase(), c.id.clone()));
        self.collections = collections;
        self.report.playable_tracks = self.tracks.len();
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }

    fn ensure_folder(&mut self, key: &str) -> Folder {
        if let Some(folder) = self.folders.iter().find(|f| f.key == key) {
            return folder.clone();
        }
        let name = Path::new(key)
            .file_name()
            .and_then(|value| value.to_str())
            .map(collection_name)
            .unwrap_or_else(|| "Unfiled".into());
        let folder = Folder {
            id: stable_id("folder", key),
            key: key.to_owned(),
            name,
        };
        self.folders.push(folder.clone());
        folder
    }

    fn fresh_folder_id(&self, key: &str) -> String {
        let mut id = stable_id("folder", key);
        let mut attempt = 1;
        while self.folders.iter().any(|f| f.id == id) {
            attempt += 1;
            id = stable_id("folder", &format!("{key}#{attempt}"));
        }
        id
    }

    fn fresh_track_id(&self, path: &str) -> String {
        let mut id = stable_id("file", path);
        let mut attempt = 1;
        while self.by_id.contains_key(&id) {
            attempt += 1;
            id = stable_id("file", &format!("{path}#{attempt}"));
        }
        id
    }

    /// Register a new, empty folder that the caller has already created on disk.
    pub fn add_folder(&mut self, key: &str, name: &str) -> Folder {
        let folder = Folder {
            id: self.fresh_folder_id(key),
            key: key.to_owned(),
            name: name.to_owned(),
        };
        self.folders.push(folder.clone());
        self.rebuild();
        folder
    }

    /// Follow a folder the caller has already renamed on disk, including what is inside it.
    pub fn rename_folder(&mut self, id: &str, new_key: &str, new_name: &str) {
        let Some(old_key) = self.folder(id).map(|f| f.key.clone()) else {
            return;
        };
        if old_key.is_empty() {
            return;
        }
        let old = Path::new(&old_key);
        for folder in &mut self.folders {
            if let Some(key) = rebase(Path::new(&folder.key), old, new_key) {
                folder.key = key.to_string_lossy().into_owned();
            }
            if folder.id == id {
                folder.name = new_name.to_owned();
            }
        }
        for track in &mut self.tracks {
            if let Some(path) = rebase(&track.path, old, new_key) {
                track.path = path;
            }
            if track.collection_id == id {
                track.collection = new_name.to_owned();
            }
        }
        self.rebuild();
    }

    pub fn remove_folder(&mut self, id: &str) {
        self.folders.retain(|f| f.id != id);
        self.rebuild();
    }

    /// Add a song the caller has already written; the returned copy carries its final ID.
    pub fn add_track(&mut self, mut track: Track) -> Track {
        track.id = self.fresh_track_id(&track.path.to_string_lossy());
        self.report.midi_files += 1;
        self.tracks.push(track.clone());
        self.rebuild();
        track
    }

    /// Follow a song file the caller has already moved to `path` inside folder `to`.
    pub fn move_track(&mut self, id: &str, to: &Folder, path: PathBuf) -> Option<Track> {
        let index = *self.by_id.get(id)?;
        let track = &mut self.tracks[index];
        track.title = title_for(
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&track.title),
        );
        track.path = path;
        track.collection_id = to.id.clone();
        track.collection = to.name.clone();
        let moved = track.clone();
        self.rebuild();
        Some(moved)
    }

    pub fn get(&self, id: &str) -> Option<&Track> {
        self.by_id.get(id).map(|i| &self.tracks[*i])
    }

    pub fn browse(
        &self,
        collection: Option<&str>,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> (Vec<&Track>, usize) {
        let ids = collection.and_then(|id| self.collections.iter().find(|c| c.id == id));
        if collection.is_some() && ids.is_none() {
            return (Vec::new(), 0);
        }
        let tracks: Box<dyn Iterator<Item = &Track>> = match ids {
            Some(c) => Box::new(c.track_ids.iter().filter_map(|id| self.get(id))),
            None => Box::new(self.tracks.iter()),
        };
        let query = query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut subset = Vec::new();
        let mut total = 0;
        for track in tracks {
            if !terms.is_empty() {
                let title = track.title.to_lowercase();
                let section = track.collection.to_lowercase();
                if !terms
                    .iter()
                    .all(|term| title.contains(term) || section.contains(term))
                {
                    continue;
                }
            }
            if total >= offset && subset.len() < limit {
                subset.push(track);
            }
            total += 1;
        }
        (subset, total)
    }
}

/// `path` with its leading `old` directory replaced by `new`, if it is inside `old`.
fn rebase(path: &Path, old: &Path, new: &str) -> Option<PathBuf> {
    let rest = path.strip_prefix(old).ok()?;
    Some(if rest.as_os_str().is_empty() {
        PathBuf::from(new)
    } else {
        Path::new(new).join(rest)
    })
}

fn remap<'a>(path: &'a Path, legacy_root: &Path, actual_root: &Path) -> Option<&'a Path> {
    let relative = if path.is_absolute() {
        path.strip_prefix(legacy_root)
            .or_else(|_| path.strip_prefix(actual_root))
            .ok()?
    } else {
        path
    };
    (!relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|c| matches!(c, Component::Normal(_))))
    .then_some(relative)
}

fn stable_id(namespace: &str, text: &str) -> String {
    let sum = Sha256::digest(text);
    let hash: String = sum[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{namespace}-{hash}")
}

pub(crate) fn title_for(value: &str) -> String {
    let value = match Path::new(value).extension().and_then(|v| v.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("mid") || ext.eq_ignore_ascii_case("midi") => {
            value.get(..value.len() - ext.len() - 1).unwrap_or(value)
        }
        _ => value,
    };
    let value = value
        .split_once('-')
        .filter(|(prefix, _)| {
            (2..=4).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_digit())
        })
        .map(|(_, tail)| tail)
        .unwrap_or(value);
    let value = value
        .split_once(" - ")
        .filter(|(lead, _)| {
            [
                "CHOPIN",
                "BACH",
                "MOZART",
                "BRAHMS",
                "SCHUBERT",
                "LISZT",
                "GRIEG",
                "BEETHOVEN",
                "SCHUMANN",
            ]
            .iter()
            .any(|name| lead.to_ascii_uppercase().starts_with(name))
        })
        .map(|(_, title)| title)
        .unwrap_or(value);
    let clean = value
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() {
        value.into()
    } else {
        clean
    }
}

pub(crate) fn collection_name(value: &str) -> String {
    match value {
        "BACH" => "Bach",
        "LISZT" => "Liszt",
        "SCHUBERT" => "Schubert",
        "SCHUMANN-Robert" => "Robert Schumann",
        "SRach" => "Rachmaninoff",
        "midirec-default" => "Recordings",
        "Disklavier-Jazz01" => "Disklavier Jazz I",
        "Disklavier-Jazz03" => "Disklavier Jazz III",
        "2002-eCompetition-Winners" => "2002 e-Competition Winners",
        // Old folder names use dashes for spaces; names that already have spaces are kept as typed.
        _ if value.contains(' ') => return value.to_owned(),
        _ => return value.replace('-', " "),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    static MIDI: &[u8] =
        b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0c\0\x90\x3c\x40\x60\x80\x3c\0\0\xff\x2f\0";
    #[test]
    fn scans_uppercase_uses_stable_ids_and_reports_invalid_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Chopin");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("Nocturne_Op 9.MID");
        fs::write(&path, MIDI).unwrap();
        fs::write(dir.join("Nocturne_Op 9.MID.json"), b"{\"stars\":\"5\"}").unwrap();
        fs::write(dir.join("broken.mid"), []).unwrap();
        let catalog = Catalog::scan(tmp.path()).unwrap();
        assert_eq!(catalog.report.midi_files, 2);
        assert_eq!(catalog.report.sidecars_read, 1);
        assert_eq!(catalog.report.issues.len(), 1);
        let (tracks, total) = catalog.browse(None, "chopin nocturne", 0, 20);
        assert_eq!(total, 1);
        assert_eq!(tracks[0].title, "Nocturne Op 9");
        assert_eq!(tracks[0].rating, Some(5));
        assert_eq!(
            catalog.tracks[0].id,
            Catalog::scan(tmp.path()).unwrap().tracks[0].id
        );
        assert_eq!(fs::read(path).unwrap(), MIDI);
    }
    #[test]
    fn empty_folders_are_collections_but_hidden_ones_are_not() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("Party Mix")).unwrap();
        fs::create_dir(tmp.path().join(".hidden")).unwrap();
        fs::create_dir_all(tmp.path().join(".hidden/Inside")).unwrap();
        let dir = tmp.path().join("Jazz-Set");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a.mid"), MIDI).unwrap();
        let catalog = Catalog::scan(tmp.path()).unwrap();
        let names: Vec<_> = catalog
            .collections
            .iter()
            .map(|c| (c.name.as_str(), c.track_count))
            .collect();
        assert_eq!(names, [("Jazz Set", 1), ("Party Mix", 0)]);
    }

    #[test]
    fn collection_names_keep_spaces_and_dash_old_folder_names() {
        assert_eq!(collection_name("Classical-V"), "Classical V");
        assert_eq!(collection_name("Jazz - Late Night"), "Jazz - Late Night");
        assert_eq!(collection_name("BACH"), "Bach");
    }

    #[test]
    fn remap_only_accepts_library_paths() {
        let base = Path::new("/app/src/music");
        assert_eq!(
            remap(
                Path::new("/app/src/music/Bach/song.MID"),
                base,
                Path::new("/srv/music")
            ),
            Some(Path::new("Bach/song.MID"))
        );
        assert!(remap(Path::new("../song.mid"), base, base).is_none());
        assert!(remap(Path::new("/etc/song.mid"), base, base).is_none());
    }
}
