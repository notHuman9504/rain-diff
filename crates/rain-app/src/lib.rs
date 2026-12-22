//! The Rune review window. A worker loads Git data while the window draws its first frame.
//! [App::poll] installs the result and synchronizes the reader with the shared session.

mod app;
#[cfg(feature = "design-mode")]
mod design;
#[cfg(not(feature = "design-mode"))]
#[path = "design_off.rs"]
mod design;
mod icon;
mod keys;
mod load;
mod note_window;
mod palette;
mod peek_window;
mod render;
mod settings;
pub mod theme;
mod title_bar;
mod view;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use rain_core::{Launch, RepoLaunch, Shared};
use rune::tok::TextStyle;
use rune::{AppSpec, Tx};

pub use app::{App, ComposerState, LayoutSnapshot, LayoutState, Overlay, Phase};
pub use keys::{command_of, on_key};
pub use load::LARGE_FILE_LINES;
pub use peek_window::PeekWindow;
pub use render::render_overview;
pub use settings::{CodeSize, Density, Settings, Theme, ViewLayout};
pub use view::view;

pub const CODE: TextStyle = TextStyle::new(13.0, 400.0).mono();

const MONO_FILES: [&str; 3] = [
    "JetBrainsMonoNerdFontMono-Regular.ttf",
    "JetBrainsMonoNerdFontMono-Medium.ttf",
    "JetBrainsMonoNerdFontMono-Bold.ttf",
];
const SANS_FILES: [&str; 3] = ["segoeui.ttf", "seguisb.ttf", "segoeuib.ttf"];

/// Font files and the (sans, mono) family lists for `AppSpec`. Uses the installed JetBrains
/// Mono and Segoe UI when both are found, else Rune's built-in Inter with the system mono.
pub fn fonts() -> (&'static [&'static [u8]], (&'static str, &'static str)) {
    static FONTS: OnceLock<(Vec<&'static [u8]>, bool)> = OnceLock::new();
    let (files, found) = FONTS.get_or_init(load_fonts);
    if *found {
        (files.as_slice(), ("Segoe UI", "JetBrainsMono Nerd Font Mono, ui-monospace"))
    } else {
        (&[], ("Inter", "ui-monospace, Inter"))
    }
}

fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts"));
    }
    if let Some(win) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(win).join("Fonts"));
    }
    dirs
}

fn read_font(name: &str) -> Option<&'static [u8]> {
    let bytes = font_dirs().into_iter().find_map(|d| std::fs::read(d.join(name)).ok())?;
    Some(Box::leak(bytes.into_boxed_slice()))
}

fn load_fonts() -> (Vec<&'static [u8]>, bool) {
    let mono: Vec<_> = MONO_FILES.iter().filter_map(|f| read_font(f)).collect();
    let sans: Vec<_> = SANS_FILES.iter().filter_map(|f| read_font(f)).collect();
    if mono.is_empty() || sans.is_empty() {
        return (Vec::new(), false);
    }
    (sans.into_iter().chain(mono).collect(), true)
}

static START: OnceLock<(Launch, Arc<Shared>, Instant)> = OnceLock::new();

/// `--fixture`, `--overview`, `--session`, `--goto`, `--comments`, `--repo` (repeatable, with
/// `--base`/`--target`/`--merge-base` applying to all), `--clean`, `-w`: read from the arguments
/// Rune did not take, for runs where no CLI built the [`Launch`] (scenes, `cargo run -p rain`).
pub fn launch_from_args(args: &[String]) -> Launch {
    let mut l = Launch::default();
    let (mut base, mut target, mut merge_base) = (None::<String>, None::<String>, false);
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let next = |i: &mut usize| {
            *i += 1;
            args.get(*i).cloned().unwrap_or_default()
        };
        match args[i].as_str() {
            "--fixture" => l.fixture = Some(next(&mut i).into()),
            "--overview" => l.overview = Some(next(&mut i).into()),
            "--session" => l.session = next(&mut i),
            "--goto" => l.goto = Some(next(&mut i)),
            "--comments" => l.comments.push(next(&mut i).into()),
            "--repo" => dirs.push(next(&mut i).into()),
            "--base" => base = Some(next(&mut i)),
            "--target" => target = Some(next(&mut i)),
            "--merge-base" => merge_base = true,
            "--clean" => l.clean = true,
            "-w" | "--ignore-whitespace" => l.ignore_whitespace = true,
            _ => {}
        }
        i += 1;
    }
    if dirs.is_empty() && (base.is_some() || target.is_some()) {
        dirs.push(".".into());
    }
    l.repos = dirs
        .into_iter()
        .map(|dir| {
            let d = RepoLaunch::default();
            RepoLaunch {
                dir,
                base: base.clone().unwrap_or(d.base),
                target: target.clone().unwrap_or(d.target),
                merge_base,
                include_untracked: d.include_untracked,
            }
        })
        .collect();
    l
}

fn start() -> &'static (Launch, Arc<Shared>, Instant) {
    START.get_or_init(|| (launch_from_args(rune::extra_args()), Arc::new(Shared::default()), Instant::now()))
}

fn init() -> App {
    let (launch, shared, at) = start();
    let mut app = App::new(
        launch.clone(),
        shared.clone(),
        Some(rain_comments::SessionFile::dir()),
        Some(Settings::default_path()),
    );
    app.timings.launch = Some(*at);
    app
}

/// A normal CLI launch has already restored its session by the time we enter Rune.
/// Start Git while the OS creates the window. Tooling and scenes keep their own load paths.
struct PendingLoad {
    tx: std::sync::mpsc::Sender<load::Msg>,
    rx: std::sync::mpsc::Receiver<load::Msg>,
    wake: Arc<OnceLock<rune::Waker>>,
}

static PENDING: std::sync::Mutex<Option<PendingLoad>> = std::sync::Mutex::new(None);

pub fn run_live(mut launch: Launch, shared: Arc<Shared>) -> bool {
    launch.smart_sort |= Settings::load(&Settings::default_path()).smart_sort;
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = Arc::new(OnceLock::<rune::Waker>::new());
    let ui = wake.clone();
    load::spawn(
        launch.clone(),
        shared.clone(),
        tx.clone(),
        Arc::new(move || {
            if let Some(w) = ui.get() {
                w();
            }
        }),
    );
    *PENDING.lock().unwrap() = Some(PendingLoad { tx, rx, wake });
    run(launch, shared)
}

fn setup(s: &mut App, waker: rune::Waker) {
    let w = waker.clone();
    s.shared.set_wake(move || w());
    s.file_icons.start(waker.clone());
    if !rune::is_headless() {
        s.avatars.start(waker.clone());
    }
    // A load already under way (the loading scene's) is left to finish.
    if s.phase != Phase::Ready && !s.loading_started() {
        adopt_or_start(s, waker);
    }
}

fn adopt_or_start(s: &mut App, waker: rune::Waker) {
    if let Some(pending) = PENDING.lock().unwrap().take() {
        s.attach_loader(pending.tx, pending.rx, waker.clone());
        let _ = pending.wake.set(waker.clone());
        // A progress or completion message may have arrived before setup.
        waker();
    } else {
        s.start_loading(waker);
    }
}

fn poll(s: &mut App, t: f64, tx: &mut Tx) -> bool {
    s.rest.clock = t as f32;
    s.poll(tx)
}

/// `--theme everforest|gruvbox-hard|gruvbox-medium` from the process arguments: Rune takes
/// `--theme` itself (any value but `light` draws dark), so scenes read Rain's own schemes here.
fn theme_flag() -> Option<Theme> {
    theme_in(std::env::args())
}

fn theme_in(args: impl IntoIterator<Item = String>) -> Option<Theme> {
    let mut args = args.into_iter();
    args.by_ref().find(|a| a == "--theme")?;
    Theme::from_flag(&args.next()?)
}

/// Scenes load on the spot, start from default settings (so `--theme` and the panes don't
/// follow the user's saved ones) and never write the session or settings files.
fn scene_base(s: &mut App) {
    s.autosave = None;
    *s.shared.lock() = rain_core::Session {
        id: "scene".into(),
        ..Default::default()
    };
    s.reset_settings(Settings {
        window: s.settings.window,
        theme: theme_flag().unwrap_or_default(),
        ..Settings::default()
    });
    s.settings_path = None;
    s.load_now();
}

/// The `--session` as saved (brief, notes, threads, place) over its real diff, loaded on the spot
/// so a headless render or script sees it from the first frame; writes nothing.
fn scene_session(s: &mut App) {
    s.autosave = None;
    s.settings_path = None;
    if let Some(t) = theme_flag() {
        s.settings.theme = t;
    }
    s.load_now();
}

/// The first must-review file, else the first file.
fn scene_file(s: &App) -> usize {
    s.keys
        .iter()
        .position(|k| s.tags.get(k) == Some(&rain_core::FileTag::MustReview))
        .unwrap_or(0)
}

/// Two threads from "claude" on the first must-review (else first) file, one with replies.
pub fn seed_threads(s: &mut App) {
    use rain_core::{Anchor, Side};
    let pick = scene_file(s);
    let Some(f) = s.diff.files().get(pick) else { return };
    let added: Vec<u32> = f
        .lines
        .iter()
        .filter(|l| l.new != 0 && l.kind == rain_core::LineKind::Added)
        .map(|l| l.new)
        .collect();
    let Some(&first) = added.first() else { return };
    let path = f.path.clone();
    let repo = s.repo_tag(pick).to_owned();
    let third = added.get(2).copied().unwrap_or(first);
    s.mutate(|ss| {
        let a = rain_comments::ops::add_thread(
            ss,
            &repo,
            &path,
            Anchor::Line {
                side: Side::New,
                line: first,
            },
            "F1 issue (blocking): The amount is not validated before it is stored. Reject zero and negative vouchers.",
            Some("claude"),
            None,
        );
        rain_comments::ops::reply(ss, &a, "Good catch, adding a guard.", None);
        rain_comments::ops::reply(ss, &a, "Also cap it at the account total?", Some("claude"));
        rain_comments::ops::add_thread(
            ss,
            &repo,
            &path,
            Anchor::Range {
                side: Side::New,
                start: first,
                end: third,
            },
            "F2 question: Should this run inside the account's unit of work?",
            Some("claude"),
            None,
        );
    });
    if let Some(t) = s.mirror.threads.first() {
        s.expanded.insert(t.id.clone());
    }
}

/// A story note, a file note and a line note from "claude" on the scene file, added the way
/// `POST /api/notes` adds them.
pub fn seed_notes(s: &mut App) {
    use rain_core::{Anchor, Note, NoteKind, Side};
    let pick = scene_file(s);
    let Some(f) = s.diff.files().get(pick) else { return };
    let last_added = f
        .lines
        .iter()
        .rev()
        .find(|l| l.new != 0 && l.kind == rain_core::LineKind::Added)
        .map(|l| l.new);
    let (repo, path) = (s.repo_tag(pick).to_owned(), f.path.clone());
    let note = |kind, anchor, title: Option<&str>, body: &str| Note {
        id: String::new(),
        kind,
        repo: if kind == NoteKind::Story { String::new() } else { repo.clone() },
        file_path: if kind == NoteKind::Story { String::new() } else { path.clone() },
        anchor,
        title: title.map(str::to_owned),
        body: body.into(),
        author: Some("claude".into()),
        created_at: String::new(),
        updated_at: String::new(),
        ..Note::default()
    };
    let mut notes = vec![
        note(
            NoteKind::Story,
            None,
            Some("What this change does"),
            "Adds **vouchers** to accounts end to end.\n\n- The service validates and stores a voucher.\n- The API exposes it; the client form posts it.\n- Formatting-only files can be skimmed.",
        ),
        note(
            NoteKind::File,
            None,
            None,
            "The core of the change: validation lives here, so read it first. Persistence goes through the account's unit of work.",
        ),
    ];
    if let Some(n) = last_added {
        notes.push(note(
            NoteKind::Line,
            Some(Anchor::Line { side: Side::New, line: n }),
            None,
            "Amounts are kept in cents from here on.",
        ));
    }
    s.mutate(|ss| rain_comments::add_notes(ss, notes, "", false));
    s.status.clear();
}

/// Opens the find bar on `query` without taking the keyboard, so its hits mark the ruler.
fn scene_find(s: &mut App, query: &str) {
    s.open_find();
    s.find.edit.focused = false;
    s.find.edit.text = query.into();
    s.run_find();
}

/// Narrows to the first repo with a must-review file (else the first repo) and must-review.
fn scene_filter(s: &mut App) {
    let pick = scene_file(s);
    let mut f = rain_tree::TreeFilter::default();
    if s.repos.len() > 1
        && let Some(file) = s.diff.files().get(pick)
    {
        f.repos.insert(file.repo);
    }
    if s.tags.values().any(|t| *t == rain_core::FileTag::MustReview) {
        f.tags.insert(rain_core::FileTag::MustReview);
    }
    s.apply_filter(&f);
}

/// Opens the scene file whole, reading both blobs on this thread (needs `--repo`).
fn scene_whole(s: &mut App) {
    let g = (0..s.keys.len())
        .find(|&g| s.diff.files()[g].status == rain_core::FileStatus::Modified && s.diff.files()[g].lines.len() < 400)
        .unwrap_or(0);
    s.diff.set_whole(g, true);
    s.fetch_texts(g);
    s.goto_later(s.keys.get(g).cloned().unwrap_or_default());
}

/// The reader as the redesign's spec draws it: two threads and the notes on the first
/// must-review file, its question folded into the gutter, the next file viewed.
fn scene_reader(s: &mut App) {
    scene_base(s);
    seed_threads(s);
    seed_notes(s);
    if let Some(q) = s.mirror.threads.get(1).map(|t| t.id.clone()) {
        s.folded.insert(q);
    }
    let g = scene_file(s);
    if g + 1 < s.keys.len() {
        s.set_viewed(g + 1, true);
    }
    if let Some(k) = s.keys.get(g).cloned() {
        s.goto_later(k);
    }
    s.status.clear();
}

/// The Diagram playground on style `n` (1 to 4), playing from the start: `--at T` snaps the
/// timeline `T` seconds in.
fn scene_playground(s: &mut App, n: usize) {
    scene_base(s);
    s.open_playground();
    s.pick_style(n - 1);
    s.playground.lab.play();
}

fn spec() -> AppSpec<App> {
    let (fonts, families) = fonts();
    let size = Settings::load(&Settings::default_path()).window;
    AppSpec {
        scenes: &[
            ("files", |s| {
                scene_base(s);
                seed_threads(s);
            }),
            ("reader", scene_reader),
            ("one-at-a-time", |s| {
                scene_reader(s);
                s.toggle_reader_mode(&mut rune::Tx::default());
                s.show_pick(app::board::Pick::Landing);
            }),
            ("reader-comfortable", |s| {
                scene_reader(s);
                s.set_density(Density::Comfortable);
            }),
            ("split", |s| {
                scene_base(s);
                s.settings.layout = ViewLayout::Split;
                s.apply_split();
            }),
            ("zoomed", |s| {
                scene_base(s);
                seed_threads(s);
                seed_notes(s);
                s.toggle_zoom();
                let g = scene_file(s);
                if let Some(k) = s.keys.get(g).cloned() {
                    s.goto_later(k);
                }
            }),
            ("composer", |s| {
                scene_base(s);
                s.composer_scene("composer");
            }),
            ("composer-question", |s| {
                scene_base(s);
                s.composer_scene("composer-question");
            }),
            ("thread-states", |s| {
                scene_base(s);
                s.composer_scene("thread-states");
            }),
            ("orphan", |s| {
                scene_base(s);
                s.composer_scene("orphan");
            }),
            ("palette", |s| {
                scene_base(s);
                s.open_palette();
            }),
            ("loading", |s| {
                scene_base(s);
                s.hold_loading("Running git diff in 3 repos");
            }),
            ("break", |s| {
                scene_reader(s);
                let since = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(14));
                if let Some(at) = since {
                    s.rest.weather = app::rest::Weather::Flood(at);
                }
            }),
            ("ruler", |s| {
                scene_base(s);
                seed_threads(s);
                seed_notes(s);
                scene_find(s, "voucher");
                let g = scene_file(s);
                if let Some(k) = s.keys.get(g).cloned() {
                    s.goto_later(k);
                }
            }),
            ("filter", |s| {
                scene_base(s);
                seed_notes(s);
                scene_filter(s);
            }),
            ("wholefile", |s| {
                scene_base(s);
                scene_whole(s);
            }),
            ("notes", |s| {
                scene_base(s);
                seed_notes(s);
                let g = scene_file(s);
                if let Some(k) = s.keys.get(g).cloned() {
                    s.goto_later(k);
                }
            }),
            ("finish", |s| {
                scene_base(s);
                seed_threads(s);
                s.set_viewed(0, true);
                s.open_finish();
            }),
            ("since-round", |s| {
                scene_base(s);
                for g in 0..s.keys.len().min(3) {
                    s.set_viewed(g, true);
                }
                s.open_finish();
                s.set_verdict(rain_core::Verdict::RequestChanges);
                s.record_round();
                s.build_lens(1);
            }),
            ("reload-banner", |s| {
                scene_base(s);
                seed_threads(s);
                let g = scene_file(s);
                s.reloader.changed.insert(g, vec![0]);
                s.reloader.banner = Some(app::Stale::Commits {
                    repo: String::new(),
                    branch: "feature/vouchers".into(),
                    commits: Some(3),
                    sha: "d4e5f6a7b8c9".into(),
                });
                let counts = app::ReloadCounts {
                    moved: 3,
                    addressed: 1,
                    orphaned: 2,
                    changed_files: 1,
                };
                s.reloader.toast = Some((counts.message(), Instant::now()));
                s.reloader.counts = Some(counts);
                if let Some(k) = s.keys.get(g).cloned() {
                    s.goto_later(k);
                }
            }),
            ("conversation", |s| {
                scene_base(s);
                seed_threads(s);
                s.seed_conversation();
            }),
            ("question-answering", |s| {
                scene_base(s);
                s.ask_scene(false);
            }),
            ("question-answered", |s| {
                scene_base(s);
                s.ask_scene(true);
            }),
            ("presence", |s| {
                scene_base(s);
                seed_threads(s);
                s.seed_presence();
            }),
            ("overview", |s| {
                scene_base(s);
                s.scene_brief(true);
            }),
            ("map", |s| {
                scene_base(s);
                s.scene_map();
            }),
            ("tour-start", |s| {
                scene_base(s);
                s.scene_tour("tour-start");
            }),
            ("tour-step", |s| {
                scene_base(s);
                s.scene_tour("tour-step");
            }),
            ("tour-end", |s| {
                scene_base(s);
                s.scene_tour("tour-end");
            }),
            ("board", |s| {
                scene_base(s);
                seed_threads(s);
                s.unfold_section(app::board::GENERATED);
            }),
            ("board-single", |s| {
                scene_base(s);
                seed_threads(s);
                s.mutate(|ss| {
                    ss.ui.reader = rain_core::ReaderMode::Single;
                    ss.version += 1;
                });
                s.show_pick(app::board::Pick::Group(rain_triage::Group::Generated));
            }),
            ("picker", |s| {
                scene_base(s);
                s.show_picker("voucher");
            }),
            ("error", |s| {
                s.autosave = None;
                s.settings_path = None;
                s.launch.fixture = None;
                s.launch.repos = vec![RepoLaunch {
                    dir: std::env::temp_dir(),
                    ..RepoLaunch::default()
                }];
                s.load_now();
            }),
            ("overview-empty", |s| {
                scene_base(s);
                s.set_reader_tab(app::ReaderTab::Overview);
            }),
            ("peek", |s| {
                scene_base(s);
                s.scene_brief(false);
                if let Some(t) = s.sample_peek_target() {
                    s.open_peek(t, true);
                }
            }),
            ("selection-toolbar", |s| {
                scene_base(s);
                s.selection_scene(None);
            }),
            ("selection-composer", |s| {
                scene_base(s);
                s.selection_scene(Some(app::composer::Later::Compose(rain_comments::ComposerMode::Comment)));
            }),
            ("context-menu", |s| {
                scene_base(s);
                s.selection_scene(Some(app::composer::Later::Menu));
            }),
            ("tree", |s| {
                scene_reader(s);
                s.board.folders = true;
            }),
            ("smart-sort", |s| {
                scene_reader(s);
                s.toggle_smart_sort();
            }),
            ("more-menu", |s| {
                scene_reader(s);
                s.menus.more = true;
            }),
            ("playground-1", |s| scene_playground(s, 1)),
            ("playground-2", |s| scene_playground(s, 2)),
            ("playground-3", |s| scene_playground(s, 3)),
            ("playground-4", |s| scene_playground(s, 4)),
            ("playground-4-query", |s| {
                scene_playground(s, 4);
                s.playground.lab.act(rain_lab::Act::Pick(Some("q".into())));
            }),
            ("session", scene_session),
            // The `--session` (or `--overview`) with the Map open on its first tab.
            ("session-map", |s| {
                scene_session(s);
                s.toggle_map();
            }),
        ],
        fonts,
        families,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(keys::on_key),
        min_size: Some((900.0, 560.0)),
        ..AppSpec::new("Rain", size, init, view::view)
    }
}

/// Starts making the GPU device and renderer on a thread, for the window [`run`] opens to take
/// instead of making them on the UI thread. Call it first, before the session loads.
pub fn warm_gpu() {
    #[cfg(target_os = "macos")]
    rune::prewarm_gpu();
    #[cfg(not(target_os = "macos"))]
    rune::warm_gpu(Default::default());
}

/// Opens the window and runs until it closes. Rune's own flags (`--snap`, `--scene`,
/// `--scale`, `--tree`, ...) come from the process arguments; when `launch` is the default,
/// Rain's flags are read from the arguments Rune left (see [`launch_from_args`]). True when the
/// window closed on a close request rather than the event loop ending some other way.
pub fn run(launch: Launch, shared: Arc<Shared>) -> bool {
    let launch = if launch == Launch::default() {
        launch_from_args(rune::extra_args())
    } else {
        launch
    };
    let _ = START.set((launch, shared, Instant::now()));
    icon::dock();
    let on_focus = |s: &mut App, focused: bool, _: &mut Tx| {
        s.window_focus(focused);
        if !focused {
            s.design.alt = false;
        }
    };
    let mut app = design::watch(rune::App::new(spec()))
        .chrome(CHROME)
        .on_close(on_close)
        .on_focus(on_focus)
        .on_window(|w| {
            icon::apply(w);
            icon::dock();
            title_bar::remember(w);
        });
    peek_window::register(&mut app);
    let main = app.handle();
    note_window::register(&mut app, main);
    app.run();
    CLOSE_REQUESTED.load(Ordering::SeqCst)
}

/// macOS: the content runs under a transparent title bar, the traffic lights centred in the top
/// bar (14 pt buttons in its 44 pt band), and only `.window_drag()` regions move the window so the
/// bar's buttons stay clickable. The top bar starts past the lights with `Cx::titlebar_inset`.
/// Windows and Linux keep the system title bar.
const CHROME: rune::Chrome = rune::Chrome {
    full_size_content: true,
    traffic_lights: Some((16.0, (theme::space::TOP_BAR - rune::Chrome::TRAFFIC_LIGHT) / 2.0)),
    drag_regions: true,
};

static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);

/// The close button, Alt+F4, or a `WM_CLOSE` from another process.
pub(crate) fn on_close(s: &mut App, _: &mut Tx) {
    s.flush_place();
    s.ask_shutdown();
    s.finish_tour_saves();
    CLOSE_REQUESTED.store(true, Ordering::SeqCst);
}
