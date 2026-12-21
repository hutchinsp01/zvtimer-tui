//! Application state and behaviour, independent of how it is drawn.
//!
//! Time is always passed in rather than read from the clock, so everything
//! here can be driven deterministically from tests.

use std::mem;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use chrono::Local;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use kewb::CubieCube;
use kewb::scramble::scramble_from_str;

use crate::algs::{self, Algs};
use crate::cases::{self, CaseId, CaseSet, CaseStats, Memories};
use crate::f2l;
use crate::input::{HoldDetector, HoldEvent};
use crate::judge::{self, Verdict};
use crate::recognition;
use crate::scramble::{ScrambleChoice, ScrambleKind, ScrambleQueue, ScrambleType};
use crate::smartcube::{Link, Status, Update};
use crate::solve::{Outcome, Penalty, Solve, merge_by_time};
use crate::stages::{self, Stages};
use crate::stats::SessionStats;
use crate::storage::{SessionId, SessionSummary, SolveFile};
use crate::timer::Timer;

const START_KEY: KeyCode = KeyCode::Char(' ');
/// The longest session name that can be typed.
const MAX_NAME_LENGTH: usize = 30;
/// A smart cube left alone for this long, with an algorithm finished that
/// didn't solve the case, has not been solved.
const WRONG_AFTER: Duration = Duration::from_secs(2);
/// For this long after a solve a smart cube's turns don't start another, so
/// that lining up the top layer once the clock has stopped is left alone.
const CUBE_REST: Duration = Duration::from_secs(1);
/// How long after a case is done on a smart cube the next one comes up.
const NEXT_CASE_AFTER: Duration = Duration::from_millis(1500);
/// A case shown to a smart cube that hasn't been turned in this long is
/// taken not to have been looked at, and is thrown away.
const UNATTENDED_AFTER: Duration = Duration::from_secs(20);

/// A solve that a smart cube is being watched for the end of.
#[derive(Debug, Clone, Copy)]
struct CubeSolve {
    /// Where the cube's pieces were when the solve began.
    from: CubieCube,
    /// The time on the clock when the cube was first turned since, which
    /// for a case is how long it took to recognise.
    recognised: Option<Duration>,
    /// Whether the first two layers have been taken apart since, as any
    /// algorithm does on its way.
    begun: bool,
    /// When the cube was last turned.
    last_turn: Instant,
}

/// A question in the footer. It takes over the keyboard until it is answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// Whether to go ahead with something that can't be undone. Answered
    /// with y, or any other key for no.
    Confirm(Confirm),
    /// What a session should be called. Answered by typing a name.
    Name(NamePrompt),
    /// What the user's algorithm for a case is. Answered by typing it.
    Alg(AlgPrompt),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlgPrompt {
    pub case: CaseId,
    /// What has been typed so far.
    pub input: String,
    /// What is wrong with what was typed, if it has been turned down.
    pub problem: Option<String>,
}

/// Something that is only done once the user has said yes to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    /// Deleting the selected solve.
    DeleteSolve,
    /// Deleting a session and its solves.
    DeleteSession(SessionId),
    /// Merging a session into the current one.
    MergeSession(SessionId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamePrompt {
    pub purpose: NameFor,
    /// What has been typed so far.
    pub input: String,
    /// The name used if nothing is typed.
    pub default: String,
}

/// What a name is being asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameFor {
    /// A new, empty session.
    NewSession,
    /// The session that the selected solve and every newer one will move to.
    Split,
    /// A session being renamed.
    Rename(SessionId),
}

/// The menu for choosing what scrambles are of: a tab for each type, with
/// whatever there is to choose within that type under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrambleMenu {
    /// The type whose tab is open, which is the type that will be used.
    pub tab: ScrambleType,
    /// The list of cases on the tab of each set of them, in the order of
    /// `CaseSet::ALL`.
    lists: [CaseList; 2],
    /// The digits of a case number being typed to jump to it.
    typed: String,
}

/// The cases of a set, as listed on its tab of the scramble menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseList {
    /// Index into the set's cases of the one highlighted.
    pub highlighted: usize,
    /// Whether each case is chosen, in the same order.
    pub chosen: Vec<bool>,
}

impl CaseList {
    /// The numbers of the cases chosen.
    fn numbers(&self) -> Vec<u8> {
        (1..)
            .zip(&self.chosen)
            .filter(|&(_, &chosen)| chosen)
            .map(|(number, _)| number)
            .collect()
    }
}

impl ScrambleMenu {
    /// The list on the tab of this set of cases.
    pub fn list(&self, set: CaseSet) -> &CaseList {
        &self.lists[set.index()]
    }

    /// The case highlighted on the open tab, if it is a tab of cases.
    pub fn highlighted_case(&self) -> Option<CaseId> {
        let set = self.tab.case_set()?;
        let case = set.cases().get(self.list(set).highlighted)?;
        Some((set, case.number))
    }

    /// What the menu would have scrambles be of if it were accepted now.
    pub fn choice(&self) -> ScrambleChoice {
        ScrambleChoice {
            kind: self.tab,
            oll_cases: self.list(CaseSet::Oll).numbers(),
            pll_cases: self.list(CaseSet::Pll).numbers(),
        }
    }
}

pub struct App {
    pub timer: Timer,
    /// The current session's solves, oldest first.
    pub solves: Vec<Solve>,
    pub stats: SessionStats,
    /// Every session in the file, in the order they are listed. One of them
    /// is the current session.
    pub sessions: Vec<SessionSummary>,
    /// The scramble for the next solve, once one has been generated.
    pub scramble: Option<String>,
    /// Index into `solves` of the solve the penalty, delete and split keys
    /// act on.
    pub selected: usize,
    /// Index into `sessions` of the session highlighted in the session
    /// picker, while the picker is open.
    pub picker: Option<usize>,
    /// What the current session's scrambles are of.
    pub scramble_choice: ScrambleChoice,
    /// The case each of `solves` was of, if it was of one.
    pub solve_cases: Vec<Option<CaseId>>,
    /// How the solves of each case of each set have gone in this session,
    /// which decides how often each comes up. The sets are in the order of
    /// `CaseSet::ALL`.
    case_stats: [Vec<CaseStats>; 2],
    /// The pairs of F2L of the solve a smart cube is being watched through.
    f2l: f2l::Tracker,
    /// How each case of F2L has gone in the session's solves, the slowest
    /// first.
    f2l_stats: Vec<f2l::CaseStats>,
    /// The mean time taken to recognise each case of each set, over the
    /// latest of the session's solves of it that a smart cube timed that
    /// for.
    case_recognition: [Vec<Option<u64>>; 2],
    /// How well the cases of each set are remembered, going by the
    /// session's solves.
    case_memories: [Memories; 2],
    /// The menu for choosing what scrambles are of, while it is open.
    pub scramble_menu: Option<ScrambleMenu>,
    /// The user's own algorithms, and the cases they are learning.
    pub algs: Algs,
    /// A question waiting for the user's answer.
    pub prompt: Option<Prompt>,
    /// Something that went wrong which the user should know about.
    pub error: Option<String>,
    pub should_quit: bool,
    /// How far through its stages the solve a smart cube is being watched
    /// through is.
    pub stages: Stages,
    /// How things stand with the smart cube, if one has been asked for.
    pub cube_status: Option<Status>,
    /// How full the smart cube's battery is, out of 100, once it has said.
    pub cube_battery: Option<u8>,
    /// The smart cube being looked for or followed.
    cube: Option<Link>,
    /// Where the smart cube's pieces are, while one is being followed.
    cube_state: Option<CubieCube>,
    /// The solve the smart cube is being watched for the end of.
    cube_solve: Option<CubeSolve>,
    /// When the smart cube's turns can next start a solve.
    cube_rested: Option<Instant>,
    /// When the next case is to come up for the smart cube by itself, while
    /// cases are being done one after another.
    cube_next: Option<Instant>,
    /// How the smart cube is taken to be held, as `judge::views` numbers
    /// the ways, which is what the picture of a case being done is drawn
    /// for.
    cube_way: usize,
    hold: HoldDetector,
    scrambles: ScrambleQueue,
    file: SolveFile,
}

impl App {
    /// `solves` are those of the file's current session. `hold_time` is how
    /// long the start key must be held to arm the timer.
    /// `key_releases_reported` says whether the terminal sends key-release
    /// events.
    pub fn new(
        file: SolveFile,
        solves: Vec<Solve>,
        scrambles: ScrambleQueue,
        hold_time: Duration,
        key_releases_reported: bool,
    ) -> Self {
        let mut app = Self {
            timer: Timer::new(hold_time),
            selected: solves.len().saturating_sub(1),
            solves,
            stats: SessionStats::default(),
            sessions: file.sessions(),
            scramble: None,
            picker: None,
            scramble_choice: ScrambleChoice::default(),
            solve_cases: Vec::new(),
            case_stats: CaseSet::ALL.map(|set| vec![CaseStats::default(); set.cases().len()]),
            f2l: f2l::Tracker::default(),
            f2l_stats: Vec::new(),
            case_recognition: CaseSet::ALL.map(|set| vec![None; set.cases().len()]),
            case_memories: Default::default(),
            scramble_menu: None,
            algs: Algs::load(&file),
            prompt: None,
            error: None,
            should_quit: false,
            stages: Stages::default(),
            cube_status: None,
            cube_battery: None,
            cube: None,
            cube_state: None,
            cube_solve: None,
            cube_rested: None,
            cube_next: None,
            cube_way: judge::usual_way(),
            hold: HoldDetector::new(key_releases_reported),
            scrambles,
            file,
        };
        app.refresh_stats();
        app.sync_scramble_choice();
        app
    }

    pub fn file(&self) -> &SolveFile {
        &self.file
    }

    pub fn selected_solve(&self) -> Option<&Solve> {
        self.solves.get(self.selected)
    }

    pub fn current_session(&self) -> Option<&SessionSummary> {
        self.sessions.iter().find(|session| session.is_current)
    }

    pub fn session(&self, id: SessionId) -> Option<&SessionSummary> {
        self.sessions.iter().find(|session| session.id == id)
    }

    /// True while something time-dependent is in progress and the app wants
    /// to be ticked and redrawn frequently.
    pub fn is_active(&self) -> bool {
        !self.timer.is_idle() || !self.hold.is_idle() || self.cube.is_some()
    }

    /// Advances everything that depends on the passage of time.
    pub fn tick(&mut self, now: Instant) {
        if let Some(event) = self.hold.poll(now) {
            self.on_hold_event(event);
        }
        self.timer.tick(now);
        if self.scramble.is_none() {
            self.scramble = self.scrambles.try_next();
        }
        while let Some(update) = self.cube.as_ref().and_then(Link::try_next) {
            self.cube_update(update);
        }
        // An algorithm that has been finished without solving the case has
        // gone wrong, once it is clear that no more of it is coming.
        if let Some(solve) = self.cube_solve
            && solve.begun
            && now.saturating_duration_since(solve.last_turn) >= WRONG_AFTER
            && self.verdict() == Some(Verdict::Wrong)
        {
            self.finish_solve(solve.last_turn, Penalty::Dnf);
            self.cube_next = Some(now + NEXT_CASE_AFTER);
        }
        // Nobody is there for a case that has never been turned.
        if let Some(solve) = self.cube_solve
            && solve.recognised.is_none()
            && self.pattern().is_some()
            && now.saturating_duration_since(solve.last_turn) >= UNATTENDED_AFTER
        {
            self.discard_solve(now);
        }
        // The next case comes up by itself, once the cube is fit for it.
        if self.cube_next.is_some_and(|next| now >= next)
            && self.pattern().is_some()
            && self.cube_ready()
            && let Some(from) = self.cube_state
        {
            self.cube_next = None;
            self.timer.start(now);
            self.watch_cube(from, now);
        }
    }

    /// Stops the clock on a solve the smart cube is being watched for and
    /// records nothing. Its scramble is still to do.
    fn discard_solve(&mut self, now: Instant) {
        let elapsed = self.timer.stop(now).unwrap_or_default();
        self.stages.finish(elapsed);
        self.f2l.finish();
        self.cube_solve = None;
        self.cube_next = None;
    }

    /// Whether the next case is about to come up for the smart cube by
    /// itself.
    pub fn cube_next_pending(&self) -> bool {
        self.cube_next.is_some() && self.cube_live()
    }

    /// The case being done on the smart cube as the turns made so far have
    /// left it, for a cube held the way it was when it last solved one.
    pub fn pattern_now(&self) -> Option<(CaseId, CubieCube)> {
        let (case, start) = self.pattern()?;
        let (solve, cube) = (self.cube_solve?, self.cube_state?);
        let turned = judge::inverse(&solve.from) * cube;
        Some((case, start * judge::views(&turned)[self.cube_way]))
    }

    /// Whether a smart cube is being followed.
    pub fn cube_live(&self) -> bool {
        self.cube_state.is_some()
    }

    /// The case to be solved on the smart cube and a cube with that case,
    /// while a cube is being followed and the scramble is of a case. The
    /// case is then shown rather than scrambled to, from when the clock
    /// starts: the algorithm for it is done on the cube as it is, and
    /// judged by what it would do to the case.
    pub fn pattern(&self) -> Option<(CaseId, CubieCube)> {
        self.cube_state?;
        let scramble = self.scramble.as_deref()?;
        let case = cases::identify(scramble)?;
        let turns = scramble_from_str(scramble).ok()?;
        Some((case, CubieCube::default().apply_moves(&turns)))
    }

    /// Whether the smart cube is fit to start a solve: for a case, with its
    /// first two layers solved, and for the whole cube, once it has been
    /// scrambled. The whole cube's next turn then starts the clock.
    pub fn cube_ready(&self) -> bool {
        let busy = self.prompt.is_some() || self.picker.is_some() || self.scramble_menu.is_some();
        match (&self.cube_state, &self.scramble) {
            (Some(cube), Some(scramble)) if self.timer.is_idle() && !busy => {
                if cases::identify(scramble).is_some() {
                    judge::is_tidy(cube)
                } else {
                    scramble_from_str(scramble).is_ok_and(|turns| {
                        judge::is_scrambled(cube, &CubieCube::default().apply_moves(&turns))
                    })
                }
            }
            _ => false,
        }
    }

    /// How far through the scramble on screen the smart cube is, while it
    /// is one of the whole cube waiting to be done.
    pub fn scramble_progress(&self) -> Option<judge::Progress> {
        let (cube, scramble) = (self.cube_state.as_ref()?, self.scramble.as_deref()?);
        if !self.timer.is_idle() || cases::identify(scramble).is_some() {
            return None;
        }
        let turns = scramble_from_str(scramble).ok()?;
        Some(judge::scramble_progress(cube, &turns))
    }

    /// Whether the smart cube is being watched for the end of the solve
    /// being timed.
    pub fn cube_judging(&self) -> bool {
        self.cube_solve.is_some()
    }

    /// How the solve the smart cube is being watched for stands.
    fn verdict(&self) -> Option<Verdict> {
        let (solve, cube) = (self.cube_solve?, self.cube_state?);
        match self.pattern() {
            Some(((set, _), case)) => {
                let turned = judge::inverse(&solve.from) * cube;
                Some(judge::verdict(set, &case, &turned))
            }
            None if cube == CubieCube::default() => Some(Verdict::Solved),
            None => Some(Verdict::Unfinished),
        }
    }

    /// Takes in a piece of news from the smart cube.
    pub fn cube_update(&mut self, update: Update) {
        match update {
            Update::Status(status) => {
                if let Status::Lost(_) = status {
                    self.cube = None;
                    self.cube_state = None;
                    self.cube_solve = None;
                    self.cube_battery = None;
                }
                self.cube_status = Some(status);
            }
            Update::Battery(level) => self.cube_battery = Some(level),
            Update::State { cube, turned, at } => {
                let ready = self.cube_ready();
                let before = self.cube_state.replace(cube);
                // A case is timed from when it is shown, so that telling
                // which it is counts. Only a whole solve starts at a turn.
                let rested = self.cube_rested.is_none_or(|rested| at >= rested);
                let starts = ready && rested && self.pattern().is_none();
                if let (true, true, Some(from)) = (turned, starts, before) {
                    self.timer.start(at);
                    self.watch_cube(from, at);
                }
                // A whole solve is followed through its stages.
                if self.cube_solve.is_some() {
                    let elapsed = self.timer.elapsed(at).unwrap_or_default();
                    self.stages.seen(judge::stages_done(&cube), elapsed);
                    self.stages.seen_pairs(judge::pairs_done(&cube), elapsed);
                    self.f2l.seen(&cube, turned, elapsed);
                }
                let verdict = self.verdict();
                if let Some(solve) = &mut self.cube_solve {
                    if turned {
                        solve.last_turn = at;
                        solve.recognised = solve.recognised.or(self.timer.elapsed(at));
                    }
                    solve.begun |= verdict == Some(Verdict::Unfinished);
                }
                if verdict == Some(Verdict::Solved) {
                    let case = self.pattern().zip(self.cube_solve);
                    self.finish_solve(at, Penalty::None);
                    if let Some((((set, _), case), solve)) = case {
                        // The cube is still held the way that solved this
                        // one, likely as not, and the next comes up.
                        let turned = judge::inverse(&solve.from) * cube;
                        let ways = judge::solving_ways(set, &case, &turned);
                        if !ways.contains(&self.cube_way) {
                            self.cube_way = ways.first().copied().unwrap_or(self.cube_way);
                        }
                        self.cube_next = Some(at + NEXT_CASE_AFTER);
                    }
                }
            }
        }
    }

    /// The solve that has just started, with the smart cube as it is in
    /// `from`, is one to watch the cube for the end of.
    fn watch_cube(&mut self, from: CubieCube, at: Instant) {
        self.cube_solve = Some(CubeSolve {
            from,
            recognised: None,
            begun: false,
            last_turn: at,
        });
        if self.pattern().is_none() {
            // A stage the scramble left done takes no time.
            self.stages.begin();
            self.stages.seen(judge::stages_done(&from), Duration::ZERO);
            self.stages
                .seen_pairs(judge::pairs_done(&from), Duration::ZERO);
            self.f2l.begin();
            self.f2l.seen(&from, false, Duration::ZERO);
        }
    }

    /// Starts looking for a smart cube, or lets go of the one there is.
    fn toggle_cube(&mut self) {
        self.cube_state = None;
        self.cube_solve = None;
        self.cube_battery = None;
        self.cube_next = None;
        if self.cube.take().is_some() {
            self.cube_status = None;
        } else {
            self.cube = Some(Link::open());
            self.cube_status = Some(Status::Looking);
        }
    }

    pub fn handle_event(&mut self, event: Event, now: Instant) {
        match event {
            Event::Key(key) => self.handle_key(key, now),
            // A key released while the terminal is unfocused is never
            // reported, so don't keep waiting for it.
            Event::FocusLost => {
                self.hold.reset();
                self.timer.cancel_hold();
            }
            _ => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent, now: Instant) {
        let is_start_key = key.code == START_KEY;

        if key.kind == KeyEventKind::Release {
            if is_start_key && let Some(event) = self.hold.on_release(now) {
                self.on_hold_event(event);
            }
            return;
        }

        // Any key stops cases coming up for the smart cube by themselves.
        if key.kind == KeyEventKind::Press {
            self.cube_next = None;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        if self.timer.is_running() {
            // Any key stops the timer, which is easier to hit than space.
            if key.kind == KeyEventKind::Press && key.code == KeyCode::Esc && self.cube_judging() {
                // A smart cube starts the clock at a turn, or brings up
                // a case, wanted or not, so a solve it is watching can be
                // thrown away.
                self.discard_solve(now);
            } else if key.kind == KeyEventKind::Press {
                // A smart cube stops the clock itself when the solve is
                // done, so stopping it by hand is giving up.
                let penalty = match self.verdict() {
                    Some(Verdict::Wrong | Verdict::Unfinished) => Penalty::Dnf,
                    Some(Verdict::Solved) | None => Penalty::None,
                };
                self.finish_solve(now, penalty);
                if is_start_key {
                    // Hands often rest on space after stopping. Don't let
                    // that same press arm the next solve.
                    self.hold.on_press(now);
                    self.hold.suppress();
                }
            }
            return;
        }

        // A prompt or the picker gets every key, space included, so the
        // timer can't be started from underneath them.
        if let Some(prompt) = self.prompt.take() {
            self.answer_prompt(prompt, key);
            return;
        }
        if let Some(highlighted) = self.picker {
            self.handle_picker_key(highlighted, key);
            return;
        }
        if let Some(menu) = self.scramble_menu.take() {
            self.handle_scramble_menu_key(menu, key);
            return;
        }

        if is_start_key {
            if let Some(event) = self.hold.on_press(now) {
                self.on_hold_event(event);
            }
            return;
        }

        if self.timer.is_idle() {
            self.handle_command(key);
        }
    }

    fn handle_command(&mut self, key: KeyEvent) {
        let code = lowercase(key.code);

        // Moving through the list can auto-repeat; everything else acts once
        // per press.
        match code {
            KeyCode::Up | KeyCode::Char('k') => return self.select_newer(),
            KeyCode::Down | KeyCode::Char('j') => return self.select_older(),
            _ if key.kind != KeyEventKind::Press => return,
            _ => {}
        }

        self.error = None;
        match code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('2') => self.toggle_penalty(Penalty::PlusTwo),
            KeyCode::Char('d') => self.toggle_penalty(Penalty::Dnf),
            KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => {
                if !self.solves.is_empty() {
                    self.prompt = Some(Prompt::Confirm(Confirm::DeleteSolve));
                }
            }
            KeyCode::Char('n') => self.scramble = self.scrambles.try_next(),
            KeyCode::Char('s') => {
                self.picker = self.sessions.iter().position(|session| session.is_current);
            }
            KeyCode::Char('p') => self.ask_to_split(),
            KeyCode::Char('t') => self.open_scramble_menu(),
            KeyCode::Char('b') => self.toggle_cube(),
            KeyCode::Char('z') => {
                if let Some(cube) = &self.cube {
                    cube.mark_solved();
                }
            }
            _ => {}
        }
    }

    /// How the solves of each case of a set have gone in this session, in
    /// order of the cases' numbers.
    pub fn case_stats(&self, set: CaseSet) -> &[CaseStats] {
        &self.case_stats[set.index()]
    }

    /// How each case of F2L has gone in the session's solves that a smart
    /// cube followed, the slowest first.
    pub fn f2l_stats(&self) -> &[f2l::CaseStats] {
        &self.f2l_stats
    }

    /// The mean time taken to recognise each case of a set, in order of
    /// the cases' numbers, for those a smart cube has timed that for.
    pub fn case_recognition(&self, set: CaseSet) -> &[Option<u64>] {
        &self.case_recognition[set.index()]
    }

    /// The chance that a case would be remembered if it came up next, if
    /// the session has a solve of it.
    pub fn case_recall(&self, (set, number): CaseId) -> Option<f64> {
        self.case_memories[set.index()].recall(number, unix_time())
    }

    /// The case the scramble on screen is of and the algorithm for it, if
    /// it is of a case being learnt.
    pub fn help(&self) -> Option<(CaseId, &str)> {
        self.algs.help(self.scramble.as_deref()?)
    }

    /// Opens the scramble menu on the type in use, with the session's
    /// cases chosen on each tab and the first of them highlighted.
    fn open_scramble_menu(&mut self) {
        let lists = CaseSet::ALL.map(|set| {
            let mut chosen = vec![false; set.cases().len()];
            for &number in self.scramble_choice.cases(set) {
                if let Some(case) = chosen.get_mut(usize::from(number).wrapping_sub(1)) {
                    *case = true;
                }
            }
            CaseList {
                highlighted: chosen.iter().position(|&chosen| chosen).unwrap_or(0),
                chosen,
            }
        });
        self.scramble_menu = Some(ScrambleMenu {
            tab: self.scramble_choice.kind,
            lists,
            typed: String::new(),
        });
    }

    /// Handles a key while the scramble menu is open. The menu has been
    /// taken out of `self`, and is put back unless the key closes it.
    fn handle_scramble_menu_key(&mut self, mut menu: ScrambleMenu, key: KeyEvent) {
        let code = lowercase(key.code);
        let pressed = key.kind == KeyEventKind::Press;
        // Anything but another digit ends a case number being typed.
        let typed = mem::take(&mut menu.typed);

        let tabs = ScrambleType::ALL;
        let tab = tabs.iter().position(|&tab| tab == menu.tab).unwrap_or(0);
        match code {
            KeyCode::Enter | KeyCode::Char('t') if pressed => {
                return self.use_scramble_choice(menu.choice());
            }
            KeyCode::Esc | KeyCode::Char('q') if pressed => return,
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab if pressed => {
                menu.tab = tabs[(tab + 1) % tabs.len()];
            }
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab if pressed => {
                menu.tab = tabs[(tab + tabs.len() - 1) % tabs.len()];
            }
            KeyCode::Char('e') if pressed && menu.highlighted_case().is_some() => {
                let case = menu.highlighted_case().expect("just checked");
                self.prompt = Some(Prompt::Alg(AlgPrompt {
                    case,
                    input: self.algs.own(case).unwrap_or_default().to_owned(),
                    problem: None,
                }));
            }
            KeyCode::Char('?') if pressed && menu.highlighted_case().is_some() => {
                let case = menu.highlighted_case().expect("just checked");
                self.algs.toggle_learning(&mut self.file, case);
                self.sessions_changed();
            }
            _ => {
                if let Some(set) = menu.tab.case_set() {
                    menu.typed = typed;
                    Self::handle_cases_tab_key(&mut menu, set, code, pressed);
                }
            }
        }
        self.scramble_menu = Some(menu);
    }

    /// Handles a key that is for the list of cases on one of the menu's
    /// tabs.
    fn handle_cases_tab_key(menu: &mut ScrambleMenu, set: CaseSet, code: KeyCode, pressed: bool) {
        let typed = mem::take(&mut menu.typed);
        let list = &mut menu.lists[set.index()];
        let count = list.chosen.len();
        let last = count - 1;

        match code {
            // Moving through the list can auto-repeat; everything else acts
            // once per press.
            KeyCode::Up | KeyCode::Char('k') => {
                list.highlighted = list.highlighted.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                list.highlighted = (list.highlighted + 1).min(last);
            }
            _ if !pressed => menu.typed = typed,
            KeyCode::Home => list.highlighted = 0,
            KeyCode::End => list.highlighted = last,
            KeyCode::Char(' ') => {
                list.chosen[list.highlighted] ^= true;
            }
            KeyCode::Char('a') => list.chosen.fill(true),
            KeyCode::Char('c') => list.chosen.fill(false),
            KeyCode::Char(digit @ '0'..='9') => {
                // Carry on the number if that makes one of a case, and
                // start another if not.
                let case_at = |digits: &str| match digits.parse::<usize>() {
                    Ok(number) if (1..=count).contains(&number) => Some(number - 1),
                    _ => None,
                };
                let longer = format!("{typed}{digit}");
                let alone = digit.to_string();
                if let Some(index) = case_at(&longer) {
                    list.highlighted = index;
                    menu.typed = longer;
                } else if let Some(index) = case_at(&alone) {
                    list.highlighted = index;
                    menu.typed = alone;
                }
            }
            _ => {}
        }
    }

    /// Makes the current session's scrambles be of this from now on.
    fn use_scramble_choice(&mut self, choice: ScrambleChoice) {
        if choice == self.scramble_choice {
            return;
        }
        self.file.set_scramble_choice(&choice);
        self.sessions_changed();
    }

    /// Brings the scrambles into line with what the current session says
    /// they should be of, which changes with the session.
    fn sync_scramble_choice(&mut self) {
        let choice = self.file.scramble_choice();
        if choice == self.scramble_choice {
            return;
        }
        self.scramble_choice = choice;
        self.scrambles.set_kind(self.scramble_kind());
        // The scramble on screen is of the old kind.
        self.scramble = self.scrambles.try_next();
    }

    /// Handles a key while the session picker is open on the row
    /// `highlighted`.
    fn handle_picker_key(&mut self, highlighted: usize, key: KeyEvent) {
        let code = lowercase(key.code);

        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.picker = Some(highlighted.saturating_sub(1));
                return;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let last = self.sessions.len().saturating_sub(1);
                self.picker = Some((highlighted + 1).min(last));
                return;
            }
            _ if key.kind != KeyEventKind::Press => return,
            _ => {}
        }

        self.error = None;
        let Some(session) = self.sessions.get(highlighted).cloned() else {
            self.picker = None;
            return;
        };
        match code {
            KeyCode::Esc | KeyCode::Char('s') | KeyCode::Char('q') => self.picker = None,
            KeyCode::Enter => {
                if session.is_current {
                    self.picker = None;
                } else if self.load_session(session.id) {
                    self.picker = None;
                    self.sessions_changed();
                }
            }
            KeyCode::Char('n') => {
                self.prompt = Some(Prompt::Name(NamePrompt {
                    purpose: NameFor::NewSession,
                    input: String::new(),
                    default: self.new_session_name(),
                }));
            }
            KeyCode::Char('r') => {
                self.prompt = Some(Prompt::Name(NamePrompt {
                    purpose: NameFor::Rename(session.id),
                    input: session.name.clone(),
                    default: session.name,
                }));
            }
            KeyCode::Char('m') => {
                if session.is_current {
                    self.error =
                        Some("Highlight another session to merge it into this one".to_owned());
                } else {
                    self.prompt = Some(Prompt::Confirm(Confirm::MergeSession(session.id)));
                }
            }
            KeyCode::Char('x') | KeyCode::Delete => {
                if self.sessions.len() < 2 {
                    self.error = Some("The only session can't be deleted".to_owned());
                } else {
                    self.prompt = Some(Prompt::Confirm(Confirm::DeleteSession(session.id)));
                }
            }
            _ => {}
        }
    }

    fn answer_prompt(&mut self, prompt: Prompt, key: KeyEvent) {
        let action = match prompt {
            Prompt::Name(name) => return self.edit_name(name, key),
            Prompt::Alg(alg) => return self.edit_alg(alg, key),
            Prompt::Confirm(action) => action,
        };

        // The answer is a single key press. Shift on its own isn't one: it
        // is on the way to a capital Y.
        if key.kind != KeyEventKind::Press || matches!(key.code, KeyCode::Modifier(_)) {
            self.prompt = Some(prompt);
            return;
        }
        if lowercase(key.code) != KeyCode::Char('y') {
            return;
        }
        match action {
            Confirm::DeleteSolve => self.delete_selected(),
            Confirm::DeleteSession(id) => self.delete_session(id),
            Confirm::MergeSession(id) => self.merge_session(id),
        }
    }

    /// Handles a key while a session name is being typed.
    fn edit_name(&mut self, mut name: NamePrompt, key: KeyEvent) {
        let pressed = key.kind == KeyEventKind::Press;
        let is_shortcut = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);

        match key.code {
            KeyCode::Esc if pressed => return,
            KeyCode::Enter if pressed => {
                let typed = name.input.trim();
                let chosen = if typed.is_empty() {
                    name.default.as_str()
                } else {
                    typed
                };
                return self.name_chosen(name.purpose, chosen);
            }
            // The one key worth holding down.
            KeyCode::Backspace => {
                name.input.pop();
            }
            KeyCode::Char('u') if pressed && key.modifiers.contains(KeyModifiers::CONTROL) => {
                name.input.clear();
            }
            KeyCode::Char(c) if pressed && !is_shortcut => {
                if name.input.chars().count() < MAX_NAME_LENGTH {
                    name.input.push(c);
                }
            }
            _ => {}
        }
        self.prompt = Some(Prompt::Name(name));
    }

    /// Handles a key while an algorithm is being typed.
    fn edit_alg(&mut self, mut alg: AlgPrompt, key: KeyEvent) {
        let pressed = key.kind == KeyEventKind::Press;
        let is_shortcut = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);

        match key.code {
            KeyCode::Esc if pressed => return,
            KeyCode::Enter if pressed => {
                match self.algs.set(&mut self.file, alg.case, &alg.input) {
                    Ok(()) => return self.sessions_changed(),
                    Err(problem) => alg.problem = Some(problem),
                }
            }
            KeyCode::Backspace => {
                alg.input.pop();
                alg.problem = None;
            }
            KeyCode::Char('u') if pressed && key.modifiers.contains(KeyModifiers::CONTROL) => {
                alg.input.clear();
                alg.problem = None;
            }
            KeyCode::Char(c) if pressed && !is_shortcut => {
                if alg.input.chars().count() < algs::MAX_LENGTH {
                    alg.input.push(c);
                }
                alg.problem = None;
            }
            _ => {}
        }
        self.prompt = Some(Prompt::Alg(alg));
    }

    fn name_chosen(&mut self, purpose: NameFor, name: &str) {
        match purpose {
            NameFor::NewSession => self.new_session(name),
            NameFor::Split => self.split_session(name),
            NameFor::Rename(id) => {
                self.file.rename(id, name);
                self.sessions_changed();
            }
        }
    }

    fn on_hold_event(&mut self, event: HoldEvent) {
        match event {
            // Without a scramble on screen there is nothing to solve yet.
            HoldEvent::Down { since } => {
                if self.scramble.is_some() {
                    self.timer.hold_started(since);
                }
            }
            HoldEvent::Up { at } => {
                self.timer.hold_released(at);
                // A smart cube ends a solve begun at the keyboard as well.
                if let (true, Some(from)) = (self.timer.is_running(), self.cube_state) {
                    self.watch_cube(from, at);
                }
            }
        }
    }

    /// The kind of scramble wanted: the whole cube, or the session's cases
    /// of a set, the slower and the likelier forgotten of them more often.
    fn scramble_kind(&self) -> ScrambleKind {
        let Some((set, chosen)) = self.scramble_choice.practised() else {
            return ScrambleKind::Random;
        };
        let all = set.numbers();
        let cases = if chosen.is_empty() { &all } else { chosen };
        let memories = &self.case_memories[set.index()];
        let weights = cases::weights(cases, self.case_stats(set), memories, unix_time());
        ScrambleKind::Cases(set, weights)
    }

    fn finish_solve(&mut self, now: Instant, penalty: Penalty) {
        // A case shown to a smart cube was recognised by its first turn.
        let recognised = match (self.pattern(), self.cube_solve.take()) {
            (Some(_), Some(solve)) => solve.recognised,
            _ => None,
        };
        self.cube_rested = Some(now + CUBE_REST);
        let Some(elapsed) = self.timer.stop(now) else {
            return;
        };
        let scramble = self.scramble.take().unwrap_or_default();
        // Worked out from the scramble, so it is right whatever made it.
        let comment = cases::identify(&scramble)
            .map(cases::tag)
            .unwrap_or_default();
        let timestamp = unix_time();
        // A solve that was given up on didn't get through its stages.
        if let Some((times, pairs)) = self.stages.finish(elapsed)
            && penalty == Penalty::None
        {
            stages::record(&mut self.file, timestamp, times);
            stages::record_pairs(&mut self.file, timestamp, pairs);
        }
        let pairs = self.f2l.finish();
        if penalty == Penalty::None && !pairs.is_empty() {
            f2l::record(&mut self.file, timestamp, &pairs);
        }
        if let Some(recognised) = recognised {
            let ms = recognised.min(elapsed).as_millis() as u64;
            recognition::record(&mut self.file, timestamp, ms);
        }
        self.solves.push(Solve {
            time_ms: elapsed.as_millis() as u64,
            penalty,
            scramble,
            comment,
            timestamp,
        });
        self.selected = self.solves.len() - 1;
        self.scramble = self.scrambles.try_next();
        self.error = None;
        self.solves_changed();
    }

    /// The list shows the newest solve at the top, so "up" is newer.
    fn select_newer(&mut self) {
        if self.selected + 1 < self.solves.len() {
            self.selected += 1;
        }
    }

    fn select_older(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    fn select_newest(&mut self) {
        self.selected = self.solves.len().saturating_sub(1);
    }

    /// Applies `penalty` to the selected solve, or clears it if it is
    /// already applied.
    fn toggle_penalty(&mut self, penalty: Penalty) {
        let Some(solve) = self.solves.get_mut(self.selected) else {
            return;
        };
        solve.penalty = if solve.penalty == penalty {
            Penalty::None
        } else {
            penalty
        };
        self.solves_changed();
    }

    fn delete_selected(&mut self) {
        if self.selected >= self.solves.len() {
            return;
        }
        self.solves.remove(self.selected);
        self.selected = self.selected.min(self.solves.len().saturating_sub(1));
        self.solves_changed();
    }

    /// Makes another session the current one, in memory only. Returns
    /// whether it could be: if not, the reason is in `error` and nothing has
    /// changed.
    fn load_session(&mut self, id: SessionId) -> bool {
        match self.file.switch_to(id) {
            Ok(solves) => {
                self.solves = solves;
                self.select_newest();
                true
            }
            Err(error) => {
                self.error = Some(format!("Can't open that session: {error:#}"));
                false
            }
        }
    }

    fn new_session(&mut self, name: &str) {
        self.file.create(name);
        self.solves.clear();
        self.select_newest();
        // Having asked for a new session, the next thing to do is solve.
        self.picker = None;
        self.sessions_changed();
    }

    /// Asks what to call the session that the selected solve and every newer
    /// one are about to be moved to.
    fn ask_to_split(&mut self) {
        if self.solves.is_empty() {
            return;
        }
        if self.selected == 0 {
            self.error = Some(
                "Splitting at the oldest solve would move every solve. Select a newer one."
                    .to_owned(),
            );
            return;
        }
        self.prompt = Some(Prompt::Name(NamePrompt {
            purpose: NameFor::Split,
            input: String::new(),
            default: self.new_session_name(),
        }));
    }

    /// Moves the selected solve and every newer one to a new session, and
    /// carries on in that one.
    fn split_session(&mut self, name: &str) {
        if self.selected == 0 || self.selected >= self.solves.len() {
            return;
        }
        let moved = self.solves.split_off(self.selected);
        self.file.split(&self.solves, &moved, name);
        self.solves = moved;
        self.select_newest();
        self.sessions_changed();
    }

    /// Moves another session's solves into the current one, in the order
    /// they were done, and removes it.
    fn merge_session(&mut self, id: SessionId) {
        if id == self.file.current() {
            return;
        }
        let other = match self.file.solves(id) {
            Ok(solves) => solves,
            Err(error) => {
                self.error = Some(format!("Not merged: {error:#}"));
                return;
            }
        };
        self.solves = merge_by_time(mem::take(&mut self.solves), other);
        self.select_newest();
        self.file.delete(id);
        self.solves_changed();
    }

    fn delete_session(&mut self, id: SessionId) {
        if id == self.file.current() {
            // Another session has to take over first: the next in the list,
            // or the one before if this is the last.
            let Some(neighbour) = self.neighbour_of(id) else {
                return;
            };
            if !self.load_session(neighbour) {
                return;
            }
        }
        self.file.delete(id);
        self.sessions_changed();
    }

    fn neighbour_of(&self, id: SessionId) -> Option<SessionId> {
        let place = self.sessions.iter().position(|session| session.id == id)?;
        let neighbour = self
            .sessions
            .get(place + 1)
            .or_else(|| self.sessions.get(place.checked_sub(1)?))?;
        Some(neighbour.id)
    }

    /// A name to suggest for a new session: today's date, with a number
    /// after it if there is already a session called that.
    fn new_session_name(&self) -> String {
        let today = Local::now().format("%Y-%m-%d").to_string();
        let is_taken = |name: &str| self.sessions.iter().any(|session| session.name == name);
        if !is_taken(&today) {
            return today;
        }
        (2..)
            .map(|n| format!("{today} ({n})"))
            .find(|name| !is_taken(name))
            .unwrap_or(today)
    }

    /// Call after any change to `solves`: refreshes the stats and saves.
    fn solves_changed(&mut self) {
        self.refresh_stats();
        let saved = self.file.save(&self.solves);
        self.after_writing(saved);
    }

    /// Call after a change to the sessions that leaves `solves` matching
    /// what the file already has for the current session, such as switching
    /// to another one: refreshes the stats and saves.
    fn sessions_changed(&mut self) {
        self.refresh_stats();
        let written = self.file.write();
        self.after_writing(written);
    }

    fn after_writing(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.error = Some(format!("Not saved: {error:#}"));
        }
        self.sessions = self.file.sessions();
        self.sync_scramble_choice();
        let last = self.sessions.len().saturating_sub(1);
        self.picker = self.picker.map(|highlighted| highlighted.min(last));
    }

    fn refresh_stats(&mut self) {
        let outcomes: Vec<Outcome> = self.solves.iter().map(Solve::outcome).collect();
        self.stats = SessionStats::compute(&outcomes);

        // A solve from before cases were recorded can still be told by its
        // scramble.
        self.solve_cases = self
            .solves
            .iter()
            .map(|solve| cases::tagged(&solve.comment).or_else(|| cases::identify(&solve.scramble)))
            .collect();
        self.case_stats =
            CaseSet::ALL.map(|set| {
                let of_cases = self.solves.iter().zip(&self.solve_cases).filter_map(
                    |(solve, case)| match *case {
                        Some((of, number)) if of == set => Some((number, solve.outcome())),
                        _ => None,
                    },
                );
                cases::stats(set.cases().len(), of_cases)
            });
        self.f2l_stats = f2l::stats(&self.file, &self.solves);
        self.case_recognition = CaseSet::ALL.map(|set| {
            let mut times = vec![Vec::new(); set.cases().len()];
            for (solve, case) in self.solves.iter().zip(&self.solve_cases) {
                if let Some((of, number)) = *case
                    && of == set
                    && solve.penalty != Penalty::Dnf
                    && let Some(times) = times.get_mut(usize::from(number).wrapping_sub(1))
                    && let Some(time) = recognition::time_of(&self.file, solve)
                {
                    times.push(time);
                }
            }
            let mean = |times: &Vec<u64>| recognition::mean(times, cases::RECENT);
            times.iter().map(mean).collect()
        });
        self.case_memories =
            CaseSet::ALL.map(|set| {
                let of_cases = self.solves.iter().zip(&self.solve_cases).filter_map(
                    |(solve, case)| match *case {
                        Some((of, number)) if of == set => {
                            Some((number, solve.outcome(), solve.timestamp))
                        }
                        _ => None,
                    },
                );
                Memories::of(set.cases().len(), of_cases)
            });
        if self.scramble_choice.kind.case_set().is_some() {
            self.scrambles.adjust_kind(self.scramble_kind());
        }
    }
}

/// Letter keys do the same thing with shift or caps lock on.
fn lowercase(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
        other => other,
    }
}

fn unix_time() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scramble::Scrambler;
    use crate::timer::TimerState;
    use crossterm::event::ModifierKeyCode;
    use std::thread;
    use tempfile::TempDir;

    /// Numbers its scrambles, and names the OLL cases they are for.
    struct Numbered(u32, String);

    impl Scrambler for Numbered {
        fn next_scramble(&mut self) -> String {
            self.0 += 1;
            format!("{}scramble {}", self.1, self.0)
        }

        fn set_kind(&mut self, kind: &ScrambleKind) {
            self.1 = match kind {
                ScrambleKind::Random => String::new(),
                ScrambleKind::Cases(set, cases) => format!("{} {cases:?} ", set.name()),
            };
        }
    }

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn key(code: KeyCode, kind: KeyEventKind) -> Event {
        Event::Key(KeyEvent::new_with_kind(code, KeyModifiers::NONE, kind))
    }

    fn press(c: char) -> Event {
        key(KeyCode::Char(c), KeyEventKind::Press)
    }

    fn repeat(c: char) -> Event {
        key(KeyCode::Char(c), KeyEventKind::Repeat)
    }

    fn release(c: char) -> Event {
        key(KeyCode::Char(c), KeyEventKind::Release)
    }

    /// An app saving to a temporary directory, with its first scramble
    /// ("scramble 1") already on screen.
    struct Harness {
        app: App,
        dir: TempDir,
        /// The harness's notion of the current time.
        now: Instant,
    }

    impl Harness {
        fn new(key_releases_reported: bool) -> Self {
            Self::with_solves(key_releases_reported, &[])
        }

        fn with_solves(key_releases_reported: bool, solves: &[Solve]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let (mut file, _) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
            file.save(solves).unwrap();
            Self::open(dir, key_releases_reported)
        }

        /// An app opened on a solves file with these contents.
        fn with_file(contents: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("solves.txt"), contents).unwrap();
            Self::open(dir, true)
        }

        fn open(dir: TempDir, key_releases_reported: bool) -> Self {
            let scrambles = ScrambleQueue::spawn(|| Numbered(0, String::new()));
            Self::open_with(dir, key_releases_reported, scrambles)
        }

        /// An app whose every scramble is this one.
        fn scrambling(scramble: &str) -> Self {
            struct Always(String);
            impl Scrambler for Always {
                fn next_scramble(&mut self) -> String {
                    self.0.clone()
                }
            }
            let dir = tempfile::tempdir().unwrap();
            let scramble = scramble.to_owned();
            let scrambles = ScrambleQueue::spawn(move || Always(scramble));
            Self::open_with(dir, true, scrambles)
        }

        fn open_with(dir: TempDir, key_releases_reported: bool, scrambles: ScrambleQueue) -> Self {
            let (file, solves) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
            let app = App::new(file, solves, scrambles, ms(300), key_releases_reported);

            let mut harness = Self {
                app,
                dir,
                now: Instant::now(),
            };
            harness.wait_for_scramble();
            harness
        }

        /// The scramble thread runs in real time, so give it a moment.
        fn wait_for_scramble(&mut self) {
            while self.app.scramble.is_none() {
                thread::sleep(ms(1));
                self.app.tick(self.now);
            }
        }

        /// Moves time forward and ticks.
        fn advance(&mut self, by: Duration) {
            self.now += by;
            self.app.tick(self.now);
        }

        fn send(&mut self, event: Event) {
            self.app.handle_event(event, self.now);
        }

        /// A full solve in a terminal that reports key releases.
        fn solve(&mut self, time: Duration) {
            self.send(press(' '));
            self.advance(ms(400));
            self.send(release(' '));
            self.advance(time);
            self.send(press(' '));
            self.advance(ms(50));
            self.send(release(' '));
            self.wait_for_scramble();
        }

        /// The smart cube says where its pieces are, having been turned
        /// or not.
        fn cube(&mut self, cube: CubieCube, turned: bool) {
            let at = self.now;
            self.app.cube_update(Update::State { cube, turned, at });
        }

        /// The smart cube is turned from `from`, a turn every 100 ms.
        /// Returns where that leaves it.
        fn turn(&mut self, from: CubieCube, turns: &str) -> CubieCube {
            let mut cube = from;
            for turn in crate::oll::face_turns(turns) {
                self.advance(ms(100));
                cube = cube.apply_move(turn);
                self.cube(cube, true);
            }
            cube
        }

        fn saved(&self) -> Vec<Solve> {
            SolveFile::open(self.dir.path().join("solves.txt"))
                .unwrap()
                .1
        }

        fn times(&self) -> Vec<String> {
            self.app.solves.iter().map(Solve::display).collect()
        }

        fn type_text(&mut self, text: &str) {
            for c in text.chars() {
                self.send(press(c));
            }
        }

        fn enter(&mut self) {
            self.send(key(KeyCode::Enter, KeyEventKind::Press));
        }

        fn clear_input(&mut self) {
            self.send(Event::Key(KeyEvent::new(
                KeyCode::Char('u'),
                KeyModifiers::CONTROL,
            )));
        }

        /// Each session's name and number of solves, in the order they are
        /// listed, with a `*` on the current one.
        fn sessions(&self) -> Vec<String> {
            listing(&self.app.sessions)
        }

        /// The same, read back from the file.
        fn saved_sessions(&self) -> Vec<String> {
            let (file, _) = SolveFile::open(self.dir.path().join("solves.txt")).unwrap();
            listing(&file.sessions())
        }

        /// The name being asked for, if one is.
        fn name_prompt(&self) -> &NamePrompt {
            match &self.app.prompt {
                Some(Prompt::Name(name)) => name,
                other => panic!("expected a name prompt, not {other:?}"),
            }
        }
    }

    fn listing(sessions: &[SessionSummary]) -> Vec<String> {
        sessions
            .iter()
            .map(|session| {
                let current = if session.is_current { "*" } else { "" };
                format!("{current}{} ({})", session.name, session.solves)
            })
            .collect()
    }

    /// Two sessions whose solves were done turn about: "odd" at 10, 30 and
    /// 50 seconds past the epoch, and "even" at 20 and 40. Each solve took
    /// as many seconds as its timestamp.
    const TWO_SESSIONS: &str = concat!(
        r#"{"session1":[[[0,10000],"A","",10],[[0,30000],"A","",30],[[0,50000],"A","",50]],"#,
        r#""session2":[[[0,20000],"B","",20],[[0,40000],"B","",40]],"#,
        r#""properties":{"sessionN":2,"sessionData":"{"#,
        r#"\"1\":{\"name\":\"odd\",\"opt\":{},\"rank\":1},"#,
        r#"\"2\":{\"name\":\"even\",\"opt\":{},\"rank\":2}}"}}"#,
    );

    fn solve_of(time_ms: u64) -> Solve {
        Solve {
            time_ms,
            penalty: Penalty::None,
            scramble: "R U".to_owned(),
            comment: String::new(),
            timestamp: 1_795_000_000,
        }
    }

    #[test]
    fn holding_and_releasing_space_times_a_solve_and_records_it() {
        let mut h = Harness::new(true);

        h.send(press(' '));
        assert!(matches!(h.app.timer.state(), TimerState::Holding { .. }));
        h.advance(ms(350));
        assert_eq!(h.app.timer.state(), TimerState::Ready);
        h.send(release(' '));
        assert!(h.app.timer.is_running());

        h.advance(ms(12_340));
        h.send(press(' '));

        assert!(h.app.timer.is_idle());
        assert_eq!(h.times(), ["12.34"]);
        assert_eq!(h.app.solves[0].scramble, "scramble 1");
        assert!(h.app.solves[0].timestamp > 1_700_000_000);
        assert_eq!(h.saved(), h.app.solves);

        h.wait_for_scramble();
        assert_eq!(h.app.scramble.as_deref(), Some("scramble 2"));
    }

    #[test]
    fn tapping_space_does_not_start_the_timer() {
        let mut h = Harness::new(true);

        h.send(press(' '));
        h.advance(ms(100));
        h.send(release(' '));
        h.advance(ms(1000));

        assert!(h.app.timer.is_idle());
        assert_eq!(h.app.solves, []);
    }

    #[test]
    fn resting_on_space_after_stopping_does_not_arm_the_next_solve() {
        let mut h = Harness::new(true);
        h.send(press(' '));
        h.advance(ms(400));
        h.send(release(' '));
        h.advance(ms(5000));

        h.send(press(' '));
        for _ in 0..30 {
            h.advance(ms(30));
            h.send(repeat(' '));
        }
        assert!(h.app.timer.is_idle());
        h.send(release(' '));
        h.advance(ms(500));

        assert!(h.app.timer.is_idle());
        assert_eq!(h.times(), ["5.00"]);
    }

    #[test]
    fn any_key_stops_the_timer() {
        let mut h = Harness::new(true);
        h.send(press(' '));
        h.advance(ms(400));
        h.send(release(' '));
        h.advance(ms(8_000));

        h.send(press('q'));

        assert_eq!(h.times(), ["8.00"]);
        assert!(!h.app.should_quit);
    }

    #[test]
    fn the_timer_cannot_be_armed_before_a_scramble_is_ready() {
        let mut h = Harness::new(true);
        h.app.scramble = None;

        h.send(press(' '));
        h.now += ms(400);
        h.send(release(' '));

        assert!(h.app.timer.is_idle());
    }

    #[test]
    fn losing_focus_abandons_a_hold() {
        let mut h = Harness::new(true);
        h.send(press(' '));
        h.advance(ms(400));

        h.send(Event::FocusLost);
        h.send(release(' '));

        assert!(h.app.timer.is_idle());
    }

    #[test]
    fn works_in_terminals_that_only_report_presses() {
        let mut h = Harness::new(false);

        // Holding space: one press, then auto-repeat after the OS's delay.
        h.send(press(' '));
        h.advance(ms(225));
        h.send(press(' '));
        for _ in 0..10 {
            h.advance(ms(30));
            h.send(press(' '));
        }
        assert_eq!(h.app.timer.state(), TimerState::Ready);

        // Letting go: the repeats stop, and the start is backdated to
        // about when they did.
        let last_repeat = h.now;
        h.advance(ms(200));
        assert_eq!(
            h.app.timer.state(),
            TimerState::Running {
                started: last_repeat + ms(15)
            }
        );

        // Stopping with a tap, resting briefly on the key.
        h.now = last_repeat + ms(15) + ms(20_000);
        h.send(press(' '));
        assert_eq!(h.times(), ["20.00"]);
        h.advance(ms(1500));
        assert!(h.app.timer.is_idle());
        assert!(!h.app.is_active());
    }

    #[test]
    fn a_tap_does_nothing_in_terminals_that_only_report_presses() {
        let mut h = Harness::new(false);

        h.send(press(' '));
        h.advance(ms(600));
        assert!(h.app.timer.is_idle());
        h.advance(ms(600));

        assert!(h.app.timer.is_idle());
        assert!(!h.app.is_active());
    }

    #[test]
    fn penalties_toggle_on_the_selected_solve() {
        let mut h = Harness::new(true);
        h.solve(ms(10_000));
        h.solve(ms(11_000));

        h.send(press('2'));
        assert_eq!(h.times(), ["10.00", "13.00+"]);
        h.send(press('d'));
        assert_eq!(h.times(), ["10.00", "DNF"]);
        assert_eq!(h.saved()[1].penalty, Penalty::Dnf);
        h.send(press('d'));
        assert_eq!(h.times(), ["10.00", "11.00"]);

        h.send(press('j'));
        h.send(press('2'));
        assert_eq!(h.times(), ["12.00+", "11.00"]);
        assert_eq!(h.saved(), h.app.solves);
        assert_eq!(h.app.stats.best, Some(11_000));
    }

    #[test]
    fn deleting_asks_for_confirmation() {
        let mut h = Harness::with_solves(
            true,
            &[solve_of(10_000), solve_of(11_000), solve_of(12_000)],
        );

        h.send(press('x'));
        assert_eq!(h.app.prompt, Some(Prompt::Confirm(Confirm::DeleteSolve)));
        h.send(press('n'));
        assert_eq!(h.app.prompt, None);
        assert_eq!(h.times(), ["10.00", "11.00", "12.00"]);
        assert_eq!(
            h.app.scramble.as_deref(),
            Some("scramble 1"),
            "the key was consumed"
        );

        h.send(press('x'));
        h.send(press('y'));
        assert_eq!(h.times(), ["10.00", "11.00"]);
        assert_eq!(h.app.selected, 1);
        assert_eq!(h.saved(), h.app.solves);
        assert_eq!(h.app.stats.count, 2);
    }

    #[test]
    fn deleting_with_nothing_to_delete_is_a_no_op() {
        let mut h = Harness::new(true);

        h.send(press('x'));

        assert_eq!(h.app.prompt, None);
    }

    #[test]
    fn selection_moves_through_the_list_and_stops_at_the_ends() {
        let mut h = Harness::with_solves(
            true,
            &[solve_of(10_000), solve_of(11_000), solve_of(12_000)],
        );
        assert_eq!(h.app.selected, 2, "starts on the newest solve");

        h.send(press('k'));
        assert_eq!(h.app.selected, 2);
        h.send(key(KeyCode::Down, KeyEventKind::Press));
        h.send(key(KeyCode::Down, KeyEventKind::Repeat));
        h.send(press('j'));
        assert_eq!(h.app.selected, 0);
        h.send(key(KeyCode::Up, KeyEventKind::Press));
        assert_eq!(h.app.selected, 1);

        h.solve(ms(9_000));
        assert_eq!(h.app.selected, 3, "a new solve becomes the selection");
    }

    #[test]
    fn n_skips_to_another_scramble() {
        let mut h = Harness::new(true);

        h.send(press('n'));
        h.wait_for_scramble();

        assert_eq!(h.app.scramble.as_deref(), Some("scramble 2"));
    }

    #[test]
    fn a_failed_save_is_reported_and_the_solve_is_kept() {
        let mut h = Harness::new(true);
        std::fs::create_dir(h.dir.path().join("solves.txt.tmp")).unwrap();

        h.solve(ms(10_000));

        assert_eq!(h.times(), ["10.00"]);
        assert!(h.app.error.as_deref().unwrap().starts_with("Not saved: "));
    }

    #[test]
    fn quits_on_q_and_ctrl_c() {
        let mut h = Harness::new(true);
        h.send(press('q'));
        assert!(h.app.should_quit);

        let mut h = Harness::new(true);
        h.send(Event::Key(KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL,
        )));
        assert!(h.app.should_quit);
    }

    #[test]
    fn s_opens_the_session_picker_on_the_current_session() {
        let mut h = Harness::with_file(TWO_SESSIONS);
        assert_eq!(h.sessions(), ["*odd (3)", "even (2)"]);
        assert_eq!(h.app.picker, None);

        h.send(press('s'));
        assert_eq!(h.app.picker, Some(0));

        h.send(press('k'));
        assert_eq!(h.app.picker, Some(0), "stops at the top");
        h.send(press('j'));
        h.send(key(KeyCode::Down, KeyEventKind::Repeat));
        assert_eq!(h.app.picker, Some(1), "stops at the bottom");
        h.send(key(KeyCode::Up, KeyEventKind::Press));
        assert_eq!(h.app.picker, Some(0));
        assert_eq!(h.app.selected, 2, "the solve list stays where it was");

        h.send(key(KeyCode::Esc, KeyEventKind::Press));
        assert_eq!(h.app.picker, None);
    }

    #[test]
    fn q_closes_the_picker_rather_than_quitting() {
        let mut h = Harness::new(true);

        h.send(press('s'));
        h.send(press('q'));

        assert_eq!(h.app.picker, None);
        assert!(!h.app.should_quit);
    }

    #[test]
    fn enter_switches_to_the_highlighted_session() {
        let mut h = Harness::with_file(TWO_SESSIONS);

        h.send(press('s'));
        h.send(press('j'));
        h.enter();

        assert_eq!(h.app.picker, None);
        assert_eq!(h.sessions(), ["odd (3)", "*even (2)"]);
        assert_eq!(h.times(), ["20.00", "40.00"]);
        assert_eq!(h.app.selected, 1, "on its newest solve");
        assert_eq!(h.app.stats.count, 2);
        assert_eq!(h.saved_sessions(), h.sessions(), "and is where it reopens");

        h.solve(ms(9_000));
        assert_eq!(h.sessions(), ["odd (3)", "*even (3)"]);
        assert_eq!(h.saved(), h.app.solves);
    }

    #[test]
    fn n_in_the_picker_starts_a_new_session() {
        let mut h = Harness::with_solves(true, &[solve_of(10_000)]);

        h.send(press('s'));
        h.send(press('n'));
        assert_eq!(h.name_prompt().purpose, NameFor::NewSession);
        assert_eq!(h.name_prompt().input, "");
        h.type_text("One Handed");
        h.enter();

        assert_eq!(h.app.prompt, None);
        assert_eq!(h.app.picker, None, "ready to solve");
        assert_eq!(h.sessions(), ["zvtimer (1)", "*One Handed (0)"]);
        assert_eq!(h.app.solves, []);
        assert_eq!(h.app.stats.count, 0);
        assert_eq!(h.saved_sessions(), h.sessions());

        h.solve(ms(12_000));
        assert_eq!(h.sessions(), ["zvtimer (1)", "*One Handed (1)"]);
        assert_eq!(h.saved(), h.app.solves);
    }

    #[test]
    fn a_session_is_named_after_today_if_nothing_is_typed() {
        let mut h = Harness::new(true);

        h.send(press('s'));
        h.send(press('n'));
        let today = h.name_prompt().default.clone();
        h.enter();

        // 2026-12-08
        let shape: String = today
            .chars()
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .collect();
        assert_eq!(shape, "0000-00-00");
        assert_eq!(
            h.sessions(),
            ["zvtimer (0)".to_owned(), format!("*{today} (0)")]
        );

        // A second one that day gets a name of its own.
        h.send(press('s'));
        h.send(press('n'));
        assert_eq!(h.name_prompt().default, format!("{today} (2)"));
    }

    #[test]
    fn a_name_can_be_corrected_or_abandoned() {
        let mut h = Harness::new(true);
        h.send(press('s'));
        h.send(press('n'));

        h.type_text("abc");
        h.send(key(KeyCode::Backspace, KeyEventKind::Press));
        h.send(key(KeyCode::Backspace, KeyEventKind::Repeat));
        assert_eq!(h.name_prompt().input, "a");
        h.clear_input();
        assert_eq!(h.name_prompt().input, "");
        h.type_text(&"x".repeat(100));
        assert_eq!(h.name_prompt().input, "x".repeat(MAX_NAME_LENGTH));

        h.send(key(KeyCode::Esc, KeyEventKind::Press));
        assert_eq!(h.app.prompt, None);
        assert_eq!(h.app.picker, Some(0), "back in the picker");
        assert_eq!(h.sessions(), ["*zvtimer (0)"]);
    }

    #[test]
    fn space_does_not_arm_the_timer_under_the_picker_or_a_prompt() {
        let mut h = Harness::new(true);

        h.send(press('s'));
        h.send(press(' '));
        h.advance(ms(400));
        h.send(release(' '));
        h.advance(ms(100));
        assert!(h.app.timer.is_idle());

        h.send(press('n'));
        h.send(press(' '));
        h.advance(ms(400));
        h.send(release(' '));
        h.advance(ms(100));
        assert!(h.app.timer.is_idle());
        assert_eq!(h.name_prompt().input, " ");

        // And works again once they are out of the way.
        h.send(key(KeyCode::Esc, KeyEventKind::Press));
        h.send(key(KeyCode::Esc, KeyEventKind::Press));
        h.solve(ms(5_000));
        assert_eq!(h.times(), ["5.00"]);
    }

    #[test]
    fn m_merges_the_highlighted_session_into_the_current_one_by_time() {
        let mut h = Harness::with_file(TWO_SESSIONS);

        h.send(press('s'));
        h.send(press('j'));
        h.send(press('m'));
        assert!(matches!(
            h.app.prompt,
            Some(Prompt::Confirm(Confirm::MergeSession(_)))
        ));
        h.send(press('y'));

        assert_eq!(h.times(), ["10.00", "20.00", "30.00", "40.00", "50.00"]);
        assert_eq!(h.sessions(), ["*odd (5)"]);
        assert_eq!(h.app.picker, Some(0), "still open, on a row that exists");
        assert_eq!(h.app.selected, 4);
        assert_eq!(h.app.stats.count, 5);
        assert_eq!(h.saved(), h.app.solves);
        assert_eq!(h.saved_sessions(), h.sessions());
    }

    #[test]
    fn merging_needs_another_session_and_a_yes() {
        let mut h = Harness::with_file(TWO_SESSIONS);
        h.send(press('s'));

        h.send(press('m'));
        assert_eq!(h.app.prompt, None);
        assert!(h.app.error.as_deref().unwrap().contains("another session"));

        h.send(press('j'));
        h.send(press('m'));
        assert_eq!(h.app.error, None);
        h.send(press('n'));
        assert_eq!(h.app.prompt, None);
        assert_eq!(h.sessions(), ["*odd (3)", "even (2)"]);
        assert_eq!(h.times(), ["10.00", "30.00", "50.00"]);
    }

    #[test]
    fn p_splits_off_the_selected_solve_and_every_newer_one() {
        let solves = [10_000, 11_000, 12_000, 13_000, 14_000].map(solve_of);
        let mut h = Harness::with_solves(true, &solves);

        h.send(press('j'));
        h.send(press('j'));
        h.send(press('p'));
        assert_eq!(h.name_prompt().purpose, NameFor::Split);
        h.type_text("new cube");
        h.enter();

        assert_eq!(h.sessions(), ["zvtimer (2)", "*new cube (3)"]);
        assert_eq!(h.times(), ["12.00", "13.00", "14.00"]);
        assert_eq!(h.app.selected, 2);
        assert_eq!(h.app.stats.count, 3);
        assert_eq!(h.app.stats.best, Some(12_000));
        assert_eq!(h.saved(), h.app.solves);
        assert_eq!(h.saved_sessions(), h.sessions());

        // The older solves are still in the original.
        h.send(press('s'));
        h.send(press('k'));
        h.enter();
        assert_eq!(h.times(), ["10.00", "11.00"]);
    }

    #[test]
    fn splitting_needs_solves_on_both_sides_of_the_cut() {
        let mut h = Harness::with_solves(true, &[solve_of(10_000), solve_of(11_000)]);
        h.send(press('j'));
        h.send(press('p'));
        assert_eq!(h.app.prompt, None);
        assert!(h.app.error.as_deref().unwrap().contains("oldest solve"));

        let mut h = Harness::new(true);
        h.send(press('p'));
        assert_eq!(h.app.prompt, None);
        assert_eq!(h.app.error, None);
    }

    #[test]
    fn r_renames_the_highlighted_session() {
        let mut h = Harness::with_file(TWO_SESSIONS);

        h.send(press('s'));
        h.send(press('j'));
        h.send(press('r'));
        assert_eq!(h.name_prompt().input, "even", "starts from the name it has");
        h.type_text("s & more");
        h.enter();

        assert_eq!(h.sessions(), ["*odd (3)", "evens & more (2)"]);
        assert_eq!(h.app.picker, Some(1));
        assert_eq!(h.saved_sessions(), h.sessions());

        // Clearing the name leaves it as it was.
        h.send(press('r'));
        h.clear_input();
        h.enter();
        assert_eq!(h.sessions(), ["*odd (3)", "evens & more (2)"]);
    }

    #[test]
    fn x_in_the_picker_deletes_a_session_after_asking() {
        let mut h = Harness::with_file(TWO_SESSIONS);
        h.send(press('s'));
        h.send(press('j'));

        h.send(press('x'));
        assert!(matches!(
            h.app.prompt,
            Some(Prompt::Confirm(Confirm::DeleteSession(_)))
        ));
        h.send(press('n'));
        assert_eq!(h.sessions(), ["*odd (3)", "even (2)"]);

        h.send(press('x'));
        h.send(press('y'));
        assert_eq!(h.sessions(), ["*odd (3)"]);
        assert_eq!(h.app.picker, Some(0));
        assert_eq!(h.times(), ["10.00", "30.00", "50.00"]);
        assert_eq!(h.saved_sessions(), h.sessions());
    }

    #[test]
    fn deleting_the_current_session_moves_to_its_neighbour() {
        let mut h = Harness::with_file(TWO_SESSIONS);

        h.send(press('s'));
        h.send(press('x'));
        h.send(press('y'));

        assert_eq!(h.sessions(), ["*even (2)"]);
        assert_eq!(h.times(), ["20.00", "40.00"]);
        assert_eq!(h.app.stats.count, 2);
        assert_eq!(h.saved(), h.app.solves);
        assert_eq!(h.saved_sessions(), h.sessions());
    }

    #[test]
    fn the_only_session_cannot_be_deleted() {
        let mut h = Harness::with_solves(true, &[solve_of(10_000)]);

        h.send(press('s'));
        h.send(press('x'));

        assert_eq!(h.app.prompt, None);
        assert!(h.app.error.as_deref().unwrap().contains("only session"));
        assert_eq!(h.sessions(), ["*zvtimer (1)"]);
    }

    #[test]
    fn a_session_that_cannot_be_read_is_left_alone() {
        let mut h =
            Harness::with_file(r#"{"session1":[[[0,1000],"R","",1]],"session2":[["nope"]]}"#);
        h.send(press('s'));
        h.send(press('j'));

        h.enter();
        let error = h.app.error.as_deref().unwrap();
        assert!(error.starts_with("Can't open that session: solve 1 in session2"));
        assert_eq!(h.app.picker, Some(1));

        h.send(press('m'));
        h.send(press('y'));
        let error = h.app.error.as_deref().unwrap();
        assert!(error.starts_with("Not merged: solve 1 in session2"));

        assert_eq!(h.sessions(), ["*zvtimer (1)", "2 (1)"]);
        assert_eq!(h.times(), ["1.00"]);
    }

    /// The OLL choice a harness's app has, as its type and cases.
    fn choice(h: &Harness) -> (ScrambleType, Vec<u8>) {
        let choice = &h.app.scramble_choice;
        (choice.kind, choice.oll_cases.clone())
    }

    fn menu(h: &Harness) -> &ScrambleMenu {
        h.app.scramble_menu.as_ref().expect("the menu is open")
    }

    fn next_scramble(h: &mut Harness) -> String {
        h.app.scramble = None;
        h.wait_for_scramble();
        h.app.scramble.clone().unwrap()
    }

    #[test]
    fn t_chooses_oll_cases_to_scramble_for() {
        let mut h = Harness::new(true);
        assert_eq!(h.app.scramble.as_deref(), Some("scramble 1"));

        // On the OLL tab, choose the first case, and the third.
        h.send(press('t'));
        assert_eq!(menu(&h).tab, ScrambleType::Cube);
        h.send(press('l'));
        assert_eq!(menu(&h).tab, ScrambleType::Oll);
        assert_eq!(menu(&h).list(CaseSet::Oll).highlighted, 0);
        h.send(press(' '));
        h.send(release(' '));
        h.send(press('j'));
        h.send(repeat('j'));
        h.send(press(' '));
        assert_eq!(menu(&h).choice().oll_cases, [1, 3]);
        assert_eq!(choice(&h), (ScrambleType::Cube, vec![]), "not yet accepted");
        assert_eq!(h.app.timer.state(), TimerState::Idle);

        h.enter();
        assert!(h.app.scramble_menu.is_none());
        assert_eq!(choice(&h), (ScrambleType::Oll, vec![1, 3]));
        let scramble = next_scramble(&mut h);
        assert!(
            scramble.starts_with("OLL [(1, 100), (3, 100)] scramble "),
            "{scramble}"
        );

        // The menu reopens on the OLL tab and its first chosen case. The
        // other tab goes back to scrambling the whole cube, and the cases
        // are kept for next time.
        h.send(press('t'));
        assert_eq!(menu(&h).tab, ScrambleType::Oll);
        assert_eq!(menu(&h).list(CaseSet::Oll).highlighted, 0);
        h.send(press('h'));
        h.send(press('t'));
        assert_eq!(choice(&h), (ScrambleType::Cube, vec![1, 3]));
        let scramble = next_scramble(&mut h);
        assert!(scramble.starts_with("scramble "), "{scramble}");
    }

    #[test]
    fn oll_with_no_cases_chosen_is_every_case() {
        let mut h = Harness::new(true);

        h.send(press('t'));
        h.send(key(KeyCode::Tab, KeyEventKind::Press));
        h.enter();

        assert_eq!(choice(&h), (ScrambleType::Oll, vec![]));
        let scramble = next_scramble(&mut h);
        assert!(
            scramble.starts_with("OLL [(1, 100), (2, 100), "),
            "{scramble}"
        );
        assert!(scramble.contains("(57, 100)] scramble "), "{scramble}");
    }

    #[test]
    fn the_keys_for_cases_do_nothing_on_the_other_tab() {
        let mut h = Harness::new(true);

        h.send(press('t'));
        h.send(press('a'));
        h.send(press(' '));
        h.send(press('5'));

        assert_eq!(menu(&h).choice(), ScrambleChoice::default());
        assert_eq!(menu(&h).list(CaseSet::Oll).highlighted, 0);
    }

    #[test]
    fn the_scramble_choice_is_kept_with_the_session() {
        let mut h = Harness::new(true);
        h.send(press('t'));
        h.send(press('l'));
        h.type_text("27 ");
        h.enter();
        assert_eq!(choice(&h), (ScrambleType::Oll, vec![27]));

        // A new session starts out the same, and can then differ.
        h.send(press('s'));
        h.send(press('n'));
        h.type_text("full solves");
        h.enter();
        assert_eq!(choice(&h), (ScrambleType::Oll, vec![27]));
        h.send(press('t'));
        h.send(press('h'));
        h.enter();
        assert_eq!(choice(&h), (ScrambleType::Cube, vec![27]));
        let scramble = next_scramble(&mut h);
        assert!(scramble.starts_with("scramble "), "{scramble}");

        // Going back to the first session goes back to its scrambles.
        h.send(press('s'));
        h.send(press('k'));
        h.enter();
        assert_eq!(choice(&h), (ScrambleType::Oll, vec![27]));
        let scramble = next_scramble(&mut h);
        assert!(
            scramble.starts_with("OLL [(27, 100)] scramble "),
            "{scramble}"
        );

        // And it is all still so after quitting and starting again.
        let Harness { app, dir, .. } = h;
        drop(app);
        let mut h = Harness::open(dir, true);
        assert_eq!(choice(&h), (ScrambleType::Oll, vec![27]));
        let scramble = next_scramble(&mut h);
        assert!(
            scramble.starts_with("OLL [(27, 100)] scramble "),
            "{scramble}"
        );
    }

    #[test]
    fn pll_cases_are_practised_as_oll_cases_are() {
        let mut h = Harness::new(true);

        // On the PLL tab, choose the first case, and the sixteenth, T.
        for key in "tll 16 ".chars() {
            h.send(press(key));
        }
        assert_eq!(menu(&h).tab, ScrambleType::Pll);
        assert_eq!(menu(&h).list(CaseSet::Pll).highlighted, 15);
        h.enter();
        assert_eq!(h.app.scramble_choice.kind, ScrambleType::Pll);
        assert_eq!(h.app.scramble_choice.pll_cases, [1, 16]);
        assert_eq!(h.app.scramble_choice.oll_cases, [0u8; 0]);
        let scramble = next_scramble(&mut h);
        assert!(
            scramble.starts_with("PLL [(1, 100), (16, 100)] scramble "),
            "{scramble}"
        );

        // A T perm, which undoes itself, and then an Aa perm twice as slow.
        h.app.scramble = Some("R U R' U' R' F R2 U' R' U' R U R' F' U".to_owned());
        h.solve(ms(2000));
        h.app.scramble = Some("R2 B2 R F R' B2 R F' R".to_owned());
        h.solve(ms(4000));

        let comments: Vec<String> = h.saved().into_iter().map(|s| s.comment).collect();
        assert_eq!(comments, ["PLL T", "PLL Aa"]);
        let pll = |number| Some((CaseSet::Pll, number));
        assert_eq!(h.app.solve_cases, [pll(16), pll(1)]);
        assert_eq!(h.app.case_stats(CaseSet::Pll)[15].best, Some(2000));
        assert_eq!(h.app.case_stats(CaseSet::Oll)[15].solves, 0);
        // Four times as likely for it, and both a sixteenth as heavy for
        // having only just been solved.
        let later: Vec<String> = (0..10).map(|_| next_scramble(&mut h)).collect();
        assert!(later[9].starts_with("PLL [(1, 25), (16, 6)] "), "{later:?}");

        // The cases are kept apart from the OLL ones, and for next time.
        h.send(press('t'));
        h.send(press('h'));
        h.enter();
        assert_eq!(h.app.scramble_choice.kind, ScrambleType::Oll);
        assert_eq!(h.app.scramble_choice.pll_cases, [1, 16]);
        let scramble = next_scramble(&mut h);
        assert!(scramble.starts_with("OLL [(1, 100), "), "{scramble}");
    }

    #[test]
    fn a_solve_of_an_oll_case_is_tagged_with_it() {
        let mut h = Harness::new(true);

        h.solve(ms(5000));
        // Sune, then antisune twice.
        for (scramble, time) in [
            ("R U2 R' U' R U' R'", 2000),
            ("U R U R' U R U2 R'", 3000),
            ("R U R' U R U2 R' U2", 5000),
        ] {
            h.app.scramble = Some(scramble.to_owned());
            h.solve(ms(time));
        }

        let comments: Vec<String> = h.saved().into_iter().map(|s| s.comment).collect();
        assert_eq!(comments, ["", "OLL 27", "OLL 26", "OLL 26"]);
        let oll = |number| Some((CaseSet::Oll, number));
        assert_eq!(h.app.solve_cases, [None, oll(27), oll(26), oll(26)]);
        let stats_of = |solves, mean, best| CaseStats {
            solves,
            dnfs: 0,
            mean,
            recent: mean,
            form: mean,
            best,
        };
        assert_eq!(
            h.app.case_stats(CaseSet::Oll)[26],
            stats_of(1, Some(2000), Some(2000))
        );
        assert_eq!(
            h.app.case_stats(CaseSet::Oll)[25],
            stats_of(2, Some(4000), Some(3000))
        );
        assert_eq!(h.app.case_stats(CaseSet::Oll)[0], CaseStats::default());
    }

    #[test]
    fn a_solve_from_before_cases_were_recorded_is_told_by_its_scramble() {
        let untagged = Solve {
            scramble: "R U2 R' U' R U' R'".to_owned(),
            ..solve_of(2500)
        };
        let h = Harness::with_solves(true, &[solve_of(9000), untagged]);

        assert_eq!(h.app.solve_cases, [None, Some((CaseSet::Oll, 27))]);
        assert_eq!(h.app.case_stats(CaseSet::Oll)[26].mean, Some(2500));
    }

    #[test]
    fn slower_oll_cases_are_asked_for_more_often() {
        let mut h = Harness::new(true);
        h.app.scramble = Some("R U2 R' U' R U' R'".to_owned());
        h.solve(ms(2000));

        // Choose 26 and 27. Only 27 has been timed, so they are taken to
        // be as slow as each other, but 27 has only just been solved and
        // 26 never has.
        h.send(press('t'));
        h.send(press('l'));
        h.type_text("26 27 ");
        h.enter();
        let scramble = next_scramble(&mut h);
        assert!(
            scramble.starts_with("OLL [(26, 100), (27, 6)] "),
            "{scramble}"
        );

        // An antisune that takes twice as long as the sune did. The
        // scrambles already generated are used up first.
        h.app.scramble = Some("U R U R' U R U2 R'".to_owned());
        h.solve(ms(4000));
        let later: Vec<String> = (0..10).map(|_| next_scramble(&mut h)).collect();
        assert!(
            later[9].starts_with("OLL [(26, 25), (27, 6)] "),
            "{later:?}"
        );

        // Deleting it leaves 26 untimed again.
        h.send(press('x'));
        h.send(press('y'));
        let later: Vec<String> = (0..10).map(|_| next_scramble(&mut h)).collect();
        assert!(
            later[9].starts_with("OLL [(26, 100), (27, 6)] "),
            "{later:?}"
        );
    }

    #[test]
    fn escape_leaves_the_scramble_choice_as_it_was() {
        let mut h = Harness::new(true);

        h.send(press('t'));
        h.send(press('l'));
        h.send(press('a'));
        assert_eq!(menu(&h).choice().oll_cases.len(), 57);
        h.send(key(KeyCode::Esc, KeyEventKind::Press));

        assert!(h.app.scramble_menu.is_none());
        assert_eq!(choice(&h), (ScrambleType::Cube, vec![]));
        assert_eq!(h.app.scramble.as_deref(), Some("scramble 1"));
        assert!(!h.app.should_quit);
    }

    #[test]
    fn typing_a_number_jumps_to_that_oll_case() {
        let mut h = Harness::new(true);
        let highlighted = |h: &Harness| menu(h).list(CaseSet::Oll).highlighted + 1;

        h.send(press('t'));
        h.send(press('l'));
        h.send(press('2'));
        assert_eq!(highlighted(&h), 2);
        h.send(press('7'));
        assert_eq!(highlighted(&h), 27);
        // There is no case 273, so this starts another number.
        h.send(press('3'));
        assert_eq!(highlighted(&h), 3);
        h.send(press('6'));
        assert_eq!(highlighted(&h), 36);
        // Nor a case 360 or a case 0.
        h.send(press('0'));
        assert_eq!(highlighted(&h), 36);
        // Moving ends the number.
        h.send(press('5'));
        h.send(press('k'));
        h.send(press('5'));
        assert_eq!(highlighted(&h), 5);

        h.send(key(KeyCode::End, KeyEventKind::Press));
        h.send(press('j'));
        assert_eq!(highlighted(&h), 57);
        h.send(key(KeyCode::Home, KeyEventKind::Press));
        h.send(press('k'));
        assert_eq!(highlighted(&h), 1);
    }

    #[test]
    fn shift_on_its_own_does_not_answer_a_yes_or_no_question() {
        let mut h = Harness::with_solves(true, &[solve_of(10_000), solve_of(11_000)]);

        h.send(press('x'));
        h.send(key(
            KeyCode::Modifier(ModifierKeyCode::LeftShift),
            KeyEventKind::Press,
        ));
        assert_eq!(h.app.prompt, Some(Prompt::Confirm(Confirm::DeleteSolve)));
        h.send(press('Y'));

        assert_eq!(h.times(), ["10.00"]);
    }

    /// A scramble to the T perm, and an algorithm for it and one for
    /// another case.
    fn t_scramble() -> String {
        let case = CaseSet::Pll.labelled("T").unwrap();
        let turns: Vec<String> = case.setup.iter().map(ToString::to_string).collect();
        turns.join(" ")
    }
    const T_PERM: &str = "R U R' U' R' F R2 U' R' U' R U R' F'";
    const SUNE: &str = "R U R' U R U2 R'";

    /// An app that only scrambles to the T perm, following a smart cube
    /// that is solved.
    fn following_a_cube() -> (Harness, CubieCube) {
        let mut h = Harness::scrambling(&t_scramble());
        assert_eq!(h.app.pattern(), None, "there is no cube yet");
        let cube = CubieCube::default();
        h.cube(cube, false);
        (h, cube)
    }

    /// Holds space and lets go, which brings a case up for the smart cube
    /// and starts the clock.
    fn show_case(h: &mut Harness) {
        h.send(press(' '));
        h.advance(ms(400));
        h.send(release(' '));
        assert!(h.app.timer.is_running());
    }

    #[test]
    fn a_case_on_a_smart_cube_is_timed_from_when_it_is_shown() {
        let (mut h, cube) = following_a_cube();
        let (case, _) = h.app.pattern().expect("the scramble is of a case");
        assert_eq!(cases::tag(case), "PLL T");
        assert_eq!(h.app.pattern_now(), None, "it isn't shown yet");

        // Turning the cube doesn't start the clock.
        let cube = h.turn(cube, "U U'");
        assert!(h.app.timer.is_idle());

        // Half a second to tell which case it is, then fourteen turns
        // 100 ms apart.
        show_case(&mut h);
        assert!(h.app.pattern_now().is_some());
        h.advance(ms(400));
        let cube = h.turn(cube, T_PERM);

        assert!(h.app.timer.is_idle(), "the cube stopped the clock");
        assert_eq!(h.times(), ["1.80"]);
        assert_eq!(h.app.solves[0].comment, "PLL T");
        assert_eq!(h.app.solves[0].scramble, t_scramble());
        assert_eq!(h.saved(), h.app.solves);
        // The cube isn't solved, and needn't be.
        assert_ne!(cube, CubieCube::default());
    }

    #[test]
    fn a_case_is_recognised_by_the_smart_cubes_first_turn() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        h.advance(ms(400));
        h.turn(cube, T_PERM);
        h.wait_for_scramble();

        // Half a second passed before the first of the turns.
        let time_of = |h: &Harness, solve| recognition::time_of(h.app.file(), &h.app.solves[solve]);
        assert_eq!(time_of(&h, 0), Some(500));
        assert_eq!(
            recognition::summary(h.app.file(), &h.app.solves),
            ["recognition 0.50 · execution 1.30"]
        );
        let (file, solves) = SolveFile::open(h.dir.path().join("solves.txt")).unwrap();
        assert_eq!(recognition::time_of(&file, &solves[0]), Some(500));

        let t = usize::from(CaseSet::Pll.labelled("T").unwrap().number) - 1;
        assert_eq!(h.app.case_recognition(CaseSet::Pll)[t], Some(500));
    }

    #[test]
    fn a_solve_without_a_smart_cube_has_no_recognition_time() {
        let mut h = Harness::scrambling(&t_scramble());
        h.send(press(' '));
        h.advance(ms(400));
        h.send(release(' '));
        h.advance(ms(900));
        h.send(press(' '));

        assert_eq!(h.times(), ["0.90"]);
        assert_eq!(recognition::time_of(h.app.file(), &h.app.solves[0]), None);
        assert!(
            h.app
                .case_recognition(CaseSet::Pll)
                .iter()
                .all(Option::is_none)
        );
    }

    #[test]
    fn the_next_case_comes_up_by_itself() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        let cube = h.turn(cube, T_PERM);
        h.wait_for_scramble();
        assert!(h.app.cube_next_pending());

        // Lining up the top layer meanwhile changes nothing.
        let cube = h.turn(cube, "U");
        assert!(h.app.timer.is_idle());
        h.advance(ms(1400));
        assert!(
            h.app.timer.is_running(),
            "a second and a half after the last"
        );

        // Done from wherever the last case left the cube.
        h.advance(ms(300));
        h.turn(cube, &format!("U {T_PERM}"));
        assert_eq!(h.times(), ["1.40", "1.80"]);
    }

    #[test]
    fn a_key_stops_cases_coming_up() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        h.turn(cube, T_PERM);
        h.wait_for_scramble();

        h.send(press('j'));
        assert!(!h.app.cube_next_pending());
        h.advance(ms(5000));
        assert!(h.app.timer.is_idle());
    }

    #[test]
    fn a_case_nobody_turns_the_cube_for_is_thrown_away() {
        let (mut h, _) = following_a_cube();
        show_case(&mut h);
        h.advance(ms(19_000));
        assert!(h.app.timer.is_running());

        h.advance(ms(1_000));
        assert!(h.app.timer.is_idle());
        assert_eq!(h.times(), [] as [&str; 0]);
        assert!(!h.app.cube_next_pending());
    }

    #[test]
    fn a_case_can_be_done_holding_the_smart_cube_any_way_up() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        h.turn(cube, &format!("x2 y {T_PERM}"));
        assert_eq!(h.times(), ["1.40"]);
    }

    #[test]
    fn the_picture_of_a_case_follows_the_smart_cube() {
        let (mut h, cube) = following_a_cube();
        let (_, case) = h.app.pattern().unwrap();
        show_case(&mut h);
        assert_eq!(h.app.pattern_now().unwrap().1, case);

        // The cube is held yellow up and green in front, so what it feels
        // as its bottom and its left are the case's top and right.
        let cube = h.turn(cube, "z2 U R");
        let turns = crate::oll::face_turns("U R");
        assert_eq!(h.app.pattern_now().unwrap().1, case.apply_moves(&turns));
        h.send(key(KeyCode::Esc, KeyEventKind::Press));
        let cube = h.turn(cube, "z2 R' U'");

        // Held another way, the picture is wrong until a case has been
        // solved that way, which shows how the cube is held.
        show_case(&mut h);
        let cube = h.turn(cube, T_PERM);
        h.wait_for_scramble();
        h.advance(ms(1500));
        h.turn(cube, "U R");
        assert_eq!(h.app.pattern_now().unwrap().1, case.apply_moves(&turns));
    }

    #[test]
    fn the_wrong_algorithm_on_a_smart_cube_is_a_dnf_once_it_is_left() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        h.turn(cube, SUNE);
        assert!(h.app.timer.is_running(), "there may be more to come");

        h.advance(ms(1900));
        assert!(h.app.timer.is_running());
        h.advance(ms(100));
        assert!(h.app.timer.is_idle());
        // Timed to the last turn, not to when it was given up on.
        assert_eq!(h.times(), ["DNF"]);
        assert_eq!(h.app.solves[0].time_ms, 700);
        assert!(h.app.cube_next_pending(), "and on to the next");
    }

    #[test]
    fn a_pause_before_an_algorithm_is_begun_is_not_a_dnf() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        let cube = h.turn(cube, "U");
        h.advance(ms(5000));
        assert!(h.app.timer.is_running());

        h.turn(cube, T_PERM);
        assert_eq!(h.times(), ["6.50"]);
    }

    #[test]
    fn stopping_a_smart_cube_solve_by_hand_is_giving_up() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        h.turn(cube, "R U R'");
        h.advance(ms(700));
        h.send(press('a'));

        assert_eq!(h.times(), ["DNF"]);
        assert_eq!(h.app.solves[0].time_ms, 1000);
        assert!(!h.app.cube_next_pending());
    }

    #[test]
    fn escape_throws_a_smart_cube_solve_away() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        h.turn(cube, "R U R'");
        h.send(key(KeyCode::Esc, KeyEventKind::Press));

        assert!(h.app.timer.is_idle());
        assert_eq!(h.times(), [] as [&str; 0]);
        assert!(h.app.scramble.is_some(), "the case is still to be done");
    }

    #[test]
    fn the_next_case_waits_for_the_smart_cube_to_be_put_right() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        // The algorithm, and then a slip that takes a pair out.
        let cube = h.turn(cube, T_PERM);
        h.wait_for_scramble();
        let cube = h.turn(cube, "R U R'");
        assert!(!h.app.cube_ready());

        h.advance(ms(5000));
        assert!(h.app.timer.is_idle());
        h.turn(cube, "R U' R'");
        h.advance(ms(10));
        assert!(h.app.timer.is_running());
    }

    #[test]
    fn a_whole_solve_on_a_smart_cube_starts_once_it_is_scrambled() {
        let mut h = Harness::scrambling("R U2 F' L D B2");
        let cube = CubieCube::default();
        h.cube(cube, false);
        assert_eq!(h.app.pattern(), None, "the scramble is of the whole cube");
        assert!(!h.app.cube_ready());

        let done = |turns, half| Some(judge::Progress::Done { turns, half });
        assert_eq!(h.app.scramble_progress(), done(0, false));
        let cube = h.turn(cube, "R U");
        assert_eq!(h.app.scramble_progress(), done(1, true));
        let cube = h.turn(cube, "U B");
        assert_eq!(h.app.scramble_progress(), Some(judge::Progress::Off));
        let cube = h.turn(cube, "B' F' L D B2");
        assert_eq!(h.app.scramble_progress(), done(6, false));
        assert!(h.app.timer.is_idle(), "scrambling isn't solving");
        assert!(h.app.cube_ready());

        h.advance(ms(3000));
        h.turn(cube, "B2 D' L' F U2 R'");
        assert_eq!(h.times(), ["0.50"]);
    }

    #[test]
    fn a_whole_solve_on_a_smart_cube_is_timed_in_stages() {
        // A turn of the bottom away from having only the last layer to do.
        let scramble = format!("{SUNE} D");
        let mut h = Harness::scrambling(&scramble);
        let cube = CubieCube::default();
        h.cube(cube, false);
        let cube = h.turn(cube, &scramble);
        h.advance(ms(3000));

        // The first turn finishes the first two layers, cross and all.
        let cube = h.turn(cube, "D' R U2 R'");
        assert_eq!(
            h.app.stages.running_hint().as_deref(),
            Some("cross 0.00 · F2L 0.00 · OLL…")
        );
        // With one turn to go, all that is left is a layer to line up.
        h.turn(cube, "U' R U' R'");

        assert_eq!(h.times(), ["0.70"]);
        let stages = Some([0, 0, 600, 100]);
        assert_eq!(stages::times_of(h.app.file(), &h.app.solves[0]), stages);
        let pairs = Some([0, 0, 0, 0]);
        assert_eq!(stages::pair_times_of(h.app.file(), &h.app.solves[0]), pairs);
        let (file, solves) = SolveFile::open(h.dir.path().join("solves.txt")).unwrap();
        assert_eq!(stages::times_of(&file, &solves[0]), stages);
    }

    #[test]
    fn the_pairs_of_a_whole_solve_on_a_smart_cube_are_timed() {
        // Two pairs out, with the cross done.
        let scramble = "L' U L U' R U' R'";
        let mut h = Harness::scrambling(scramble);
        let cube = CubieCube::default();
        h.cube(cube, false);
        let cube = h.turn(cube, scramble);
        assert_eq!(judge::pairs_done(&cube), 2);
        h.advance(ms(3000));

        // Three turns put one pair back, and four more the other.
        let cube = h.turn(cube, "R U R'");
        assert_eq!(
            h.app.stages.running_hint().as_deref(),
            Some("cross 0.00 · F2L 3/4…")
        );
        h.turn(cube, "U L' U' L");

        assert_eq!(h.times(), ["0.60"]);
        let solve = &h.app.solves[0];
        assert_eq!(
            stages::times_of(h.app.file(), solve),
            Some([0, 500, 0, 100])
        );
        assert_eq!(
            stages::pair_times_of(h.app.file(), solve),
            // With a turn to go, the last pair is in but for lining up.
            Some([0, 0, 200, 300])
        );

        // Each of the two was a pair joined on top.
        let pairs = f2l::pairs_of(h.app.file(), solve).unwrap();
        let went: Vec<_> = pairs
            .iter()
            .map(|pair| (f2l::label(pair.case), pair.ms, pair.look_ms, pair.turns))
            .collect();
        let went: Vec<_> = went
            .iter()
            .map(|(label, ms, look, turns)| (label.as_str(), *ms, *look, *turns))
            .collect();
        assert_eq!(
            went,
            [
                ("white right · edge back, F up", 200, 0, 3),
                ("white front · edge left, R up", 400, 100, 4),
            ]
        );
        assert_eq!(
            h.app
                .f2l_stats()
                .iter()
                .map(|stats| stats.count)
                .sum::<u64>(),
            2
        );
    }

    #[test]
    fn a_case_or_a_solve_given_up_on_has_no_stages() {
        let (mut h, cube) = following_a_cube();
        show_case(&mut h);
        h.turn(cube, T_PERM);
        assert_eq!(stages::times_of(h.app.file(), &h.app.solves[0]), None);

        let mut h = Harness::scrambling("R U2 F' L D B2");
        let cube = h.turn(CubieCube::default(), "");
        h.cube(cube, false);
        let cube = h.turn(cube, "R U2 F' L D B2");
        h.advance(ms(3000));
        h.turn(cube, "B2 D'");
        h.send(press('a'));
        assert_eq!(h.times(), ["DNF"]);
        assert_eq!(stages::times_of(h.app.file(), &h.app.solves[0]), None);
    }

    #[test]
    fn losing_the_smart_cube_goes_back_to_scrambles() {
        let (mut h, _) = following_a_cube();
        h.app
            .cube_update(Update::Status(Status::Lost("the cube disconnected".into())));

        assert!(!h.app.cube_live());
        assert_eq!(h.app.pattern(), None);
        assert_eq!(
            h.app.cube_status,
            Some(Status::Lost("the cube disconnected".into()))
        );
    }
}
