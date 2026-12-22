//! Window state and command handlers. Feature modules extend [App] with their own transitions.

pub(crate) mod ask;
pub(crate) mod avatars;
pub(crate) mod board;
mod brief;
mod chapters;
mod comments;
pub(crate) mod composer;
pub(crate) mod conversation;
mod diagram;
mod editor;
pub(crate) mod edits;
mod filter;
mod find;
mod folds;
pub(crate) mod layout;
mod nav;
mod notes;
pub(crate) mod overview;
pub(crate) mod picker;
mod place;
pub(crate) mod playground;
mod reload;
mod remote;
pub(crate) mod rest;
mod retention;
mod review;
mod ruler;
mod session;
pub(crate) mod shortcuts;
mod tour;
mod verify;
pub(crate) mod vim;
mod wholefile;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use rain_comments::{Autosave, ComposerMode};
use rain_core::command::Command;
use rain_core::{Anchor, Disposition, FileTag, Launch, RepoInfo, Session, Shared};
use rain_diagram::Layout;
use rain_diffview::{DiffMode, DiffState};
use rain_git::Resolved;
use rain_overview::{Chapters, Loaded};
use rain_tree::TreeState;
use rune::{TextEdit, Tx};
use rune_kit::PaneState;

use crate::load::{self, Data, Msg};
use crate::settings::{Density, Settings, Theme, ViewLayout};
use crate::theme::Scheme;

pub use ask::AskState;
pub use board::BoardState;
pub use brief::{ArtifactDraft, BriefState, OverviewDepth};
#[cfg(test)]
pub use brief::{BRIEF_NUDGE_AFTER, NO_AGENT_FOR_BRIEF};
pub use chapters::Subset;
pub use composer::ComposerUi;
pub use conversation::ConversationState;
pub use diagram::{DiagramPage, MapTab};
pub use editor::Launcher;
pub use filter::FilterState;
pub use find::Find;
pub use layout::{LayoutSnapshot, LayoutState, Menus, MoreSub, Overlay};
pub use overview::{PeekContent, PeekTarget, ReaderTab};
pub use picker::PickerState;
pub use playground::PlaygroundState;
pub use reload::{ReloadCounts, ReloadState, Stale};
pub use review::{LineMaps, ReviewState, VERDICTS, verdict_label};
pub use ruler::RulerState;
pub(crate) use session::comment_counts;
pub use shortcuts::ShortcutsState;
pub use tour::{FoundBy, TourStage, TourState};
pub use verify::VerifyCard;

/// Thread authors whose messages don't count as "someone else's": the user writes without one.
pub(crate) const ME: &str = "";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Loading(String),
    Error(String),
    Ready,
}

/// An open comment box: on which file and lines, and whether it edits a message.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerState {
    /// Index into the full file list.
    pub file: usize,
    pub anchor: Anchor,
    pub preview: String,
    /// `(thread, message)` when editing an existing message.
    pub edit_of: Option<(String, String)>,
}

#[derive(Default)]
pub struct PaletteState {
    pub open: bool,
    pub edit: TextEdit,
    pub sel: usize,
    pub cache: std::cell::RefCell<crate::palette::Cache>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    pub launch: Option<Instant>,
    /// Launch → loader done, data → first frame drawn with it, launch → that frame.
    pub load_ms: f64,
    pub data_to_frame_ms: f64,
    pub launch_to_frame_ms: f64,
    pub installed: Option<Instant>,
}

pub struct App {
    pub(crate) design: crate::design::Design,
    pub launch: Launch,
    pub shared: Arc<Shared>,
    pub session_path: Option<PathBuf>,
    pub settings_path: Option<PathBuf>,
    pub settings: Settings,
    /// The settings as this window last loaded or saved them: what a save diffs against.
    settings_saved: Settings,
    pub autosave: Option<Autosave>,
    pub phase: Phase,
    pub repos: Vec<RepoInfo>,
    pub resolved: Vec<Option<Resolved>>,
    pub diff: DiffState,
    /// Blocks that moved within the diff, by full-list file index.
    pub moves: Arc<rain_core::moves::Moves>,
    pub keys: Vec<String>,
    pub hashes: Vec<String>,
    by_key: BTreeMap<String, usize>,
    pub tree: TreeState,
    pub overview: Option<Loaded>,
    pub overview_issues: Vec<String>,
    pub tags: BTreeMap<String, FileTag>,
    /// The overview's `why` per file key.
    pub why: BTreeMap<String, String>,
    /// Threads not on a hunk line, by file: their code changed, or their lines are outside the
    /// diff. The strip shows them less those whose opened context shows ([`App::strip_threads`]).
    pub unplaced: BTreeMap<usize, Vec<String>>,
    pub chapters: Chapters,
    /// The session as last seen, and its version.
    pub mirror: Session,
    /// Per file, whether the mirror has it viewed at its current hash (see [`App::is_viewed`]).
    viewed_files: Vec<bool>,
    pub seen_version: u64,
    pub seen_overview_version: u64,
    pub chapter: usize,
    pub filter: FilterState,
    /// The session version the filter subset was last checked against.
    filter_version: u64,
    pub composer: Option<ComposerState>,
    pub composer_edit: TextEdit,
    pub reply_to: Option<String>,
    pub reply_edit: TextEdit,
    /// Unsent reply text per thread, back when that thread's reply opens again; not saved.
    pub reply_drafts: BTreeMap<String, String>,
    pub expanded: BTreeSet<String>,
    /// Threads and notes (`note:<id>`) folded into the gutter; kept across reloads, not saved.
    pub folded: BTreeSet<String>,
    /// The note open in the Intent window.
    pub popped_note: Option<String>,
    /// Active time toward the break reminder, and its rain.
    pub rest: rest::Rest,
    pub focused_thread: Option<String>,
    pub palette: PaletteState,
    pub find: Find,
    pub diagram: DiagramPage,
    diagram_layouts: Vec<std::cell::OnceCell<Option<Layout>>>,
    /// The list pane; closed it draws as a rail.
    pub sidebar: PaneState,
    pub layout: LayoutState,
    pub menus: Menus,
    pub board: BoardState,
    pub picker: PickerState,
    pub conversation: ConversationState,
    pub brief: BriefState,
    pub tour: TourState,
    pub ask: AskState,
    pub review: ReviewState,
    pub composer_ui: ComposerUi,
    pub reloader: ReloadState,
    pub ruler: RulerState,
    pub verify_card: VerifyCard,
    pub shortcuts: ShortcutsState,
    pub playground: PlaygroundState,
    /// Bumped whenever the active keymap is replaced, so cached hints rebuild.
    pub keymap_gen: u64,
    pub(crate) key_wait: crate::keys::KeyWait,
    pub diff_width: f32,
    pub window_width: f32,
    pub window_height: f32,
    /// A window size laid out since the last save.
    window_size: Option<(f32, f32)>,
    pub status: String,
    pub warm: bool,
    /// The code palette the highlighter was made for, and the scheme the view last drew.
    hl_palette: Option<rain_syntax::Palette>,
    pub seen_scheme: Cell<Scheme>,
    pub file_icons: rain_tree::FileIcons,
    pub avatars: avatars::Avatars,
    pending_goto: Option<String>,
    rx: Option<Receiver<Msg>>,
    loader_tx: Option<Sender<Msg>>,
    whole: wholefile::WholeFiles,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    pub timings: Timings,
    pub launcher: Launcher,
}

impl App {
    pub fn new(launch: Launch, shared: Arc<Shared>, session_dir: Option<PathBuf>, settings_path: Option<PathBuf>) -> App {
        let headless = rune::is_headless();
        let (settings, settings_path, settings_error) = match settings_path.as_deref().map(Settings::try_load) {
            Some(Ok(s)) => (s, settings_path, None),
            // A broken hand edit is reported and left alone rather than replaced by the defaults.
            Some(Err(e)) => (Settings::default(), None, Some(format!("settings ignored: {e}"))),
            None => (Settings::default(), None, None),
        };
        // Scenes run after construction: suppress even the initial migration and autosave.
        let settings_path = settings_path.filter(|_| !headless);
        if let Some(e) = &settings_error {
            eprintln!("Rain: {e}");
        }
        let id = load::session_id(&launch);
        let session_path = session_dir.map(|d| rain_comments::SessionFile::path_in(&d, &id));
        let mut session_error = None;
        let mut session_notice = launch.session_notice.clone();
        if let Some(path) = &session_path {
            let mut s = shared.lock();
            if s.id.is_empty() && s.threads.is_empty() && s.viewed.is_empty() {
                let loaded = if launch.clean {
                    Session::default()
                } else {
                    match load_session(path, !headless && !launch.read_only) {
                        Ok((loaded, notice)) => {
                            session_notice = notice.or(session_notice);
                            loaded
                        }
                        Err(e) => {
                            eprintln!("Rain: {e}");
                            session_error = Some(e);
                            Session::default()
                        }
                    }
                };
                let version = s.version.max(loaded.version);
                let comments_version = s.comments_version.max(loaded.comments_version);
                *s = loaded;
                s.version = version;
                s.comments_version = comments_version;
            }
            if s.id.is_empty() {
                s.id = id.clone();
            }
        }
        let autosave = session_path
            .clone()
            .filter(|_| !headless && !launch.read_only && session_error.is_none())
            .map(|p| rain_comments::autosave(shared.clone(), p, std::time::Duration::from_millis(400)));
        let status = if launch.read_only {
            let why = launch.read_only_reason.as_deref();
            format!(
                "{}: changes here won't be saved",
                why.unwrap_or("Another Rain window has this session open")
            )
        } else {
            session_error.or(session_notice).or(settings_error).unwrap_or_default()
        };
        let goto = launch.goto.clone();
        let (keymap, ignored) = settings.keymap.build();
        rain_core::keymap::set_active(keymap);
        let status = match ignored.first() {
            Some(_) if status.is_empty() => shortcuts::ignored_message(&ignored),
            _ => status,
        };
        if settings.migrated
            && let Some(p) = &settings_path
        {
            let _ = settings.save(p);
        }
        App {
            sidebar: layout::list_pane(settings.sidebar_width, settings.list_open),
            layout: LayoutState::default(),
            menus: Menus::default(),
            board: BoardState::default(),
            picker: PickerState::default(),
            conversation: ConversationState::default(),
            brief: BriefState::default(),
            tour: TourState::default(),
            ask: AskState::default(),
            review: ReviewState::default(),
            composer_ui: ComposerUi::default(),
            reloader: ReloadState::default(),
            ruler: RulerState::default(),
            verify_card: VerifyCard::default(),
            shortcuts: ShortcutsState::default(),
            playground: PlaygroundState::default(),
            keymap_gen: 0,
            design: crate::design::Design::default(),
            key_wait: crate::keys::KeyWait::default(),
            launch: Launch {
                smart_sort: launch.smart_sort || settings.smart_sort,
                ..launch
            },
            shared,
            session_path,
            settings_path,
            settings_saved: settings.clone(),
            settings,
            autosave,
            phase: Phase::Loading("Starting".into()),
            repos: Vec::new(),
            resolved: Vec::new(),
            diff: DiffState::default(),
            keys: Vec::new(),
            moves: Arc::default(),
            hashes: Vec::new(),
            by_key: BTreeMap::new(),
            tree: TreeState::build(&[] as &[rain_core::FileDiff], &[], &BTreeMap::new(), |_| false, &BTreeMap::new()),
            overview: None,
            overview_issues: Vec::new(),
            tags: BTreeMap::new(),
            why: BTreeMap::new(),
            unplaced: BTreeMap::new(),
            chapters: Chapters::default(),
            mirror: Session::default(),
            viewed_files: Vec::new(),
            seen_version: u64::MAX,
            seen_overview_version: 0,
            chapter: 0,
            filter: FilterState::default(),
            filter_version: u64::MAX,
            composer: None,
            composer_edit: TextEdit::default(),
            reply_to: None,
            reply_edit: TextEdit::default(),
            reply_drafts: BTreeMap::new(),
            expanded: BTreeSet::new(),
            folded: BTreeSet::new(),
            popped_note: None,
            rest: rest::Rest::default(),
            focused_thread: None,
            palette: PaletteState::default(),
            find: Find::default(),
            diagram: DiagramPage::default(),
            diagram_layouts: Vec::new(),
            diff_width: f32::MAX,
            window_width: 0.0,
            window_height: 0.0,
            window_size: None,
            status,
            warm: false,
            hl_palette: None,
            seen_scheme: Cell::new(Scheme::Dark),
            file_icons: rain_tree::FileIcons::default(),
            avatars: avatars::Avatars::default(),
            pending_goto: goto,
            rx: None,
            loader_tx: None,
            whole: Default::default(),
            wake: None,
            timings: Timings::default(),
            launcher: Box::new(|argv: &[String]| editor::spawn_detached(argv)),
        }
    }

    /// Starts the loader thread; results arrive through [`App::poll`].
    pub fn start_loading(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let (tx, rx) = channel();
        load::spawn(self.launch.clone(), self.shared.clone(), tx.clone(), wake.clone());
        self.attach_loader(tx, rx, wake);
    }

    pub(crate) fn attach_loader(&mut self, tx: Sender<Msg>, rx: Receiver<Msg>, wake: rune::Waker) {
        self.reloader.loading = true;
        self.rx = Some(rx);
        self.loader_tx = Some(tx);
        self.wake = Some(wake);
        self.phase = Phase::Loading("Starting".into());
    }

    /// A load is under way (or held), so setup starts none.
    pub fn loading_started(&self) -> bool {
        self.rx.is_some()
    }

    /// Shows the loader with `msg` over a load that never answers (the loading scene).
    pub fn hold_loading(&mut self, msg: &str) {
        self.rx = Some(channel().1);
        self.phase = Phase::Loading(msg.into());
    }

    /// Loads on this thread (scenes, tests).
    pub fn load_now(&mut self) {
        match load::load(&self.launch, &self.shared, &|_| {}) {
            Ok(d) => self.install(d),
            Err(e) => self.load_failed(e),
        }
        rain_syntax::warm();
        self.warm = true;
        self.hl_palette = None;
    }

    /// A first load that fails shows the error screen; a reload keeps the reader and says why.
    fn load_failed(&mut self, e: String) {
        if self.phase != Phase::Ready {
            self.phase = Phase::Error(e);
            return;
        }
        let msg = format!("Reload failed: {}", e.lines().next().unwrap_or_default());
        self.reloader.counts = None;
        self.reloader.toast = Some((msg.clone(), Instant::now()));
        self.status = msg;
    }

    /// Refresh the diff. Requests received during a load trigger one more load when it finishes.
    pub fn reload(&mut self) {
        if self.reloader.loading {
            self.reloader.requested = true;
            return;
        }
        match self.wake.clone() {
            Some(w) if self.phase == Phase::Ready => self.reload_in_place(w),
            Some(w) => self.start_loading(w),
            None => self.load_now(),
        }
    }

    /// Replace the reader and publish its matching session data, excerpts and Brief checks together.
    pub fn install(&mut self, d: Data) {
        let before = self.before_install();
        let keep = self.current_key();
        // Its file index points into the old diff: keep the text as Esc does, before the swap.
        if self.composer.is_some() {
            self.cancel_composer();
        }
        // Posted selections refer to the previous diff's file order.
        if let Some(posted) = self.composer_ui.posted.take()
            && self.focused_thread.as_ref() == Some(&posted.id)
        {
            self.focused_thread = None;
        }
        self.composer_ui.sel.copy_only = None;
        self.repos = d.repos;
        self.resolved = d.resolved;
        self.reloader.edit_marks = d.edit_marks;
        self.reloader.hunk_hashes = d.hunk_hashes;
        self.keys = d.keys;
        self.hashes = d.hashes;
        self.by_key = self.keys.iter().enumerate().map(|(i, k)| (k.clone(), i)).collect();
        self.tags = d.tags;
        self.overview = d.overview;
        self.overview_issues = d.overview_issues;
        self.timings.load_ms = d.timings.total_ms;
        let mut diff = DiffState::with_folds(d.files, folds::large);
        self.moves = Arc::new(d.moves);
        diff.set_moves(self.moves.clone(), (0..self.keys.len() as u32).collect());
        diff.set_repo_ids(self.repos.iter().map(|r| r.id.clone()).collect());
        self.diff = diff;
        self.whole.clear();
        let excerpts = self.excerpt_source();
        let check = self.prepare_brief_check(&d.triage);
        self.filter.subset = None;
        {
            let mut s = self.shared.lock();
            self.shared.set_excerpt_source(excerpts);
            d.publication.publish(&self.shared, &mut s, self.overview.as_ref(), &self.repos);
            self.shared.set_brief_check(check(&s.repos));
            self.mirror = s.clone();
        }
        self.shared.notify_waiters();
        self.seen_version = self.mirror.version;
        self.seen_overview_version = self.mirror.overview_version;
        self.recompute_viewed();
        self.drop_hidden_reply();
        self.rebuild_overview_views();
        self.settle_reader_tab();
        let viewed = |k: &str| self.by_key.get(k).is_some_and(|&i| self.is_viewed(i));
        let counts = comment_counts(&self.mirror, self);
        self.tree = TreeState::build(self.diff.files(), &self.repos, &self.tags, viewed, &counts);
        self.install_triage(d.triage);
        if self.mirror.overview.is_some() && self.overview.as_ref().map(|l| &l.document) != self.mirror.overview.as_ref() {
            self.reload_overview_from_session();
        }
        self.phase = Phase::Ready;
        self.enter_chapter(self.chapter);
        self.apply_split();
        self.rebuild_annotations();
        self.hl_palette = None;
        if self.pending_goto.is_none() {
            self.pending_goto = keep.clone();
            self.brief.restore_tab = keep.is_some();
        }
        self.after_install(before, keep);
        self.timings.installed = Some(Instant::now());
    }

    /// Lets `POST /api/comment-imports` snapshot a thread's code against this diff at post time.
    fn excerpt_source(&self) -> rain_core::session::ExcerptSource {
        let files = self.diff.files().to_vec();
        let ids: Vec<String> = self.repos.iter().map(|r| r.id.clone()).collect();
        Box::new(move |repo, path, anchor| {
            let f = files
                .iter()
                .find(|f| f.path == path && (repo.is_empty() || ids.get(f.repo as usize).is_some_and(|id| id == repo)))?;
            rain_comments::ops::snapshot_at(f, anchor, path).map(|mut s| {
                s.language = rain_diffview::language(path).map(str::to_owned);
                s
            })
        })
    }

    /// Rebuilds reading order metadata and resets cached graph layouts after an overview update.
    pub(crate) fn rebuild_overview_views(&mut self) {
        self.why.clear();
        self.diagram_layouts.clear();
        if let Some(l) = &self.overview {
            for o in &l.document.reading_order {
                for e in &o.review {
                    self.why.insert(rain_core::paths::join(&o.repo, &e.path), e.why.clone());
                }
            }
            self.chapters = rain_overview::chapters(&l.document, &self.keys, &self.tags);
            self.diagram_layouts.resize_with(l.targets.len(), Default::default);
            if let Some(d) = rain_overview::default_target(&l.document.graph, &l.targets)
                && let Some(i) = l.targets.iter().position(|t| t == d)
            {
                self.diagram.target = i;
            }
        } else {
            self.chapters = Chapters::default();
        }
        self.diagram.primary = self.diagram.target.min(self.diagram_layouts.len().saturating_sub(1));
        self.diagram.target = if self.has_graph_target(self.diagram.primary) {
            self.diagram.primary
        } else {
            (0..self.diagram_layouts.len()).find(|&i| self.has_graph_target(i)).unwrap_or(0)
        };
        self.rebuild_map_lab();
    }

    /// Frame start: loader messages, session changes from other threads, the highlighter's
    /// theme, a pending jump, requests from the server. True when anything changed.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.avatars.poll();
        // Taken before the loader messages, so an install is timed through the frame that drew it.
        if let Some(at) = self.timings.installed.take() {
            self.timings.data_to_frame_ms = at.elapsed().as_secs_f64() * 1000.0;
            if let Some(l) = self.timings.launch {
                self.timings.launch_to_frame_ms = l.elapsed().as_secs_f64() * 1000.0;
            }
            if std::env::var_os("RAIN_TIMINGS").is_some() {
                let unix_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis());
                eprintln!(
                    "Rain timings: files {} rows {} load {:.0} ms, data->frame {:.0} ms, run->frame {:.0} ms, unix_ms {unix_ms}",
                    self.keys.len(),
                    self.diff.row_count(),
                    self.timings.load_ms,
                    self.timings.data_to_frame_ms,
                    self.timings.launch_to_frame_ms
                );
            }
        }
        if let Some(rx) = &self.rx {
            const MESSAGES_PER_FRAME: usize = 32;
            let msgs: Vec<Msg> = rx.try_iter().take(MESSAGES_PER_FRAME).collect();
            if msgs.len() == MESSAGES_PER_FRAME
                && let Some(wake) = &self.wake
            {
                wake();
            }
            for m in msgs {
                changed = true;
                match m {
                    Msg::Progress(p) if self.phase != Phase::Ready => self.phase = Phase::Loading(p),
                    Msg::Progress(p) => self.status = p,
                    Msg::Done(r) => {
                        self.reloader.loading = false;
                        match *r {
                            Ok(d) => {
                                self.install(d);
                                // The diff lands at once: fading its rows in costs 25-50 ms a frame.
                                tx.instant();
                            }
                            Err(e) => self.load_failed(e),
                        }
                    }
                    Msg::Warm => {
                        self.warm = true;
                        self.hl_palette = None;
                    }
                    Msg::Lens {
                        round,
                        installs,
                        announce,
                        maps,
                    } => self.lens_answered(round, installs, announce, maps, tx),
                }
            }
        }
        if !self.reloader.loading && std::mem::take(&mut self.reloader.requested) {
            self.reload();
        }
        if self.phase == Phase::Ready {
            changed |= self.sync_session();
            changed |= self.poll_texts(tx);
            if self.filter.subset.is_some() && !self.tree.filter.is_empty() && self.filter_version != self.seen_version {
                // Retags and comment counts refilter the tree without telling the subset.
                self.filter_version = self.seen_version;
                self.apply_filter(&self.tree.filter.clone());
            }
            let palette = self.seen_scheme.get().syntax();
            if self.warm && self.hl_palette != Some(palette) {
                self.hl_palette = Some(palette);
                let wake = self.wake.clone();
                self.diff.set_lexer(crate::theme::lexer(palette), wake.clone());
                for v in self.subsets_mut() {
                    v.diff.set_lexer(crate::theme::lexer(palette), wake.clone());
                }
                changed = true;
            }
            changed |= self.diff.poll_colours();
            for v in self.subsets_mut() {
                changed |= v.diff.poll_colours();
            }
            if let Some(g) = self.pending_goto.take() {
                let tab = std::mem::take(&mut self.brief.restore_tab).then(|| self.brief.tab.replace(ReaderTab::Changes));
                self.keep_map(|s| match g.strip_prefix("thread:") {
                    Some(id) => s.goto_thread(id, tx),
                    None => s.goto_spec(&g, tx),
                });
                if let Some(t) = tab {
                    self.brief.tab = t;
                }
                changed = true;
            }
            if !self.layout.is_open(Overlay::Map)
                && let Some(y) = self.brief.map_return_scroll.take()
                && self.reader_tab() == ReaderTab::Overview
            {
                tx.scroll_to_y("overview", y);
            }
            changed |= self.peek_tick(Instant::now());
            changed |= self.leave_posted_line();
            changed |= self.selection_poll(tx);
            changed |= self.apply_requests(tx);
            changed |= self.rounds_poll(tx);
            changed |= self.ask_poll(tx);
            self.brief_nudge_poll(tx);
        } else {
            for control in self.shared.take_controls() {
                match control {
                    rain_core::UiRequest::Close => tx.close_window(),
                    rain_core::UiRequest::Reload => self.reload(),
                    _ => unreachable!(),
                }
                changed = true;
            }
        }
        changed |= self.held_key_poll(tx);
        changed |= self.rest_poll(tx);
        changed |= self.playground_poll(tx);
        changed |= self.map_lab_poll(tx);
        self.save_pane_state();
        if let Some(notice) = self.autosave.as_ref().and_then(Autosave::take_notice) {
            self.status = notice;
            changed = true;
        }
        changed
    }

    /// Saves the list's width and openness once a drag ends, and the window size; zoom hides the
    /// list without changing the preference.
    fn save_pane_state(&mut self) {
        if self.sidebar.is_resizing() {
            return;
        }
        let mut dirty = false;
        let sw = self.sidebar.width();
        if (sw - self.settings.sidebar_width).abs() > 0.5 {
            self.settings.sidebar_width = sw;
            dirty = true;
        }
        if !self.layout.is_zoomed() && self.sidebar.is_open() != self.settings.list_open {
            self.settings.list_open = self.sidebar.is_open();
            dirty = true;
        }
        if let Some(w) = self.window_size.take()
            && ((w.0 - self.settings.window.0).abs() >= 1.0 || (w.1 - self.settings.window.1).abs() >= 1.0)
        {
            self.settings.window = w;
            dirty = true;
        }
        if dirty {
            self.save_settings();
        }
    }

    /// Replaces the settings and rebuilds the panes from them (scenes start from the defaults).
    pub fn reset_settings(&mut self, settings: Settings) {
        self.sidebar = layout::list_pane(settings.sidebar_width, settings.list_open);
        self.layout = LayoutState::default();
        self.settings = settings;
        self.apply_keymap();
    }

    /// Writes the keys changed since the last save over the file, keeping other windows' changes.
    pub fn save_settings(&mut self) {
        let Some(p) = &self.settings_path else { return };
        match self.settings.save_merged(&self.settings_saved, p) {
            Ok(()) => self.settings_saved = self.settings.clone(),
            Err(e) => self.status = format!("settings not saved: {}: {e}", p.display()),
        }
    }

    /// The subset of files on screen: file-at-a-time's one file, else the filter's, else none
    /// (every file).
    pub fn subset(&self) -> Option<&Subset> {
        self.board.single.as_ref().or(self.filter.subset.as_ref())
    }

    pub fn subset_mut(&mut self) -> Option<&mut Subset> {
        self.board.single.as_mut().or(self.filter.subset.as_mut())
    }

    /// Every subset diff that exists, so settings and texts reach them all.
    pub(crate) fn subsets_mut(&mut self) -> impl Iterator<Item = &mut Subset> {
        self.board.single.as_mut().into_iter().chain(self.filter.subset.as_mut())
    }

    /// The diff on screen: the subset's when there is one, else every file.
    pub fn active(&self) -> &DiffState {
        match self.subset() {
            Some(v) => &v.diff,
            None => &self.diff,
        }
    }

    /// Returns the visible diff, giving a single file priority over the filtered list.
    pub fn active_mut(&mut self) -> &mut DiffState {
        match self.board.single.as_mut().or(self.filter.subset.as_mut()) {
            Some(v) => &mut v.diff,
            None => &mut self.diff,
        }
    }

    /// The full-list index of the active diff's file `local`.
    pub fn global(&self, local: usize) -> usize {
        match self.subset() {
            Some(v) => v.files.get(local).copied().unwrap_or(usize::MAX),
            None => local,
        }
    }

    pub fn local(&self, global: usize) -> Option<usize> {
        match self.subset() {
            Some(v) => v.files.iter().position(|&g| g == global),
            None => (global < self.keys.len()).then_some(global),
        }
    }

    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.by_key.get(key).copied()
    }

    /// The file the reader is on: the cursor's, else the one at the top of the diff.
    pub fn current(&self) -> Option<usize> {
        let a = self.active();
        if a.files().is_empty() {
            return None;
        }
        let local = a.cursor().map_or_else(|| a.visible_file(), |(f, _)| f);
        let g = self.global(local);
        (g < self.keys.len()).then_some(g)
    }

    pub fn current_key(&self) -> Option<String> {
        self.current().map(|i| self.keys[i].clone())
    }

    /// The repo a thread or viewed mark records: empty in a one-repo session, as difit writes it.
    pub fn repo_tag(&self, file: usize) -> &str {
        if self.repos.len() <= 1 {
            return "";
        }
        let r = self.diff.files()[file].repo as usize;
        self.repos.get(r).map_or("", |r| r.id.as_str())
    }

    /// `s`: split ↔ unified (Auto counts as split).
    pub fn toggle_split(&mut self) {
        let next = match self.settings.layout {
            ViewLayout::Unified => ViewLayout::Split,
            ViewLayout::Split | ViewLayout::Auto => ViewLayout::Unified,
        };
        self.set_layout(next);
    }

    pub fn set_layout(&mut self, layout: ViewLayout) {
        self.settings.layout = layout;
        self.apply_split();
        self.status = match self.layout_reason() {
            Some(why) => format!("Split, showing unified: {why}"),
            None => format!("{} view", layout.label()),
        };
        // Last, so a failed save is what the status line says.
        self.save_settings();
    }

    pub fn effective_mode(&self) -> DiffMode {
        self.layout_decision().0
    }

    /// Puts the diff layout and the density's row heights on every diff.
    pub fn apply_split(&mut self) {
        let m = self.effective_mode();
        let metrics = match self.settings.density {
            Density::Compact => rain_diffview::Metrics::COMPACT,
            Density::Comfortable => rain_diffview::Metrics::COMFORTABLE,
        };
        self.diff.set_mode(m);
        self.diff.set_metrics(metrics);
        for v in self.subsets_mut() {
            v.diff.set_mode(m);
            v.diff.set_metrics(metrics);
        }
    }

    pub fn set_diff_width(&mut self, w: f32) {
        if (w - self.diff_width).abs() >= 1.0 {
            self.diff_width = w;
            self.apply_split();
        }
    }

    /// The window was laid out at `size`; its width decides docking, its size is saved.
    pub fn set_window_size(&mut self, size: (f32, f32)) {
        self.verify_card.set_window(size);
        if (size.0 - self.window_width).abs() >= 1.0 {
            self.window_width = size.0;
        }
        if (size.1 - self.window_height).abs() >= 1.0 {
            self.window_height = size.1;
        }
        if (size.0 - self.settings.window.0).abs() >= 1.0 || (size.1 - self.settings.window.1).abs() >= 1.0 {
            self.window_size = Some(size);
        }
    }

    pub fn open_palette(&mut self) {
        self.palette.open = true;
        self.palette.edit = TextEdit::default();
        self.palette.edit.focused = true;
        self.palette.sel = 0;
        // Rebuilt on opening, for whatever changed while it was closed.
        *self.palette.cache.borrow_mut() = crate::palette::Cache::default();
    }

    pub fn close_palette(&mut self) {
        self.palette.open = false;
        self.palette.edit.focused = false;
    }

    pub fn toggle_theme(&mut self) {
        let dark = self.seen_scheme.get().is_dark();
        self.settings.theme = if dark { Theme::Light } else { Theme::Dark };
        self.save_settings();
    }

    pub fn toggle_density(&mut self) {
        self.settings.density = match self.settings.density {
            Density::Compact => Density::Comfortable,
            Density::Comfortable => Density::Compact,
        };
        self.save_settings();
        self.apply_split();
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.settings.theme = theme;
        self.save_settings();
    }

    pub fn set_density(&mut self, density: Density) {
        self.settings.density = density;
        self.save_settings();
        self.apply_split();
    }

    /// Closes the topmost layer `Esc` reaches before the filter: the palette, the top overlay,
    /// the composer, a reply, find, the tour, a focused thread. Zoom is not a layer.
    fn close_layer(&mut self) -> bool {
        if self.close_shortcuts() {
            return true;
        }
        if self.menus.close() {
            return true;
        }
        if self.palette.open {
            self.close_palette();
            return true;
        }
        if self.close_playground() {
            return true;
        }
        if self.close_peek() {
            return true;
        }
        if self.hide_selection_toolbar() {
            return true;
        }
        if self.layout.top() == Some(Overlay::Map) && !self.diagram.lab_on && self.brief.composer.is_none() && self.close_map_pane() {
            return true;
        }
        if self.layout.pop_layer().is_some() {
            return true;
        }
        if self.cancel_artifact() {
            return true;
        }
        if self.composer.is_some() {
            self.cancel_composer();
            return true;
        }
        if self.reply_to.is_some() {
            self.keep_reply_draft();
            return true;
        }
        if self.find.open {
            self.close_find();
            return true;
        }
        self.leave_tour() || self.focused_thread.take().is_some()
    }

    /// Escape: one layer at a time, then the file filter, then the diff takes it.
    pub fn escape(&mut self, tx: &mut Tx) -> bool {
        if self.close_layer() || self.clear_filter() {
            return true;
        }
        // Then a focused Brief section lets go of its ring.
        if self.brief.focus.take().is_some() {
            self.status.clear();
            return true;
        }
        self.active_mut().key(
            &rune::KeyEvent {
                key: rune::Key::Escape,
                mods: rune::Mods::default(),
            },
            tx,
        )
    }

    /// Runs a keymap or palette command in the module that owns it.
    pub fn run(&mut self, cmd: Command, tx: &mut Tx) -> bool {
        match cmd {
            Command::CursorDown => {
                self.active_mut().cursor_down(tx);
            }
            Command::CursorUp => {
                self.active_mut().cursor_up(tx);
            }
            Command::NextHunk => {
                self.active_mut().next_hunk(true, tx);
            }
            Command::PrevHunk => {
                self.active_mut().next_hunk(false, tx);
            }
            Command::NextFile | Command::PrevFile => self.step_item(cmd == Command::NextFile, tx),
            Command::NextSection => self.step_section(true, tx),
            Command::PrevSection => self.step_section(false, tx),
            Command::Back => self.jump_history(true, tx),
            Command::Forward => self.jump_history(false, tx),
            Command::NextWaiting => self.next_waiting(tx),
            Command::OtherSideOfMove => self.other_side_of_move(tx),
            Command::ViewedAndNext => self.viewed_and_next(tx),
            Command::ToggleViewed => self.toggle_viewed_current(tx),
            Command::MarkAllViewed => self.mark_all_viewed(),
            Command::MarkGroupViewed => self.accept_group(tx),
            Command::UndoAccept => self.undo_latest(tx),
            Command::ToggleSplit => self.toggle_split(),
            Command::LayoutAuto => self.set_layout(ViewLayout::Auto),
            Command::ToggleReaderMode => self.toggle_reader_mode(tx),
            Command::ToggleList => self.toggle_list(),
            Command::Zoom => self.toggle_zoom(),
            Command::ToggleWholeFile => self.toggle_whole_file(tx),
            Command::ExpandAllContext => self.expand_all_context(tx),
            Command::CollapseAllContext => self.collapse_all_context(tx),
            Command::CollapseAllFiles => self.collapse_all_files(),
            Command::CollapseViewedFiles => self.collapse_viewed_files(),
            Command::ExpandAllFiles => self.expand_all_files(),
            Command::FilterFiles => self.focus_list_filter(tx),
            Command::ClearFilter => {
                self.clear_filter();
            }
            Command::Picker => self.open_picker(tx),
            Command::Palette => self.open_palette(),
            Command::Find => self.open_find(),
            Command::ToggleFindFuzzy => self.toggle_find_fuzzy(),
            Command::Comment => {
                if !self.artifact_key(ComposerMode::Comment) {
                    self.active_mut().take_visual_selection();
                    self.comment(tx);
                }
            }
            Command::Ask => {
                if !self.artifact_key(ComposerMode::Question) {
                    self.active_mut().take_visual_selection();
                    self.ask_question(tx);
                }
            }
            Command::Reply => self.open_reply(tx),
            Command::Agree => self.dispose(Disposition::Agree),
            Command::Dismiss => self.dispose(Disposition::Dismiss),
            Command::Defer => self.dispose(Disposition::Defer),
            Command::Conversation => self.toggle_conversation(tx),
            Command::Map => self.toggle_map(),
            Command::NextMapView | Command::PrevMapView => self.step_map_view(cmd == Command::NextMapView),
            Command::Brief => self.toggle_reader_tab(),
            Command::GoOverview => self.set_reader_tab(ReaderTab::Overview),
            Command::GoChanges => self.set_reader_tab(ReaderTab::Changes),
            Command::Tour => self.start_tour(tx),
            Command::ToggleVerify => self.toggle_verify_card(),
            Command::FinishReview => self.finish_review(tx),
            Command::KeySheet => self.open_shortcuts(),
            Command::OpenInEditor => self.open_in_editor(),
            Command::CopyLocation => self.copy_location(tx),
            Command::CopyAll => self.copy_all(tx),
            Command::Reload => self.reload_now(tx),
            Command::ToggleTheme => self.toggle_theme(),
            Command::ToggleDensity => self.toggle_density(),
            Command::ToggleSmartSort => self.toggle_smart_sort(),
            Command::DiagramPlayground => self.toggle_playground(),
            Command::Escape => return self.escape(tx),
        }
        true
    }

    /// Whether one of the app's own text fields has the keyboard.
    pub fn typing(&self) -> bool {
        self.composer_edit.focused
            || self.brief.edit.focused
            || self.reply_edit.focused
            || self.find.edit.focused
            || self.palette.edit.focused
            || self.tree.filter_edit.focused
            || self.review.summary.focused
            || self.shortcuts.search.focused
            || self.verify_card.typing()
            || (self.picker.edit.focused && self.layout.is_open(Overlay::Picker))
    }
}

/// The saved session at `path`; a writer may move a corrupt one aside and open the save before
/// it, with a notice saying so. `Err` means the file is still there unread, so nothing may
/// autosave over it.
fn load_session(path: &std::path::Path, recover: bool) -> Result<(Session, Option<String>), String> {
    let mut tries = 0;
    let err = loop {
        match rain_comments::SessionFile::load(path) {
            Ok(s) => return Ok((s, None)),
            // Sharing violations from antivirus or another saver pass.
            Err(e) if tries < 5 && matches!(e.raw_os_error(), Some(5 | 32)) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20 * tries));
            }
            Err(e) => break e,
        }
    };
    if !recover || err.kind() != std::io::ErrorKind::InvalidData {
        return Err(format!("{} could not be read ({err}); changes are not saved", path.display()));
    }
    match rain_comments::SessionFile::set_aside(path) {
        Ok(kept) => {
            eprintln!("Rain: {} is unreadable ({err}); kept as {}", path.display(), kept.display());
            let restored = path.exists();
            let session = rain_comments::SessionFile::load(path).map_err(|e| format!("Could not read restored session: {e}"))?;
            Ok((
                session,
                restored.then(|| rain_comments::SessionFile::backup_notice(path, Some(&kept))),
            ))
        }
        Err(e) => Err(format!(
            "{} is unreadable ({err}) and could not be moved aside ({e}); changes are not saved",
            path.display()
        )),
    }
}
