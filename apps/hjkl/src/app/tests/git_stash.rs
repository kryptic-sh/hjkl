//! The stash picker's actions, on real repositories.

use std::path::Path;
use std::time::{
    Duration,
    Instant,
};

use git2::{
    Oid,
    Repository,
    Signature,
    StashFlags,
    StatusOptions,
};
use ttyr::event::{
    KeyCode,
    KeyEvent,
    KeyModifiers,
};

use crate::app::App;
use crate::app::git_confirm::GitConfirm;
use crate::test_cwd::CwdGuard;

/// A repository with `a.txt`, `b.txt` and `c.txt` committed as `base`, as the
/// working directory. `repo` stands for whatever else uses the repository.
struct Fixture {
    repo: Repository,
    // Dropped before `dir`: Windows cannot remove the working directory.
    _cwd: CwdGuard,
    dir: tempfile::TempDir,
}

fn signature() -> Signature<'static> {
    Signature::now("hjkl test", "test@example.com").unwrap()
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        // As `hjkl-app`'s git tests do: the repository's own config outranks
        // the user's, for the `git` the app runs too.
        let hooks = dir.path().join(".git/empty-hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let info = dir.path().join(".git/info");
        std::fs::create_dir_all(&info).unwrap();
        std::fs::write(info.join("attributes"), "* -text\n").unwrap();
        let mut config = repo.config().unwrap();
        for (key, value) in [
            ("core.autocrlf", "false"),
            ("core.eol", "lf"),
            ("core.hooksPath", ".git/empty-hooks"),
            ("commit.gpgsign", "false"),
            ("user.name", "hjkl test"),
            ("user.email", "test@example.com"),
        ] {
            config.set_str(key, value).unwrap();
        }
        let cwd = CwdGuard::enter(dir.path());
        let fixture = Self {
            repo,
            _cwd: cwd,
            dir,
        };
        for name in ["a.txt", "b.txt", "c.txt"] {
            fixture.write(name, "base\n");
        }
        fixture.commit("init");
        fixture
    }

    /// Run `git` in the repository, for what git2 would do differently.
    fn git(&self, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(self.dir.path())
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Replace the directory `d` by a file holding `mine`.
    fn replace_dir_by_file(&self) {
        std::fs::remove_dir_all(self.dir.path().join("d")).unwrap();
        self.write("d", "mine\n");
    }

    /// Commit the directory `d` holding one file, `d/h`.
    fn commit_dir(&self) {
        std::fs::create_dir(self.dir.path().join("d")).unwrap();
        self.write("d/h", "base\n");
        self.stage("d/h");
        self.commit_index("add d");
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.dir.path().join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap()
    }

    fn stage(&self, name: &str) {
        let mut index = self.repo.index().unwrap();
        index.add_path(Path::new(name)).unwrap();
        index.write().unwrap();
    }

    fn commit(&self, message: &str) {
        for name in ["a.txt", "b.txt", "c.txt"] {
            self.stage(name);
        }
        self.commit_index(message);
    }

    /// Delete `name` and commit that.
    fn commit_removal(&self, name: &str) {
        std::fs::remove_file(self.dir.path().join(name)).unwrap();
        let mut index = self.repo.index().unwrap();
        index.remove_path(Path::new(name)).unwrap();
        index.write().unwrap();
        self.commit_index("remove");
    }

    fn commit_index(&self, message: &str) {
        let tree_id = self.repo.index().unwrap().write_tree().unwrap();
        let tree = self.repo.find_tree(tree_id).unwrap();
        let parent = self.repo.head().ok().map(|h| h.peel_to_commit().unwrap());
        let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
        let sig = signature();
        self.repo
            .commit(Some("HEAD"), &sig, &sig, message, &tree, &parents)
            .unwrap();
    }

    /// Have git ignore `name`, for this repository only.
    fn ignore(&self, name: &str) {
        let info = self.dir.path().join(".git/info");
        std::fs::create_dir_all(&info).unwrap();
        std::fs::write(info.join("exclude"), format!("{name}\n")).unwrap();
    }

    /// Stash a change of `name` to `text`.
    fn stash(&mut self, name: &str, text: &str, message: &str) -> Oid {
        self.write(name, text);
        self.repo.stash_save(&signature(), message, None).unwrap()
    }

    /// Stash `a.txt` changed to `stashed` with an untracked file `new`, as
    /// `git stash -u` does.
    fn stash_with_untracked(&mut self, new: &[u8]) -> Oid {
        self.write("a.txt", "stashed\n");
        std::fs::write(self.dir.path().join("new"), new).unwrap();
        self.repo
            .stash_save(
                &signature(),
                "untracked",
                Some(StashFlags::INCLUDE_UNTRACKED),
            )
            .unwrap()
    }

    /// The paths that differ from `HEAD`, untracked ones included.
    fn changed_paths(&self) -> Vec<String> {
        let mut options = StatusOptions::new();
        options.include_untracked(true);
        let statuses = self.repo.statuses(Some(&mut options)).unwrap();
        statuses
            .iter()
            .map(|s| s.path().unwrap().to_string())
            .collect()
    }

    fn stashes(&mut self) -> Vec<Oid> {
        let mut ids = Vec::new();
        self.repo
            .stash_foreach(|_, _, id| {
                ids.push(*id);
                true
            })
            .unwrap();
        ids
    }
}

/// Open the stash picker and wait for its list.
fn open_stash_picker(app: &mut App) {
    app.open_git_stash_picker();
    let picker = app.picker.as_mut().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !picker.scan_done() {
        assert!(Instant::now() < deadline, "the stash scan did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
    picker.refresh();
}

fn app_with_stash_picker() -> App {
    let mut app = App::new(None, false, None, None).unwrap();
    open_stash_picker(&mut app);
    app
}

/// As [`app_with_stash_picker`], with `file` open in the buffer behind it.
fn app_with_stash_picker_over(file: &Path) -> App {
    let mut app = App::new(Some(file.to_path_buf()), false, None, None).unwrap();
    open_stash_picker(&mut app);
    app
}

/// Apply or pop the newest stash from the picker, and return the last message.
fn run_action(app: &mut App, action: &str) -> String {
    match action {
        "apply" => press(app, KeyCode::Enter),
        _ => alt(app, 'p'),
    }
    app.bus.last_body_or_empty().to_string()
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_keypress(KeyEvent::new(code, KeyModifiers::NONE));
}

fn alt(app: &mut App, c: char) {
    app.handle_keypress(KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT));
}

#[test]
fn a_stash_made_elsewhere_does_not_change_which_one_is_dropped() {
    let mut fx = Fixture::new();
    let older = fx.stash("a.txt", "older\n", "older");
    fx.stash("b.txt", "chosen\n", "chosen");
    let mut app = app_with_stash_picker();
    let newer = fx.stash("c.txt", "newer\n", "newer");

    alt(&mut app, 'd');
    press(&mut app, KeyCode::Char('y'));

    assert_eq!(fx.stashes(), [newer, older]);
}

#[test]
fn a_stash_made_elsewhere_does_not_change_which_one_is_popped() {
    let mut fx = Fixture::new();
    let older = fx.stash("a.txt", "older\n", "older");
    fx.stash("b.txt", "chosen\n", "chosen");
    let mut app = app_with_stash_picker();
    let newer = fx.stash("c.txt", "newer\n", "newer");

    alt(&mut app, 'p');

    assert!(app.git_confirm.is_none(), "a pop does not ask");
    assert_eq!(fx.stashes(), [newer, older]);
    assert_eq!(fx.read("b.txt"), "chosen\n");
    assert_eq!(fx.read("c.txt"), "base\n");
}

#[test]
fn a_stash_made_elsewhere_does_not_change_which_one_is_applied() {
    let mut fx = Fixture::new();
    let older = fx.stash("a.txt", "older\n", "older");
    let chosen = fx.stash("b.txt", "chosen\n", "chosen");
    let mut app = app_with_stash_picker();
    let newer = fx.stash("c.txt", "newer\n", "newer");

    press(&mut app, KeyCode::Enter);

    assert_eq!(fx.stashes(), [newer, chosen, older]);
    assert_eq!(fx.read("b.txt"), "chosen\n");
    assert_eq!(fx.read("c.txt"), "base\n");
}

#[test]
fn a_stash_that_is_gone_is_reported_and_nothing_else_is_touched() {
    for action in ["apply", "pop", "drop"] {
        let mut fx = Fixture::new();
        let older = fx.stash("a.txt", "older\n", "older");
        fx.stash("b.txt", "chosen\n", "chosen");
        let mut app = app_with_stash_picker();
        fx.repo.stash_drop(0).unwrap();

        match action {
            "apply" => press(&mut app, KeyCode::Enter),
            "pop" => alt(&mut app, 'p'),
            _ => alt(&mut app, 'd'),
        }

        let msg = app.bus.last_body_or_empty().to_string();
        assert!(msg.contains("is gone"), "{action}: {msg:?}");
        assert!(app.git_confirm.is_none(), "{action}: nothing to ask");
        assert_eq!(fx.stashes(), [older], "{action}");
        assert_eq!(fx.read("a.txt"), "base\n", "{action}");
    }
}

#[test]
fn a_stash_dropped_elsewhere_during_the_question_leaves_the_others() {
    let mut fx = Fixture::new();
    let older = fx.stash("a.txt", "older\n", "older");
    fx.stash("b.txt", "chosen\n", "chosen");
    let mut app = app_with_stash_picker();

    alt(&mut app, 'd');
    fx.repo.stash_drop(0).unwrap();
    press(&mut app, KeyCode::Char('y'));

    let msg = app.bus.last_body_or_empty().to_string();
    assert!(msg.contains("is gone"), "{msg:?}");
    assert_eq!(fx.stashes(), [older]);
}

#[test]
fn a_branch_named_stash_does_not_keep_a_stash_from_being_dropped() {
    for action in ["pop", "drop"] {
        let mut fx = Fixture::new();
        fx.stash("a.txt", "stashed\n", "chosen");
        {
            let head = fx.repo.head().unwrap().peel_to_commit().unwrap();
            fx.repo.branch("stash", &head, false).unwrap();
        }
        let mut app = app_with_stash_picker();

        match action {
            "pop" => alt(&mut app, 'p'),
            _ => {
                alt(&mut app, 'd');
                press(&mut app, KeyCode::Char('y'));
            }
        }

        let msg = app.bus.last_body_or_empty().to_string();
        assert!(!msg.contains("not"), "{action}: {msg:?}");
        assert!(fx.stashes().is_empty(), "{action}");
    }
}

#[test]
fn a_drop_waits_for_the_confirmation_and_another_key_cancels() {
    let mut fx = Fixture::new();
    let older = fx.stash("a.txt", "older\n", "older");
    let chosen = fx.stash("b.txt", "chosen\n", "chosen");

    for cancel in [KeyCode::Char('n'), KeyCode::Char('x'), KeyCode::Esc] {
        let mut app = app_with_stash_picker();
        alt(&mut app, 'd');
        let prompt = app.git_confirm.as_ref().map(GitConfirm::prompt);
        // The branch in the message is whatever `init.defaultBranch` names.
        let prompt = prompt.unwrap();
        assert!(prompt.starts_with("Drop stash? (y/n) On "), "{prompt:?}");
        assert!(prompt.ends_with(": chosen"), "{prompt:?}");
        assert_eq!(fx.stashes(), [chosen, older], "asked, not yet dropped");

        press(&mut app, cancel);

        assert!(app.git_confirm.is_none(), "{cancel:?} must cancel");
        assert_eq!(fx.stashes(), [chosen, older], "{cancel:?}");
    }

    let mut app = app_with_stash_picker();
    alt(&mut app, 'd');
    press(&mut app, KeyCode::Char('y'));
    assert!(app.git_confirm.is_none());
    assert_eq!(fx.stashes(), [older]);
}

#[test]
fn a_conflict_keeps_the_stash_and_refreshes_the_open_buffer() {
    for action in ["apply", "pop"] {
        let mut fx = Fixture::new();
        let chosen = fx.stash("a.txt", "stashed\n", "chosen");
        fx.write("a.txt", "committed\n");
        fx.commit("change a");
        let mut app = app_with_stash_picker_over(&fx.dir.path().join("a.txt"));

        let msg = run_action(&mut app, action);

        assert!(msg.contains("conflict"), "{action}: {msg:?}");
        assert!(fx.read("a.txt").contains("<<<<<<<"), "precondition");
        let buffer = app.active_editor().buffer().as_string();
        assert!(buffer.contains("<<<<<<<"), "{action}: {buffer:?}");
        assert_eq!(fx.stashes(), [chosen], "{action}");
    }
}

#[test]
fn an_untracked_file_that_collides_with_a_commit_keeps_both() {
    let cases: [(&[u8], &[u8]); 2] = [
        (b"stashed\n", b"committed\n"),
        (b"stashed\0binary", b"committed\0binary"),
    ];
    for (stashed, committed) in cases {
        for action in ["apply", "pop"] {
            let mut fx = Fixture::new();
            let chosen = fx.stash_with_untracked(stashed);
            std::fs::write(fx.dir.path().join("new"), committed).unwrap();
            fx.stage("new");
            fx.commit("add new");
            let mut app = app_with_stash_picker();

            let msg = run_action(&mut app, action);

            assert!(msg.contains("new already exists"), "{action}: {msg:?}");
            assert!(msg.contains("the stash is kept"), "{action}: {msg:?}");
            assert_eq!(fx.stashes(), [chosen], "{action}");
            assert_eq!(std::fs::read(fx.dir.path().join("new")).unwrap(), committed);
            // git has applied the tracked part by then.
            assert_eq!(fx.changed_paths(), ["a.txt"], "{action}");
        }
    }
}

#[test]
fn an_untracked_file_in_the_working_tree_is_not_overwritten() {
    for ignored in [false, true] {
        for action in ["apply", "pop"] {
            let mut fx = Fixture::new();
            let chosen = fx.stash_with_untracked(b"stashed\n");
            if ignored {
                fx.ignore("new");
            }
            fx.write("new", "mine\n");
            let mut app = app_with_stash_picker();

            let msg = run_action(&mut app, action);

            let case = format!("{action}, ignored: {ignored}");
            assert!(msg.contains("new already exists"), "{case}: {msg:?}");
            assert_eq!(fx.read("new"), "mine\n", "{case}");
            assert_eq!(fx.stashes(), [chosen], "{case}");
        }
    }
}

#[test]
fn an_untracked_file_where_head_deleted_a_stashed_one_is_not_overwritten() {
    for action in ["apply", "pop"] {
        let mut fx = Fixture::new();
        let chosen = fx.stash("a.txt", "stashed\n", "chosen");
        fx.commit_removal("a.txt");
        fx.write("a.txt", "mine\n");
        let mut app = app_with_stash_picker();

        let msg = run_action(&mut app, action);

        assert!(msg.contains("a.txt"), "{action}: {msg:?}");
        assert!(msg.contains("the stash is kept"), "{action}: {msg:?}");
        assert_eq!(fx.read("a.txt"), "mine\n", "{action}");
        assert_eq!(fx.stashes(), [chosen], "{action}");
    }
}

#[cfg(unix)]
#[test]
fn a_pop_restores_a_file_that_replaced_a_symlink() {
    let mut fx = Fixture::new();
    let link = fx.dir.path().join("l");
    std::os::unix::fs::symlink("a.txt", &link).unwrap();
    fx.stage("l");
    fx.commit_index("add l");
    std::fs::remove_file(&link).unwrap();
    fx.write("l", "a file now\n");
    fx.git(&["stash", "push", "-q"]);
    std::fs::remove_file(&link).unwrap();
    let mut app = app_with_stash_picker();

    let msg = run_action(&mut app, "pop");

    assert!(msg.starts_with("popped"), "{msg:?}");
    assert!(!link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(fx.read("l"), "a file now\n");
    assert!(fx.stashes().is_empty());
}

#[test]
fn a_file_where_a_stashed_deletion_has_a_directory_is_kept() {
    for action in ["apply", "pop"] {
        let mut fx = Fixture::new();
        fx.commit_dir();
        std::fs::remove_file(fx.dir.path().join("d/h")).unwrap();
        fx.git(&["stash", "push", "-q"]);
        let chosen = fx.stashes();
        fx.replace_dir_by_file();
        let mut app = app_with_stash_picker();

        let msg = run_action(&mut app, action);

        assert!(msg.contains("the stash is kept"), "{action}: {msg:?}");
        assert_eq!(fx.read("d"), "mine\n", "{action}");
        assert_eq!(fx.stashes(), chosen, "{action}");
    }
}

#[test]
fn a_file_where_a_stashed_addition_needs_a_directory_is_kept() {
    for ignorecase in ["false", "true"] {
        for action in ["apply", "pop"] {
            let mut fx = Fixture::new();
            fx.repo
                .config()
                .unwrap()
                .set_str("core.ignorecase", ignorecase)
                .unwrap();
            fx.commit_dir();
            fx.write("d/g", "stashed\n");
            fx.git(&["add", "d/g"]);
            fx.git(&["stash", "push", "-q"]);
            let chosen = fx.stashes();
            fx.replace_dir_by_file();
            let mut app = app_with_stash_picker();

            let msg = run_action(&mut app, action);

            let case = format!("{action}, ignorecase: {ignorecase}");
            assert!(msg.contains("the stash is kept"), "{case}: {msg:?}");
            assert_eq!(fx.read("d"), "mine\n", "{case}");
            assert_eq!(fx.stashes(), chosen, "{case}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_where_a_stashed_addition_needs_a_directory_is_kept() {
    for action in ["apply", "pop"] {
        let mut fx = Fixture::new();
        fx.commit_dir();
        fx.write("d/g", "stashed\n");
        fx.git(&["add", "d/g"]);
        fx.git(&["stash", "push", "-q"]);
        let chosen = fx.stashes();
        let dir = fx.dir.path().join("d");
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::create_dir(fx.dir.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink("elsewhere", &dir).unwrap();
        let mut app = app_with_stash_picker();

        let msg = run_action(&mut app, action);

        assert!(msg.contains("the stash is kept"), "{action}: {msg:?}");
        assert_eq!(std::fs::read_link(&dir).unwrap(), Path::new("elsewhere"));
        assert!(!dir.join("g").exists(), "{action}");
        assert_eq!(fx.stashes(), chosen, "{action}");
    }
}

#[test]
fn a_failed_apply_refreshes_the_buffer_of_a_file_it_wrote() {
    for action in ["apply", "pop"] {
        let mut fx = Fixture::new();
        // The change to `a.txt` is applied before `new` stops the apply.
        let chosen = fx.stash_with_untracked(b"stashed\n");
        fx.write("new", "mine\n");
        let mut app = app_with_stash_picker_over(&fx.dir.path().join("a.txt"));

        let msg = run_action(&mut app, action);

        assert!(msg.contains("new already exists"), "{action}: {msg:?}");
        assert_eq!(fx.read("a.txt"), "stashed\n", "precondition");
        let buffer = app.active_editor().buffer().as_string();
        assert!(buffer.starts_with("stashed"), "{action}: {buffer:?}");
        assert_eq!(fx.stashes(), [chosen], "{action}");
    }
}

#[test]
fn the_drop_question_shows_its_keys_before_a_long_message() {
    let mut fx = Fixture::new();
    let message = "long ".repeat(40);
    fx.stash("a.txt", "stashed\n", &message);
    let mut app = app_with_stash_picker();

    alt(&mut app, 'd');

    let line = crate::render::status_line_text(&app, 40);
    let visible: String = line.chars().take(40).collect();
    assert!(visible.starts_with("Drop stash? (y/n) "), "{visible:?}");
    assert!(line.contains("long long"), "{line:?}");
}

#[test]
fn an_error_that_is_not_a_conflict_does_not_say_so() {
    for action in ["apply", "pop"] {
        let mut fx = Fixture::new();
        let chosen = fx.stash("a.txt", "stashed\n", "chosen");
        fx.write("a.txt", "local\n");
        let mut app = app_with_stash_picker();

        let msg = run_action(&mut app, action);

        assert!(msg.contains("a.txt"), "{action}: {msg:?}");
        assert!(msg.contains("the stash is kept"), "{action}: {msg:?}");
        assert!(!msg.contains("conflict"), "{action}: {msg:?}");
        assert_eq!(fx.read("a.txt"), "local\n", "{action}");
        assert_eq!(fx.stashes(), [chosen], "{action}");
    }
}

#[test]
fn an_apply_over_an_unresolved_conflict_does_not_report_a_new_one() {
    let mut fx = Fixture::new();
    let chosen = fx.stash("a.txt", "stashed\n", "chosen");
    fx.write("a.txt", "committed\n");
    fx.commit("change a");

    for (attempt, new_conflict) in [("first", true), ("second", false)] {
        let mut app = app_with_stash_picker();

        let msg = run_action(&mut app, "apply");

        assert_eq!(
            msg.contains("conflict —"),
            new_conflict,
            "{attempt}: {msg:?}"
        );
        assert_eq!(fx.stashes(), [chosen], "{attempt}");
    }
}
