//! The order an edit's steps run in: what is in a place leaves it before
//! something else arrives there.
//!
//! An op names its source by the path before the edit and its target by the
//! path after it, so no fixed order of renames, trashes and creates is right. A
//! step waits until its source and its target mean what the edit means by them,
//! and the sources still pending follow every directory that moves. A directory
//! thus takes what stays in it along with no further rename, and an entry is set
//! aside under a temporary name only where steps wait on each other.
//!
//! The steps are swept in the order of their ids, and those that can run do.
//! A step that cannot waits on a path or a name, and is looked at again only
//! when that is let go.

use std::cmp::Reverse;
use std::collections::{
    BTreeSet,
    HashMap,
    HashSet,
};
use std::ffi::{
    OsStr,
    OsString,
};
use std::path::{
    Path,
    PathBuf,
};

use super::fs_steps::{
    is_real_dir,
    names_in_other_case,
};
use super::paths::{
    PathMap,
    folded,
};
use super::reconcile::FsOp;

/// An entry on its way to another place.
#[derive(Debug)]
pub(super) struct Move {
    id: usize,
    /// Where it is now.
    pub(super) src: PathBuf,
    /// The place it had before the edit, in a directory that may have moved
    /// since.
    pub(super) home: PathBuf,
    /// The path the edited rows give it.
    pub(super) to: PathBuf,
    /// `src` is a temporary name.
    pub(super) parked: bool,
}

/// A step still to be run.
#[derive(Debug)]
pub(super) enum Step {
    Trash(PathBuf),
    Move(Move),
    /// See [`FsOp::CreateDir`].
    CreateDir(PathBuf, bool),
    /// See [`FsOp::CreateFile`].
    CreateFile(PathBuf, bool),
}

impl Step {
    fn is_create(&self) -> bool {
        matches!(self, Self::CreateDir(..) | Self::CreateFile(..))
    }
}

/// What [`Order::next_step`] asks for.
#[derive(Debug)]
pub(super) enum Next {
    Run(Step),
    /// Set the move aside under a temporary name and [`Order::put_back`] it.
    Park(Move),
}

/// What a step that cannot run waits for.
#[derive(Debug, PartialEq, Eq, Hash)]
enum Wait {
    /// A path, in lower case, to be left or arrived at.
    Path(PathBuf),
    /// Every move out of the directory.
    Inside(PathBuf),
    /// Every trash of an entry of this name.
    Name(Option<OsString>),
}

impl Wait {
    fn path(path: &Path) -> Self {
        Self::Path(folded(path))
    }
}

/// The steps of one edit that are still to be run.
#[derive(Debug, Default)]
pub(super) struct Order {
    /// By id: trashes, deepest first, then moves and creates, each shallowest
    /// first. `None` once taken.
    steps: Vec<Option<Step>>,
    /// The ids of the pending moves, by where each is now.
    moves_from: PathMap<usize>,
    trashes: PathMap<usize>,
    /// The ids of the pending moves, by the place each had.
    homes: PathMap<usize>,
    moves_to: PathMap<usize>,
    creates_at: PathMap<usize>,
    trashed_names: HashMap<Option<OsString>, usize>,
    /// Trashes and moves to look at in this sweep, and in the next.
    sweep: BTreeSet<usize>,
    next_sweep: BTreeSet<usize>,
    /// Creates to look at.
    creates: BTreeSet<usize>,
    /// The step of the sweep that is running.
    running: Option<usize>,
    waiting: HashMap<Wait, Vec<usize>>,
    /// Moves that can be parked, the deepest first.
    unparked: BTreeSet<(Reverse<usize>, usize)>,
    /// Those of `unparked` that others may be waiting for.
    waited_for: BTreeSet<(Reverse<usize>, usize)>,
    /// Entries a failed or refused step left behind, by where each is, with
    /// where a move was to take it.
    stranded: PathMap<Option<PathBuf>>,
    stranded_targets: HashSet<PathBuf>,
    /// How many times a step was looked at.
    #[cfg(test)]
    checks: usize,
}

/// True when `path` is inside the directory `dir`.
fn is_inside(path: &Path, dir: &Path) -> bool {
    path != dir && path.starts_with(dir)
}

/// True when `path` is inside `dir`, and moving `dir` to `new_dir` takes it to
/// `to`.
fn goes_along(path: &Path, to: &Path, dir: &Path, new_dir: &Path) -> bool {
    path.strip_prefix(dir).is_ok_and(|rest| {
        !rest.as_os_str().is_empty() && to.strip_prefix(new_dir).is_ok_and(|r| r == rest)
    })
}

/// Where a move from `src` stands among those that can be parked.
fn park_key(src: &Path, id: usize) -> (Reverse<usize>, usize) {
    (Reverse(src.components().count()), id)
}

/// The name of the entry at `path`.
fn name_of(path: &Path) -> Option<OsString> {
    path.file_name().map(OsStr::to_os_string)
}

/// The directories above `path`.
fn parents(path: &Path) -> impl Iterator<Item = &Path> {
    path.ancestors().skip(1)
}

/// For each move, whether another one goes to the same path and is to have it.
fn refused_claims(moves: &[Move]) -> Vec<bool> {
    // What a directory takes to a path keeps it over another claim.
    let dirs: HashMap<&Path, &Path> = moves
        .iter()
        .map(|m| (m.src.as_path(), m.to.as_path()))
        .collect();
    let along: Vec<bool> = moves
        .iter()
        .map(|m| {
            parents(&m.src).any(|dir| {
                dirs.get(dir)
                    .is_some_and(|new_dir| goes_along(&m.src, &m.to, dir, new_dir))
            })
        })
        .collect();
    let mut claims: Vec<usize> = (0..moves.len()).collect();
    claims.sort_by_key(|&i| !along[i]);
    let mut taken = HashSet::new();
    let mut refused = vec![false; moves.len()];
    for i in claims {
        refused[i] = !taken.insert(moves[i].to.as_path());
    }
    refused
}

impl Order {
    /// The steps for `ops`, and the moves refused because another one goes to
    /// the same path.
    pub(super) fn new(ops: &[FsOp]) -> (Self, Vec<Move>) {
        let mut trashes = Vec::new();
        let mut moves = Vec::new();
        let mut creates = Vec::new();
        for op in ops {
            match op {
                FsOp::Trash(path) => trashes.push(path.clone()),
                FsOp::Rename { from, to } => moves.push(Move {
                    id: 0,
                    src: from.clone(),
                    home: from.clone(),
                    to: to.clone(),
                    parked: false,
                }),
                FsOp::CreateDir(path, restore) => {
                    creates.push((path, Step::CreateDir(path.clone(), *restore)));
                }
                FsOp::CreateFile(path, restore) => {
                    creates.push((path, Step::CreateFile(path.clone(), *restore)));
                }
            }
        }
        trashes.sort_by_key(|path| Reverse(path.components().count()));
        moves.sort_by_key(|m| m.to.components().count());
        creates.sort_by_key(|(path, _)| path.components().count());

        let refused_at = refused_claims(&moves);

        let mut steps: Vec<Step> = trashes.into_iter().map(Step::Trash).collect();
        let mut refused = Vec::new();
        for (mut m, taken) in moves.into_iter().zip(refused_at) {
            if taken {
                refused.push(m);
            } else {
                m.id = steps.len();
                steps.push(Step::Move(m));
            }
        }
        steps.extend(creates.into_iter().map(|(_, step)| step));

        let mut order = Self::default();
        order.steps.resize_with(steps.len(), || None);
        for (id, step) in steps.into_iter().enumerate() {
            order.insert(id, step);
            order.queue(id);
        }
        (order, refused)
    }

    fn insert(&mut self, id: usize, step: Step) {
        match &step {
            Step::Trash(path) => {
                self.trashes.insert(path.clone(), id);
                let name = name_of(path);
                *self.trashed_names.entry(name).or_default() += 1;
            }
            Step::Move(m) => {
                self.moves_from.insert(m.src.clone(), id);
                self.homes.insert(m.home.clone(), id);
                self.moves_to.insert(m.to.clone(), id);
                if !m.parked {
                    self.unparked.insert(park_key(&m.src, id));
                    self.waited_for.insert(park_key(&m.src, id));
                }
            }
            Step::CreateDir(path, _) | Step::CreateFile(path, _) => {
                self.creates_at.insert(path.clone(), id);
            }
        }
        self.steps[id] = Some(step);
    }

    /// Take step `id` out, and wake what waited for it.
    fn take(&mut self, id: usize) -> Option<Step> {
        let step = self.steps.get_mut(id)?.take()?;
        match &step {
            Step::Trash(path) => {
                self.trashes.remove(path, &id);
                self.wake(&Wait::path(path));
                let name = name_of(path);
                if let Some(count) = self.trashed_names.get_mut(&name) {
                    *count -= 1;
                    if *count == 0 {
                        self.trashed_names.remove(&name);
                        self.wake(&Wait::Name(name));
                    }
                }
            }
            Step::Move(m) => {
                self.moves_from.remove(&m.src, &id);
                self.homes.remove(&m.home, &id);
                self.moves_to.remove(&m.to, &id);
                self.unparked.remove(&park_key(&m.src, id));
                self.waited_for.remove(&park_key(&m.src, id));
                self.wake_left(&m.src);
                self.wake(&Wait::path(&m.to));
                // What was to go along with this one may now be what others
                // wait for.
                for (path, ids) in self.moves_from.inside(&m.src) {
                    for &other in ids {
                        if self.unparked.contains(&park_key(path, other)) {
                            self.waited_for.insert(park_key(path, other));
                        }
                    }
                }
            }
            Step::CreateDir(path, _) | Step::CreateFile(path, _) => {
                self.creates_at.remove(path, &id);
                self.wake(&Wait::path(path));
            }
        }
        Some(step)
    }

    /// Have step `id` looked at: a create when no move can run, another in this
    /// sweep if it has not passed the step, else in the next.
    fn queue(&mut self, id: usize) {
        let Some(Some(step)) = self.steps.get(id) else {
            return;
        };
        if step.is_create() {
            self.creates.insert(id);
        } else if self.running.is_some_and(|running| id <= running) {
            self.next_sweep.insert(id);
        } else {
            self.sweep.insert(id);
        }
    }

    fn wake(&mut self, wait: &Wait) {
        for id in self.waiting.remove(wait).unwrap_or_default() {
            self.queue(id);
        }
    }

    /// Wake what waited for the move that was at `path`.
    fn wake_left(&mut self, path: &Path) {
        self.wake(&Wait::path(path));
        for dir in parents(path) {
            let wait = Wait::Inside(dir.to_path_buf());
            if self.waiting.contains_key(&wait) && self.moves_from.inside(dir).next().is_none() {
                self.wake(&wait);
            }
        }
    }

    /// True when a step other than `me` still has to take away what is at
    /// `path`.
    fn occupied(&self, path: &Path, me: usize) -> bool {
        let other = |ids: &[usize]| ids.iter().any(|&id| id != me);
        [&self.moves_from, &self.trashes].into_iter().any(|held| {
            other(held.get(path))
                || held
                    .spelled_like(path)
                    .any(|(p, ids)| other(ids) && names_in_other_case(p, path))
        })
    }

    /// A directory above `to` that is not yet the one the edit means: one is
    /// still to leave it, or to arrive there.
    fn unsettled_parent(&self, to: &Path) -> Option<Wait> {
        parents(to)
            .find(|dir| {
                // No step has this id, so each one counts.
                self.occupied(dir, usize::MAX)
                    || !self.moves_to.get(dir).is_empty()
                    || !self.creates_at.get(dir).is_empty()
            })
            .map(Wait::path)
    }

    /// What step `id` waits for, if it cannot run now.
    fn waits_for(&self, id: usize, step: &Step) -> Option<Wait> {
        match step {
            // What is to leave the directory goes first.
            Step::Trash(path) => self
                .moves_from
                .inside(path)
                .next()
                .map(|_| Wait::Inside(path.clone())),
            Step::Move(m) => self
                .unsettled_parent(&m.to)
                .or_else(|| (m.src != m.to && self.occupied(&m.to, id)).then(|| Wait::path(&m.to))),
            // A move to the same path goes first, and so does the trash that a
            // restore takes its entry from.
            Step::CreateDir(path, restore) | Step::CreateFile(path, restore) => self
                .unsettled_parent(path)
                .or_else(|| {
                    (self.occupied(path, id) || !self.moves_to.get(path).is_empty())
                        .then(|| Wait::path(path))
                })
                .or_else(|| {
                    let name = name_of(path);
                    (*restore && self.trashed_names.contains_key(&name)).then(|| Wait::Name(name))
                }),
        }
    }

    /// True when step `id` is pending and can run now. Otherwise it is noted
    /// what it waits for.
    fn can_run(&mut self, id: usize) -> bool {
        let Some(Some(step)) = self.steps.get(id) else {
            return false;
        };
        let wait = self.waits_for(id, step);
        #[cfg(test)]
        {
            self.checks += 1;
        }
        match wait {
            Some(wait) => {
                self.waiting.entry(wait).or_default().push(id);
                false
            }
            None => true,
        }
    }

    /// The next step to run, or move to park. `None` when every step was run.
    pub(super) fn next_step(&mut self) -> Option<Next> {
        loop {
            if let Some(id) = self.sweep.pop_first() {
                if self.can_run(id) {
                    self.running = Some(id);
                    return self.take(id).map(Next::Run);
                }
                continue;
            }
            self.running = None;
            if !self.next_sweep.is_empty() {
                std::mem::swap(&mut self.sweep, &mut self.next_sweep);
                continue;
            }
            // Creates wait for the moves that can run without them, so that
            // none takes the old place of an entry that may have to go back to
            // it.
            if let Some(id) = self.creates.pop_first() {
                if self.can_run(id) {
                    return self.take(id).map(Next::Run);
                }
                continue;
            }
            let id = self.to_park()?;
            return match self.take(id)? {
                Step::Move(m) => Some(Next::Park(m)),
                step => Some(Next::Run(step)),
            };
        }
    }

    /// Return a parked move, whose `src` is now its temporary name.
    pub(super) fn put_back(&mut self, m: Move) {
        let id = m.id;
        self.insert(id, Step::Move(m));
        self.queue(id);
    }

    /// True when other steps wait for move `id` to leave. A directory takes
    /// what is in it along, so an entry that goes where its directory goes is
    /// not the one to park.
    fn is_waited_for(&self, id: usize) -> bool {
        let Some(Some(Step::Move(m))) = self.steps.get(id) else {
            return false;
        };
        let along = parents(&m.src).any(|dir| {
            self.moves_from.get(dir).iter().any(|&other| {
                matches!(&self.steps[other], Some(Step::Move(d))
                    if goes_along(&m.src, &m.to, &d.src, &d.to))
            })
        });
        !along
            && (is_inside(&m.to, &m.src)
                || self.moves_to.get(&m.src).iter().any(|&other| other != id)
                || self.moves_to.inside(&m.src).next().is_some()
                || !self.creates_at.get(&m.src).is_empty()
                || self.creates_at.inside(&m.src).next().is_some()
                || parents(&m.src).any(|dir| !self.trashes.get(dir).is_empty()))
    }

    /// When nothing can run, the move to set aside: of those that others wait
    /// for, the one deepest down, and the first of those.
    fn to_park(&mut self) -> Option<usize> {
        while let Some(&key) = self.waited_for.first() {
            #[cfg(test)]
            {
                self.checks += 1;
            }
            if self.is_waited_for(key.1) {
                return Some(key.1);
            }
            // Nothing comes to wait for it until its path changes or a move
            // of a directory above it is taken, and either puts it back.
            self.waited_for.remove(&key);
        }
        self.unparked.first().map(|&(_, id)| id)
    }

    /// The nearest directory above `path` that no step takes away, to hold a
    /// temporary name.
    pub(super) fn staging_dir<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        parents(path).find(|dir| {
            !dir.ancestors()
                .any(|a| !self.moves_from.get(a).is_empty() || !self.trashes.get(a).is_empty())
        })
    }

    /// Follow the entry renamed from `from` to `to` in the paths of what is
    /// there now. Targets are paths after the edit and stay. This costs what is
    /// pending inside `from`, so over an edit each path is rewritten at most
    /// twice (parked, then placed) for each directory above it.
    pub(super) fn moved(&mut self, from: &Path, to: &Path) {
        for (old, new, id) in self.moves_from.rename(from, to) {
            if let Some(Some(Step::Move(m))) = self.steps.get_mut(id) {
                m.src.clone_from(&new);
                if !m.parked {
                    self.unparked.remove(&park_key(&old, id));
                    self.waited_for.remove(&park_key(&old, id));
                    self.unparked.insert(park_key(&new, id));
                    self.waited_for.insert(park_key(&new, id));
                }
            }
            self.wake_left(&old);
            self.queue(id);
        }
        for (old, new, id) in self.trashes.rename(from, to) {
            if let Some(Some(Step::Trash(path))) = self.steps.get_mut(id) {
                *path = new;
            }
            self.wake(&Wait::path(&old));
            self.queue(id);
        }
        for (_, new, id) in self.homes.rename(from, to) {
            if let Some(Some(Step::Move(m))) = self.steps.get_mut(id) {
                m.home = new;
            }
        }
        self.stranded.rename(from, to);
    }

    /// Note that the entry at `at` stayed there, though the edit moves it to
    /// `to` or trashes it.
    pub(super) fn strand(&mut self, at: PathBuf, to: Option<PathBuf>) {
        self.stranded_targets.extend(to.clone());
        self.stranded.insert(at, to);
    }

    /// The directory that keeps anything from going to `path`: one that did not
    /// arrive above it, or did not leave.
    pub(super) fn blocking_dir<'a>(&'a self, path: &'a Path) -> Option<&'a Path> {
        parents(path).find_map(|dir| {
            if let Some(target) = self.stranded_targets.get(dir) {
                return Some(target.as_path());
            }
            self.stranded
                .key(dir)
                .filter(|at| is_real_dir(at))
                .or_else(|| {
                    self.stranded
                        .spelled_like(dir)
                        .map(|(at, _)| at)
                        .find(|at| names_in_other_case(at, dir) && is_real_dir(at))
                })
        })
    }

    /// True when `m` was only to stay in a directory whose own move failed,
    /// which leaves nothing to do or to say.
    pub(super) fn stays_with_stranded(&self, m: &Move) -> bool {
        parents(&m.src).any(|dir| {
            self.stranded
                .get(dir)
                .iter()
                .flatten()
                .any(|to| goes_along(&m.src, &m.to, dir, to))
        })
    }

    /// An entry inside `dir` that was to be moved out of it and could not be.
    pub(super) fn held_in<'a>(&'a self, dir: &'a Path) -> Option<&'a Path> {
        self.stranded
            .inside(dir)
            .find(|(at, to)| to.iter().any(Option::is_some) && at.symlink_metadata().is_ok())
            .map(|(at, _)| at)
    }

    /// The steps never run, which is a fault in this module.
    pub(super) fn unfinished(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run every step of `ops` on paths alone, and give how many times a step
    /// was looked at.
    fn checks(ops: &[FsOp]) -> usize {
        let (mut order, refused) = Order::new(ops);
        assert!(refused.is_empty());
        let mut parked = 0;
        while let Some(next) = order.next_step() {
            match next {
                Next::Run(Step::Move(m)) if m.src != m.to => order.moved(&m.src, &m.to),
                Next::Run(_) => {}
                Next::Park(mut m) => {
                    let temp = order.staging_dir(&m.src).unwrap();
                    let temp = temp.join(format!(".parked-{parked}"));
                    parked += 1;
                    order.moved(&m.src, &temp);
                    m.src = temp;
                    m.parked = true;
                    order.put_back(m);
                }
            }
        }
        assert_eq!(order.unfinished().count(), 0);
        order.checks
    }

    fn rename(from: String, to: String) -> FsOp {
        FsOp::Rename {
            from: PathBuf::from(from),
            to: PathBuf::from(to),
        }
    }

    /// Looking at each step a few times is linear; looking at every step after
    /// each one would take millions.
    fn assert_linear(ops: &[FsOp]) {
        let checks = checks(ops);
        assert!(
            checks <= 6 * ops.len(),
            "{checks} checks for {} steps",
            ops.len()
        );
    }

    const ROWS: usize = 3000;

    #[test]
    fn a_long_chain_of_names_is_ordered_in_linear_work() {
        let ops: Vec<FsOp> = (0..ROWS)
            .map(|i| rename(format!("/r/n{i}"), format!("/r/n{}", i + 1)))
            .collect();
        assert_linear(&ops);
    }

    #[test]
    fn many_swaps_are_ordered_in_linear_work() {
        let ops: Vec<FsOp> = (0..ROWS)
            .map(|i| rename(format!("/r/n{i}"), format!("/r/n{}", i ^ 1)))
            .collect();
        assert_linear(&ops);
    }

    #[test]
    fn a_renamed_directory_of_many_files_is_ordered_in_linear_work() {
        let mut ops = vec![rename("/r/old".into(), "/r/new".into())];
        ops.extend((0..ROWS).map(|i| rename(format!("/r/old/f{i}"), format!("/r/new/f{i}"))));
        assert_linear(&ops);
    }

    #[test]
    fn swapped_directories_of_many_files_are_ordered_in_linear_work() {
        let mut ops = vec![
            rename("/r/a".into(), "/r/b".into()),
            rename("/r/b".into(), "/r/a".into()),
        ];
        // Each file keeps its path, so each changes its directory.
        ops.extend((0..ROWS).map(|i| rename(format!("/r/a/x{i}"), format!("/r/a/x{i}"))));
        ops.extend((0..ROWS).map(|i| rename(format!("/r/b/y{i}"), format!("/r/b/y{i}"))));
        assert_linear(&ops);
    }
}
