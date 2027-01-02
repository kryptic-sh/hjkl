//! Paths held by the steps of an edit, found by what is at a path, inside it or
//! spelled like it.

use std::collections::{
    BTreeMap,
    HashMap,
};
use std::ops::Bound;
use std::path::{
    Path,
    PathBuf,
};

/// `path` in lower case, as a file system that ignores case may take it.
pub(super) fn folded(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

/// Values held at paths. What is inside a directory sorts right after it, so a
/// directory's move costs what it holds, not the whole map.
#[derive(Debug)]
pub(super) struct PathMap<T> {
    entries: BTreeMap<PathBuf, Vec<T>>,
    /// The paths of `entries` by their lower case.
    spellings: HashMap<PathBuf, Vec<PathBuf>>,
}

impl<T> Default for PathMap<T> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            spellings: HashMap::new(),
        }
    }
}

impl<T: PartialEq> PathMap<T> {
    pub(super) fn insert(&mut self, path: PathBuf, value: T) {
        if !self.entries.contains_key(&path) {
            self.spellings
                .entry(folded(&path))
                .or_default()
                .push(path.clone());
        }
        self.entries.entry(path).or_default().push(value);
    }

    pub(super) fn remove(&mut self, path: &Path, value: &T) {
        let Some(values) = self.entries.get_mut(path) else {
            return;
        };
        values.retain(|v| v != value);
        if values.is_empty() {
            self.entries.remove(path);
            self.forget_spelling(path);
        }
    }

    fn forget_spelling(&mut self, path: &Path) {
        let key = folded(path);
        if let Some(paths) = self.spellings.get_mut(&key) {
            paths.retain(|p| p != path);
            if paths.is_empty() {
                self.spellings.remove(&key);
            }
        }
    }

    /// The values at `path`.
    pub(super) fn get(&self, path: &Path) -> &[T] {
        self.entries
            .get(path)
            .map_or_else(Default::default, Vec::as_slice)
    }

    /// `path` itself, when something is held there.
    pub(super) fn key(&self, path: &Path) -> Option<&Path> {
        self.entries
            .get_key_value(path)
            .map(|(held, _)| held.as_path())
    }

    /// The held paths inside the directory `dir`, with their values.
    pub(super) fn inside<'a>(&'a self, dir: &'a Path) -> impl Iterator<Item = (&'a Path, &'a [T])> {
        self.entries
            .range::<Path, _>((Bound::Excluded(dir), Bound::Unbounded))
            .take_while(move |(path, _)| path.starts_with(dir))
            .map(|(path, values)| (path.as_path(), values.as_slice()))
    }

    /// The held paths that are `path` in other letter case, with their values.
    pub(super) fn spelled_like<'a>(
        &'a self,
        path: &'a Path,
    ) -> impl Iterator<Item = (&'a Path, &'a [T])> {
        self.spellings
            .get(&folded(path))
            .into_iter()
            .flatten()
            .filter(move |p| p.as_path() != path)
            .map(move |p| (p.as_path(), self.get(p)))
    }

    /// Follow a directory or entry renamed from `from` to `to`. Returns what
    /// moved, with its path before and after.
    pub(super) fn rename(&mut self, from: &Path, to: &Path) -> Vec<(PathBuf, PathBuf, T)>
    where
        T: Clone,
    {
        let held: Vec<PathBuf> = self
            .entries
            .range::<Path, _>((Bound::Included(from), Bound::Unbounded))
            .map(|(path, _)| path)
            .take_while(|path| path.starts_with(from))
            .cloned()
            .collect();
        let mut moved = Vec::new();
        for old in held {
            let Some(values) = self.entries.remove(&old) else {
                continue;
            };
            self.forget_spelling(&old);
            let new = match old.strip_prefix(from) {
                Ok(rest) if !rest.as_os_str().is_empty() => to.join(rest),
                _ => to.to_path_buf(),
            };
            moved.extend(values.into_iter().map(|v| (old.clone(), new.clone(), v)));
        }
        for (_, new, value) in &moved {
            self.insert(new.clone(), value.clone());
        }
        moved
    }
}
