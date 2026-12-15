//! Reads and writes solves in csTimer's export format, so the solves file can
//! be imported into csTimer and a csTimer export can be opened here.
//!
//! The file is one JSON object on a single line:
//!
//! ```json
//! {
//!   "session1": [[[penalty, time_ms], "scramble", "comment", unix_time], ...],
//!   "session2": [...],
//!   "properties": {
//!     "sessionN": 2,
//!     "session": 1,
//!     "sessionData": "{\"1\":{\"name\":..,\"opt\":{},\"rank\":1,\"date\":[..],\"stat\":[..]},\"2\":{..}}",
//!     ...
//!   }
//! }
//! ```
//!
//! `penalty` is 0, 2000 for a +2, or -1 for a DNF. `sessionN` is the highest
//! session id and `session` the id of the current session. `sessionData` is
//! JSON encoded as a string inside the JSON, and a session's `rank` in it is
//! the session's place in the list of sessions.
//!
//! Sessions that aren't modified, and csTimer's settings, are written back
//! untouched. The exception is extra per-solve data csTimer can attach, such
//! as multi-phase splits, which is dropped from a session when its solves are
//! rewritten.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::cases::CaseSet;
use crate::scramble::{ScrambleChoice, ScrambleType};
use crate::solve::{Outcome, Penalty, Solve};

const PROPERTIES: &str = "properties";
/// The name of the session a new file starts with.
const FIRST_SESSION_NAME: &str = "zvtimer";
/// How many sessions csTimer takes a file to have when it doesn't say.
const DEFAULT_SESSION_COUNT: u64 = 15;
/// Where a session's entry says what its scrambles are of, in its `opt`,
/// and what csTimer calls its own OLL and PLL scrambles there.
const SCRAMBLE_TYPE: &str = "scrType";
const OLL_SCRAMBLES: &str = "oll";
const PLL_SCRAMBLES: &str = "pll";
/// Where a session's `opt` lists the OLL cases chosen for it. csTimer has
/// nothing like it for a session, so the name is our own.
const OLL_CASES: &str = "zvtimerOllCases";
/// The same for the PLL cases, which are listed by their letters.
const PLL_CASES: &str = "zvtimerPllCases";
const PENALTY_PLUS_TWO: i64 = 2000;
const PENALTY_DNF: i64 = -1;

/// Identifies a session within a file: the 2 of `session2`.
///
/// Deleting a session can give another session its id, so don't hold on to
/// one across a delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SessionId(u32);

impl SessionId {
    const FIRST: Self = Self(1);

    /// Reads an id the way csTimer writes one: a whole number from 1 up,
    /// without padding.
    fn parse(text: &str) -> Option<Self> {
        let id: u32 = text.parse().ok()?;
        (id >= 1 && id.to_string() == text).then_some(Self(id))
    }

    /// The key of the session's solves in the file.
    fn solves_key(self) -> String {
        format!("session{}", self.0)
    }

    /// The key of the session's entry in `sessionData`.
    fn data_key(self) -> String {
        self.0.to_string()
    }
}

/// What there is to know about a session without reading its solves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: SessionId,
    pub name: String,
    pub solves: usize,
    /// Unix time of the newest solve, if there is one and it has a time.
    pub last_solve: Option<i64>,
    pub is_current: bool,
}

/// A solves file and the sessions in it, one of which is the current
/// session.
///
/// Everything that changes sessions does so in memory. Nothing reaches the
/// disk until `save` or `write` is called, which writes the whole file at
/// once.
pub struct SolveFile {
    path: PathBuf,
    /// The whole file as last read, so content we don't understand survives
    /// a save. Its `sessionData` is only brought up to date when writing.
    document: Map<String, Value>,
    /// `properties.sessionData`, decoded: csTimer's entry for each session,
    /// keyed by id.
    session_data: Map<String, Value>,
    current: SessionId,
}

impl SolveFile {
    /// Opens the file at `path`, returning it along with the solves of its
    /// current session. A missing or empty file is one empty session.
    pub fn open(path: impl Into<PathBuf>) -> Result<(Self, Vec<Solve>)> {
        let path = path.into();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
            Err(err) => {
                return Err(err).with_context(|| format!("could not read {}", path.display()));
            }
        };

        let document: Map<String, Value> = if text.trim().is_empty() {
            Map::new()
        } else {
            serde_json::from_str(&text)
                .with_context(|| format!("{} is not a csTimer solves file", path.display()))?
        };
        let session_data = document
            .get(PROPERTIES)
            .and_then(|properties| properties.get("sessionData"))
            .and_then(Value::as_str)
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();

        let mut file = Self {
            path,
            document,
            session_data,
            current: SessionId::FIRST,
        };
        // Start where csTimer would: in the session it was last in, which is
        // the first unless the file says otherwise.
        let ids = file.ids();
        let last_used = file
            .property("session")
            .and_then(Value::as_u64)
            .unwrap_or(1);
        file.current = ids
            .iter()
            .copied()
            .find(|id| u64::from(id.0) == last_used)
            .unwrap_or(ids[0]);

        let solves = file.solves(file.current)?;
        Ok((file, solves))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn current(&self) -> SessionId {
        self.current
    }

    /// Every session in the file, in the order they are listed.
    pub fn sessions(&self) -> Vec<SessionSummary> {
        self.ids()
            .into_iter()
            .map(|id| {
                let solves = self
                    .document
                    .get(&id.solves_key())
                    .and_then(Value::as_array);
                SessionSummary {
                    id,
                    name: self.name(id),
                    solves: solves.map_or(0, Vec::len),
                    last_solve: solves
                        .and_then(|solves| solves.last())
                        .and_then(|solve| solve.get(3))
                        .and_then(Value::as_i64)
                        .filter(|time| *time > 0),
                    is_current: id == self.current,
                }
            })
            .collect()
    }

    /// Reads a session's solves, oldest first.
    pub fn solves(&self, id: SessionId) -> Result<Vec<Solve>> {
        let key = id.solves_key();
        match self.document.get(&key) {
            None => Ok(Vec::new()),
            Some(Value::Array(entries)) => entries
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    parse_solve(entry).with_context(|| {
                        format!(
                            "solve {} in {key} of {} is malformed",
                            index + 1,
                            self.path.display()
                        )
                    })
                })
                .collect(),
            Some(_) => bail!("{key} in {} is not a list of solves", self.path.display()),
        }
    }

    /// What the current session's scrambles are of. Any of csTimer's types
    /// other than OLL and PLL counts as the whole cube.
    pub fn scramble_choice(&self) -> ScrambleChoice {
        let opt = self.entry(self.current).and_then(|entry| entry.get("opt"));
        let setting = |name: &str| opt.and_then(|opt| opt.get(name));

        let kind = match setting(SCRAMBLE_TYPE).and_then(Value::as_str) {
            Some(OLL_SCRAMBLES) => ScrambleType::Oll,
            Some(PLL_SCRAMBLES) => ScrambleType::Pll,
            _ => ScrambleType::Cube,
        };
        // The cases listed that there are, in order.
        let cases = |set: CaseSet, name: &str| {
            let listed = setting(name).and_then(Value::as_array);
            let mut cases: Vec<u8> = listed
                .into_iter()
                .flatten()
                .filter_map(|case| match case {
                    Value::String(label) => set.labelled(label),
                    number => set.case(u8::try_from(number.as_u64()?).ok()?),
                })
                .map(|case| case.number)
                .collect();
            cases.sort_unstable();
            cases.dedup();
            cases
        };
        ScrambleChoice {
            kind,
            oll_cases: cases(CaseSet::Oll, OLL_CASES),
            pll_cases: cases(CaseSet::Pll, PLL_CASES),
        }
    }

    /// Sets what the current session's scrambles are of.
    pub fn set_scramble_choice(&mut self, choice: &ScrambleChoice) {
        let Some(entry) = self.entry_mut(self.current) else {
            return;
        };
        let opt = entry.entry("opt").or_insert_with(|| json!({}));
        let Some(opt) = opt.as_object_mut() else {
            return;
        };

        let was = opt.get(SCRAMBLE_TYPE).and_then(Value::as_str);
        let was_ours = matches!(was, Some(OLL_SCRAMBLES | PLL_SCRAMBLES));
        match choice.kind {
            ScrambleType::Oll => {
                opt.insert(SCRAMBLE_TYPE.to_owned(), json!(OLL_SCRAMBLES));
            }
            ScrambleType::Pll => {
                opt.insert(SCRAMBLE_TYPE.to_owned(), json!(PLL_SCRAMBLES));
            }
            // Leave alone a type of csTimer's that isn't one of ours.
            ScrambleType::Cube if was_ours => {
                opt.shift_remove(SCRAMBLE_TYPE);
            }
            ScrambleType::Cube => {}
        }

        let labels: Vec<&str> = choice
            .pll_cases
            .iter()
            .filter_map(|&number| Some(&*CaseSet::Pll.case(number)?.label))
            .collect();
        for (name, cases) in [
            (OLL_CASES, json!(choice.oll_cases)),
            (PLL_CASES, json!(labels)),
        ] {
            if cases.as_array().is_some_and(Vec::is_empty) {
                opt.shift_remove(name);
            } else {
                opt.insert(name.to_owned(), cases);
            }
        }
    }

    /// Makes another session the current one and returns its solves. Fails,
    /// changing nothing, if they can't be read.
    pub fn switch_to(&mut self, id: SessionId) -> Result<Vec<Solve>> {
        let solves = self.solves(id)?;
        self.set_current(id);
        Ok(solves)
    }

    /// Adds an empty session at the end of the list and makes it the current
    /// one.
    pub fn create(&mut self, name: &str) {
        let id = self.insert(name, None);
        self.set_current(id);
    }

    /// Splits the current session in two. `kept` stays in it and `moved`
    /// goes to a new session, listed right after it, which becomes the
    /// current one.
    pub fn split(&mut self, kept: &[Solve], moved: &[Solve], name: &str) {
        let source = self.current;
        let id = self.insert(name, Some(source));
        self.store(source, kept);
        self.store(id, moved);
        self.set_current(id);
    }

    pub fn rename(&mut self, id: SessionId, name: &str) {
        if let Some(entry) = self.entry_mut(id) {
            entry.insert("name".to_owned(), json!(escape_html(name)));
        }
    }

    /// Deletes a session and its solves. Like csTimer, the highest-numbered
    /// session then takes over its id, so that ids stay contiguous.
    ///
    /// Neither the current session nor the only session can be deleted;
    /// asking for that does nothing.
    pub fn delete(&mut self, id: SessionId) {
        let ids = self.ids();
        if id == self.current || ids.len() < 2 || !ids.contains(&id) {
            return;
        }
        // Pin every session's place in the list before any ids change.
        self.renumber_ranks();

        self.document.shift_remove(&id.solves_key());
        self.session_data.shift_remove(&id.data_key());
        let highest = ids.iter().copied().max().unwrap_or(id);
        if id != highest {
            if let Some(solves) = self.document.shift_remove(&highest.solves_key()) {
                self.document.insert(id.solves_key(), solves);
            }
            if let Some(entry) = self.session_data.shift_remove(&highest.data_key()) {
                self.session_data.insert(id.data_key(), entry);
            }
            if self.current == highest {
                self.set_current(id);
            }
        }

        self.set_property("sessionN", json!(self.highest_id()));
        self.renumber_ranks();
    }

    /// Replaces the current session's solves with `solves` and writes the
    /// file.
    pub fn save(&mut self, solves: &[Solve]) -> Result<()> {
        self.store(self.current, solves);
        self.write()
    }

    /// Writes the file as it now stands.
    pub fn write(&mut self) -> Result<()> {
        let session_data = Value::Object(self.session_data.clone()).to_string();
        self.set_property("sessionData", Value::String(session_data));

        let text = serde_json::to_string(&self.document)?;
        write_atomically(&self.path, &text)
            .with_context(|| format!("could not write {}", self.path.display()))
    }

    /// The sessions in the file, in the order they are listed. There is
    /// always at least one.
    fn ids(&self) -> Vec<SessionId> {
        let with_solves = self
            .document
            .keys()
            .filter_map(|key| SessionId::parse(key.strip_prefix("session")?));
        // csTimer ignores entries above `sessionN`. They can be left behind
        // by sessions that no longer exist.
        let highest = self
            .property("sessionN")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_SESSION_COUNT);
        let with_data = self
            .session_data
            .keys()
            .filter_map(|key| SessionId::parse(key))
            .filter(|id| u64::from(id.0) <= highest);

        let mut ids: Vec<SessionId> = with_solves.chain(with_data).collect();
        if ids.is_empty() {
            ids.push(SessionId::FIRST);
        }
        ids.sort();
        ids.dedup();
        // A stable sort, so sessions without a rank of their own fall back
        // to the order of their ids.
        ids.sort_by(|a, b| self.rank(*a).total_cmp(&self.rank(*b)));
        ids
    }

    fn highest_id(&self) -> u32 {
        self.ids().iter().map(|id| id.0).max().unwrap_or(1)
    }

    fn entry(&self, id: SessionId) -> Option<&Value> {
        self.session_data.get(&id.data_key())
    }

    /// csTimer's entry for a session, created the way csTimer would if it
    /// has none. `None` if the file has something else there, which is left
    /// alone.
    fn entry_mut(&mut self, id: SessionId) -> Option<&mut Map<String, Value>> {
        self.session_data
            .entry(id.data_key())
            .or_insert_with(|| json!({ "name": default_name(id), "opt": {}, "rank": id.0 }))
            .as_object_mut()
    }

    fn name(&self, id: SessionId) -> String {
        self.entry(id)
            .and_then(|entry| entry.get("name"))
            .and_then(name_text)
            .or_else(|| name_text(&default_name(id)))
            .unwrap_or_default()
    }

    /// A session's place in the list. Not always a whole number: a session
    /// is put between two others by giving it a rank halfway between theirs.
    fn rank(&self, id: SessionId) -> f64 {
        self.entry(id)
            .and_then(|entry| entry.get("rank"))
            .and_then(Value::as_f64)
            .unwrap_or(f64::from(id.0))
    }

    /// Makes every session's rank its place in the list, counting from 1, as
    /// csTimer does whenever the list changes.
    fn renumber_ranks(&mut self) {
        for (place, id) in self.ids().into_iter().enumerate() {
            if let Some(entry) = self.entry_mut(id) {
                entry.insert("rank".to_owned(), json!(place + 1));
            }
        }
    }

    /// Adds an empty session after `after` in the list, or at the end of it,
    /// and returns its id.
    fn insert(&mut self, name: &str, after: Option<SessionId>) -> SessionId {
        // Whole-number ranks leave room to slot the new session in.
        self.renumber_ranks();
        let id = SessionId(self.highest_id() + 1);
        let rank = match after {
            Some(after) => self.rank(after) + 0.5,
            None => self.ids().len() as f64 + 1.0,
        };
        // Like csTimer, carry over the settings of the session this one is
        // made from, such as which puzzle it is for.
        let opt = self
            .entry(self.current)
            .and_then(|entry| entry.get("opt"))
            .cloned()
            .unwrap_or_else(|| json!({}));

        self.session_data.insert(
            id.data_key(),
            json!({ "name": escape_html(name), "opt": opt, "rank": rank }),
        );
        self.document.insert(id.solves_key(), json!([]));
        self.set_property("sessionN", json!(id.0));
        self.renumber_ranks();
        id
    }

    /// Replaces a session's solves, and the summary of them csTimer keeps in
    /// its entry: the dates of the first and last solves, and
    /// `[solves, DNFs, mean]`.
    fn store(&mut self, id: SessionId, solves: &[Solve]) {
        self.document.insert(
            id.solves_key(),
            Value::Array(solves.iter().map(solve_to_json).collect()),
        );

        let Some(entry) = self.entry_mut(id) else {
            return;
        };
        match (solves.first(), solves.last()) {
            (Some(first), Some(last)) => {
                entry.insert("date".to_owned(), json!([first.timestamp, last.timestamp]));
                entry.insert("stat".to_owned(), session_stat(solves));
            }
            _ => {
                entry.shift_remove("date");
                entry.shift_remove("stat");
            }
        }
    }

    fn set_current(&mut self, id: SessionId) {
        self.current = id;
        self.set_property("session", json!(id.0));
    }

    /// One of the settings in the current session's `opt`.
    pub fn session_setting(&self, name: &str) -> Option<&Value> {
        self.entry(self.current)?.get("opt")?.get(name)
    }

    /// Sets one of the settings in the current session's `opt`, or takes it
    /// out. It is written when the file next is.
    pub fn set_session_setting(&mut self, name: &str, value: Option<Value>) {
        let Some(entry) = self.entry_mut(self.current) else {
            return;
        };
        let opt = entry.entry("opt").or_insert_with(|| json!({}));
        let Some(opt) = opt.as_object_mut() else {
            return;
        };
        match value {
            Some(value) => opt.insert(name.to_owned(), value),
            None => opt.shift_remove(name),
        };
    }

    /// One of the file's settings.
    pub fn property(&self, name: &str) -> Option<&Value> {
        self.document.get(PROPERTIES)?.get(name)
    }

    /// Sets one of csTimer's settings, creating the settings if the file has
    /// none. Does nothing if the file has something else in their place,
    /// which is left alone.
    pub fn set_property(&mut self, name: &str, value: Value) {
        if !self.document.contains_key(PROPERTIES) {
            let properties = json!({ "sessionN": self.highest_id() });
            self.document.insert(PROPERTIES.to_owned(), properties);
        }
        if let Some(properties) = self
            .document
            .get_mut(PROPERTIES)
            .and_then(Value::as_object_mut)
        {
            properties.insert(name.to_owned(), value);
        }
    }
}

/// The name csTimer gives a session that has none: its id, as a number.
/// Except for the first session, which is ours to name.
fn default_name(id: SessionId) -> Value {
    if id == SessionId::FIRST {
        json!(FIRST_SESSION_NAME)
    } else {
        json!(id.0)
    }
}

/// A session name as text. csTimer names sessions with numbers as well as
/// strings.
fn name_text(name: &Value) -> Option<String> {
    match name {
        Value::String(name) if !name.is_empty() => Some(unescape_html(name)),
        Value::Number(name) => Some(name.to_string()),
        _ => None,
    }
}

/// csTimer stores session names as HTML, and shows them that way.
fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape_html(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// csTimer's per-session `stat`: `[solves, DNFs, mean of the rest]`, with a
/// mean of -1 when every solve is a DNF. Like csTimer, times are truncated
/// to hundredths of a second before taking the mean.
fn session_stat(solves: &[Solve]) -> Value {
    let times: Vec<u64> = solves
        .iter()
        .filter_map(|solve| match solve.outcome() {
            Outcome::Time(ms) => Some(ms / 10 * 10),
            Outcome::Dnf => None,
        })
        .collect();
    let mean = if times.is_empty() {
        -1.0
    } else {
        times.iter().sum::<u64>() as f64 / times.len() as f64
    };
    json!([solves.len(), solves.len() - times.len(), mean])
}

fn parse_solve(entry: &Value) -> Result<Solve> {
    let fields = entry.as_array().context("expected a list")?;
    let result = fields
        .first()
        .and_then(Value::as_array)
        .context("expected [penalty, time] first")?;
    let number = |index: usize| result.get(index).and_then(Value::as_f64);

    let penalty = match number(0).context("penalty is not a number")? {
        penalty if penalty < 0.0 => Penalty::Dnf,
        penalty if penalty > 0.0 => Penalty::PlusTwo,
        _ => Penalty::None,
    };
    let time_ms = number(1).context("time is not a number")?.round().max(0.0) as u64;
    let text = |index: usize| {
        fields
            .get(index)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };

    Ok(Solve {
        time_ms,
        penalty,
        scramble: text(1),
        comment: text(2),
        timestamp: fields.get(3).and_then(Value::as_i64).unwrap_or_default(),
    })
}

fn solve_to_json(solve: &Solve) -> Value {
    let penalty = match solve.penalty {
        Penalty::None => 0,
        Penalty::PlusTwo => PENALTY_PLUS_TWO,
        Penalty::Dnf => PENALTY_DNF,
    };
    json!([
        [penalty, solve.time_ms],
        solve.scramble,
        solve.comment,
        solve.timestamp
    ])
}

/// Writes via a temporary file and a rename, so a crash mid-write can't
/// leave a truncated solves file behind.
fn write_atomically(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    fs::write(&temporary, contents)?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solve(time_ms: u64, penalty: Penalty, scramble: &str, timestamp: i64) -> Solve {
        Solve {
            time_ms,
            penalty,
            scramble: scramble.to_owned(),
            comment: String::new(),
            timestamp,
        }
    }

    #[test]
    fn a_missing_file_is_an_empty_session() {
        let dir = tempfile::tempdir().unwrap();

        let (_, solves) = SolveFile::open(dir.path().join("solves.txt")).unwrap();

        assert_eq!(solves, vec![]);
    }

    #[test]
    fn writes_the_cstimer_export_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("solves.txt");
        let (mut file, _) = SolveFile::open(&path).unwrap();

        file.save(&[
            solve(12_340, Penalty::None, "R U R' U'", 1_795_412_361),
            solve(15_000, Penalty::PlusTwo, "F2 D", 1_795_412_562),
            solve(9_870, Penalty::Dnf, "L' B", 1_795_412_989),
        ])
        .unwrap();

        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            concat!(
                r#"{"session1":["#,
                r#"[[0,12340],"R U R' U'","",1795412361],"#,
                r#"[[2000,15000],"F2 D","",1795412562],"#,
                r#"[[-1,9870],"L' B","",1795412989]],"#,
                r#""properties":{"sessionN":1,"sessionData":"#,
                r#""{\"1\":{\"name\":\"zvtimer\",\"opt\":{},\"rank\":1,"#,
                r#"\"date\":[1795412361,1795412989],\"stat\":[3,1,14670.0]}}"}}"#,
            )
        );
    }

    #[test]
    fn solves_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solves.txt");
        let mut solves = vec![
            solve(102_540, Penalty::None, "U' F2 U2", 1_795_412_361),
            solve(66_691, Penalty::PlusTwo, "B2 D2 B2", 1_795_412_562),
            solve(85_732, Penalty::Dnf, "U2 D2 R", 1_795_412_989),
        ];
        solves[1].comment = "lucky \"PLL\" skip".to_owned();

        let (mut file, _) = SolveFile::open(&path).unwrap();
        file.save(&solves).unwrap();
        let (_, reopened) = SolveFile::open(&path).unwrap();

        assert_eq!(reopened, solves);
    }

    /// The shape of a real csTimer export: several sessions, settings, and
    /// session metadata double-encoded as a string.
    const CSTIMER_EXPORT: &str = concat!(
        r#"{"session1":[[[0,111687],"D L' R2","",1794975105],[[-1,154586],"L B D'","oops",1794975304]],"#,
        r#""session2":[[[0,5000],"R2","",1794000000]],"#,
        r#""properties":{"sessionData":"{\"1\":{\"name\":\"2026-11-23\",\"opt\":{},\"rank\":1,"#,
        r#"\"stat\":[2,1,111687],\"date\":[1794975105,1794975304]},"#,
        r#"\"2\":{\"name\":2,\"opt\":{},\"rank\":2}}","tools":true,"showad":false}}"#,
    );

    #[test]
    fn reads_a_cstimer_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cstimer.txt");
        fs::write(&path, CSTIMER_EXPORT).unwrap();

        let (_, solves) = SolveFile::open(&path).unwrap();

        let mut dnf = solve(154_586, Penalty::Dnf, "L B D'", 1_794_975_304);
        dnf.comment = "oops".to_owned();
        assert_eq!(
            solves,
            vec![solve(111_687, Penalty::None, "D L' R2", 1_794_975_105), dnf]
        );
    }

    #[test]
    fn saving_preserves_everything_else_in_a_cstimer_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cstimer.txt");
        fs::write(&path, CSTIMER_EXPORT).unwrap();

        let (mut file, mut solves) = SolveFile::open(&path).unwrap();
        solves.push(solve(60_000, Penalty::None, "F U", 1_795_000_000));
        file.save(&solves).unwrap();

        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["session1"].as_array().unwrap().len(), 3);
        assert_eq!(
            saved["session2"],
            json!([[[0, 5000], "R2", "", 1_794_000_000]])
        );
        assert_eq!(saved["properties"]["tools"], json!(true));
        assert_eq!(saved["properties"]["showad"], json!(false));
        assert_eq!(saved["properties"].get("sessionN"), None);

        let sessions: Value =
            serde_json::from_str(saved["properties"]["sessionData"].as_str().unwrap()).unwrap();
        assert_eq!(
            sessions["1"],
            json!({
                "name": "2026-11-23",
                "opt": {},
                "rank": 1,
                "stat": [3, 1, 85840.0],
                "date": [1_794_975_105, 1_795_000_000],
            })
        );
        assert_eq!(sessions["2"], json!({ "name": 2, "opt": {}, "rank": 2 }));
    }

    #[test]
    fn deleting_every_solve_clears_the_session_summary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cstimer.txt");
        fs::write(&path, CSTIMER_EXPORT).unwrap();

        let (mut file, _) = SolveFile::open(&path).unwrap();
        file.save(&[]).unwrap();

        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let sessions: Value =
            serde_json::from_str(saved["properties"]["sessionData"].as_str().unwrap()).unwrap();
        assert_eq!(saved["session1"], json!([]));
        assert_eq!(
            sessions["1"],
            json!({ "name": "2026-11-23", "opt": {}, "rank": 1 })
        );
    }

    #[test]
    fn session_mean_truncates_times_to_hundredths_like_cstimer() {
        let solves = [
            solve(102_549, Penalty::None, "R", 1),
            solve(66_691, Penalty::PlusTwo, "U", 2),
            solve(50_000, Penalty::Dnf, "F", 3),
        ];
        // (102540 + 68690) / 2
        assert_eq!(session_stat(&solves), json!([3, 1, 85615.0]));
    }

    #[test]
    fn a_session_of_only_dnfs_has_no_mean() {
        let solves = [solve(10_000, Penalty::Dnf, "R", 1)];
        assert_eq!(session_stat(&solves), json!([1, 1, -1.0]));
    }

    #[test]
    fn rejects_a_file_that_is_not_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        fs::write(&path, "12.34 R U R' U'\n").unwrap();

        let error = SolveFile::open(&path).err().unwrap();

        assert!(format!("{error:#}").contains("notes.txt is not a csTimer solves file"));
    }

    #[test]
    fn rejects_a_malformed_solve_and_says_which() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solves.txt");
        fs::write(&path, r#"{"session1":[[[0,1000],"R","",1],["nope"]]}"#).unwrap();

        let error = SolveFile::open(&path).err().unwrap();

        assert!(format!("{error:#}").contains("solve 2 in"));
    }

    #[test]
    fn a_failed_save_leaves_the_existing_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solves.txt");
        fs::write(&path, CSTIMER_EXPORT).unwrap();
        let (mut file, solves) = SolveFile::open(&path).unwrap();
        // A directory where the temporary file needs to go makes the write fail.
        fs::create_dir(dir.path().join("solves.txt.tmp")).unwrap();

        assert!(file.save(&solves[..1]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), CSTIMER_EXPORT);
    }

    /// A file holding `contents`, in a temporary directory.
    fn file_with(contents: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solves.txt");
        fs::write(&path, contents).unwrap();
        (dir, path)
    }

    /// The file as it is on disk, with `sessionData` decoded in place.
    fn written(path: &Path) -> Value {
        let mut saved: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let sessions: Value =
            serde_json::from_str(saved["properties"]["sessionData"].as_str().unwrap()).unwrap();
        saved["properties"]["sessionData"] = sessions;
        saved
    }

    /// Each session's name and number of solves, in the order they are
    /// listed, with a `*` on the current one.
    fn listing(file: &SolveFile) -> Vec<String> {
        file.sessions()
            .iter()
            .map(|session| {
                let current = if session.is_current { "*" } else { "" };
                format!("{current}{} ({})", session.name, session.solves)
            })
            .collect()
    }

    #[test]
    fn lists_the_sessions_in_a_cstimer_export() {
        let (_dir, path) = file_with(CSTIMER_EXPORT);

        let (file, _) = SolveFile::open(&path).unwrap();

        assert_eq!(listing(&file), ["*2026-11-23 (2)", "2 (1)"]);
        let sessions = file.sessions();
        assert_eq!(sessions[0].last_solve, Some(1_794_975_304));
        assert_eq!(sessions[1].last_solve, Some(1_794_000_000));
    }

    #[test]
    fn lists_sessions_by_rank_rather_than_id() {
        let (_dir, path) = file_with(concat!(
            r#"{"session1":[],"session2":[],"properties":{"sessionN":2,"sessionData":"#,
            r#""{\"1\":{\"name\":\"one\",\"rank\":2},\"2\":{\"name\":\"two\",\"rank\":1}}"}}"#,
        ));

        let (file, _) = SolveFile::open(&path).unwrap();

        assert_eq!(listing(&file), ["two (0)", "*one (0)"]);
    }

    #[test]
    fn ignores_session_data_left_over_above_the_session_count() {
        let (_dir, path) = file_with(concat!(
            r#"{"session1":[],"properties":{"sessionN":1,"sessionData":"#,
            r#""{\"1\":{\"name\":\"kept\"},\"2\":{\"name\":\"left over\"}}"}}"#,
        ));

        let (file, _) = SolveFile::open(&path).unwrap();

        assert_eq!(listing(&file), ["*kept (0)"]);
    }

    #[test]
    fn opens_in_the_session_cstimer_was_last_in() {
        let export = CSTIMER_EXPORT.replace(r#""tools":true"#, r#""session":2,"tools":true"#);
        let (_dir, path) = file_with(&export);

        let (file, solves) = SolveFile::open(&path).unwrap();

        assert_eq!(listing(&file), ["2026-11-23 (2)", "*2 (1)"]);
        assert_eq!(
            solves,
            vec![solve(5000, Penalty::None, "R2", 1_794_000_000)]
        );
    }

    #[test]
    fn saving_writes_to_the_current_session_only() {
        let (_dir, path) = file_with(CSTIMER_EXPORT);
        let original = written(&path);
        let (mut file, _) = SolveFile::open(&path).unwrap();
        let second = file.sessions()[1].id;

        let mut solves = file.switch_to(second).unwrap();
        solves.push(solve(6000, Penalty::None, "F", 1_795_000_000));
        file.save(&solves).unwrap();

        let saved = written(&path);
        assert_eq!(saved["session1"], original["session1"]);
        assert_eq!(
            saved["session2"],
            json!([
                [[0, 5000], "R2", "", 1_794_000_000],
                [[0, 6000], "F", "", 1_795_000_000]
            ])
        );
        let sessions = &saved["properties"]["sessionData"];
        assert_eq!(sessions["1"], original["properties"]["sessionData"]["1"]);
        assert_eq!(
            sessions["2"],
            json!({
                "name": 2,
                "opt": {},
                "rank": 2,
                "date": [1_794_000_000, 1_795_000_000],
                "stat": [2, 0, 5500.0],
            })
        );
        assert_eq!(saved["properties"]["session"], json!(2));
        assert_eq!(SolveFile::open(&path).unwrap().1, solves);
    }

    #[test]
    fn switching_leaves_solves_it_did_not_change_as_they_were() {
        // The third number is a split from a multi-phase solve, which a
        // `Solve` has no room for.
        let multi_phase = json!([[[0, 5000, 3000], "R2", "", 1_794_000_000]]);
        let (_dir, path) =
            file_with(&json!({ "session1": [], "session2": multi_phase }).to_string());
        let (mut file, _) = SolveFile::open(&path).unwrap();
        let second = file.sessions()[1].id;

        file.switch_to(second).unwrap();
        file.write().unwrap();

        assert_eq!(written(&path)["session2"], multi_phase);
    }

    #[test]
    fn a_session_with_a_malformed_solve_cannot_be_switched_to() {
        let (_dir, path) = file_with(r#"{"session1":[[[0,1000],"R","",1]],"session2":[["nope"]]}"#);
        let (mut file, _) = SolveFile::open(&path).unwrap();
        let [first, second] = file.sessions().try_into().unwrap();

        let error = file.switch_to(second.id).err().unwrap();

        assert!(format!("{error:#}").contains("solve 1 in session2"));
        assert_eq!(file.current(), first.id);
    }

    #[test]
    fn a_new_session_goes_last_and_becomes_the_current_one() {
        let (_dir, path) = file_with(CSTIMER_EXPORT);
        let (mut file, _) = SolveFile::open(&path).unwrap();

        file.create("OH <3");
        file.write().unwrap();

        assert_eq!(listing(&file), ["2026-11-23 (2)", "2 (1)", "*OH <3 (0)"]);
        let saved = written(&path);
        assert_eq!(saved["session3"], json!([]));
        assert_eq!(saved["properties"]["sessionN"], json!(3));
        assert_eq!(saved["properties"]["session"], json!(3));
        assert_eq!(
            saved["properties"]["sessionData"]["3"],
            json!({ "name": "OH &lt;3", "opt": {}, "rank": 3 })
        );

        let (reopened, solves) = SolveFile::open(&path).unwrap();
        assert_eq!(listing(&reopened), listing(&file));
        assert_eq!(solves, vec![]);
    }

    #[test]
    fn a_new_session_takes_its_settings_from_the_current_one() {
        let (_dir, path) = file_with(concat!(
            r#"{"session1":[],"properties":{"sessionN":1,"sessionData":"#,
            r#""{\"1\":{\"name\":\"2x2\",\"opt\":{\"scrType\":\"222so\"},\"rank\":1}}"}}"#,
        ));
        let (mut file, _) = SolveFile::open(&path).unwrap();

        file.create("more 2x2");
        file.write().unwrap();

        assert_eq!(
            written(&path)["properties"]["sessionData"]["2"]["opt"],
            json!({ "scrType": "222so" })
        );
    }

    #[test]
    fn each_session_remembers_what_its_scrambles_are_of() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solves.txt");
        let (mut file, _) = SolveFile::open(&path).unwrap();
        assert_eq!(file.scramble_choice(), ScrambleChoice::default());

        let oll = ScrambleChoice {
            kind: ScrambleType::Oll,
            oll_cases: vec![5, 27],
            pll_cases: vec![],
        };
        file.set_scramble_choice(&oll);
        file.write().unwrap();
        assert_eq!(
            written(&path)["properties"]["sessionData"]["1"]["opt"],
            json!({ "scrType": "oll", "zvtimerOllCases": [5, 27] })
        );

        // A new session starts with the same choice and can change its own.
        let first = file.current();
        file.create("full solves");
        assert_eq!(file.scramble_choice(), oll);
        let cube = ScrambleChoice {
            kind: ScrambleType::Cube,
            oll_cases: vec![5, 27],
            pll_cases: vec![],
        };
        file.set_scramble_choice(&cube);
        file.write().unwrap();
        assert_eq!(
            written(&path)["properties"]["sessionData"]["2"]["opt"],
            json!({ "zvtimerOllCases": [5, 27] })
        );

        let (mut reopened, _) = SolveFile::open(&path).unwrap();
        assert_eq!(reopened.scramble_choice(), cube);
        reopened.switch_to(first).unwrap();
        assert_eq!(reopened.scramble_choice(), oll);

        // PLL cases are listed by their letters, beside the OLL ones.
        let pll = ScrambleChoice {
            kind: ScrambleType::Pll,
            oll_cases: vec![5, 27],
            pll_cases: vec![1, 16],
        };
        reopened.set_scramble_choice(&pll);
        reopened.write().unwrap();
        assert_eq!(
            written(&path)["properties"]["sessionData"]["1"]["opt"],
            json!({ "scrType": "pll", "zvtimerOllCases": [5, 27], "zvtimerPllCases": ["Aa", "T"] })
        );
        let (reopened, _) = SolveFile::open(&path).unwrap();
        assert_eq!(reopened.scramble_choice(), pll);
    }

    #[test]
    fn a_scramble_type_of_cstimers_that_is_not_ours_is_left_alone() {
        let (_dir, path) = file_with(concat!(
            r#"{"session1":[],"properties":{"sessionN":1,"sessionData":"#,
            r#""{\"1\":{\"name\":\"2x2\",\"opt\":{\"scrType\":\"222so\","#,
            r#"\"zvtimerOllCases\":[99,27,\"x\",27,3],"#,
            r#"\"zvtimerPllCases\":[\"T\",\"Q\",3,\"Aa\",\"T\"]},\"rank\":1}}"}}"#,
        ));
        let (mut file, _) = SolveFile::open(&path).unwrap();

        // Cases that don't exist are dropped, and the rest put in order.
        let choice = file.scramble_choice();
        assert_eq!(choice.kind, ScrambleType::Cube);
        assert_eq!(choice.oll_cases, [3, 27]);
        assert_eq!(choice.pll_cases, [1, 3, 16]);

        file.set_scramble_choice(&ScrambleChoice::default());
        file.write().unwrap();
        assert_eq!(
            written(&path)["properties"]["sessionData"]["1"]["opt"],
            json!({ "scrType": "222so" })
        );
    }

    #[test]
    fn a_new_session_in_a_new_file_joins_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solves.txt");
        let (mut file, _) = SolveFile::open(&path).unwrap();
        assert_eq!(listing(&file), ["*zvtimer (0)"]);

        file.create("second");
        file.write().unwrap();

        assert_eq!(listing(&file), ["zvtimer (0)", "*second (0)"]);
        assert_eq!(written(&path)["properties"]["sessionN"], json!(2));
        let (reopened, _) = SolveFile::open(&path).unwrap();
        assert_eq!(listing(&reopened), listing(&file));
    }

    #[test]
    fn a_file_without_settings_is_given_the_right_session_count() {
        let (_dir, path) = file_with(r#"{"session1":[],"session2":[]}"#);
        let (mut file, solves) = SolveFile::open(&path).unwrap();

        file.save(&solves).unwrap();

        assert_eq!(written(&path)["properties"]["sessionN"], json!(2));
    }

    #[test]
    fn splitting_moves_solves_to_a_new_session_listed_after_the_original() {
        let (_dir, path) = file_with(CSTIMER_EXPORT);
        let (mut file, solves) = SolveFile::open(&path).unwrap();

        file.split(&solves[..1], &solves[1..], "second half");
        file.write().unwrap();

        assert_eq!(
            listing(&file),
            ["2026-11-23 (1)", "*second half (1)", "2 (1)"]
        );
        let saved = written(&path);
        assert_eq!(
            saved["session1"],
            json!([[[0, 111_687], "D L' R2", "", 1_794_975_105]])
        );
        assert_eq!(
            saved["session3"],
            json!([[[-1, 154_586], "L B D'", "oops", 1_794_975_304]])
        );
        assert_eq!(
            saved["session2"],
            json!([[[0, 5000], "R2", "", 1_794_000_000]])
        );
        assert_eq!(saved["properties"]["sessionN"], json!(3));
        assert_eq!(saved["properties"]["session"], json!(3));

        let sessions = &saved["properties"]["sessionData"];
        assert_eq!(
            sessions["1"],
            json!({
                "name": "2026-11-23",
                "opt": {},
                "rank": 1,
                "stat": [1, 0, 111_680.0],
                "date": [1_794_975_105, 1_794_975_105],
            })
        );
        assert_eq!(
            sessions["3"],
            json!({
                "name": "second half",
                "opt": {},
                "rank": 2,
                "date": [1_794_975_304, 1_794_975_304],
                "stat": [1, 1, -1.0],
            })
        );
        assert_eq!(sessions["2"], json!({ "name": 2, "opt": {}, "rank": 3 }));
        assert_eq!(SolveFile::open(&path).unwrap().1, solves[1..]);
    }

    #[test]
    fn deleting_a_session_moves_the_highest_numbered_one_into_the_gap() {
        let (_dir, path) = file_with(CSTIMER_EXPORT);
        let (mut file, _) = SolveFile::open(&path).unwrap();
        let second = file.sessions()[1].id;
        file.create("third");
        let third = [solve(7000, Penalty::None, "F", 1_795_000_000)];
        file.save(&third).unwrap();

        file.delete(second);
        file.write().unwrap();

        assert_eq!(listing(&file), ["2026-11-23 (2)", "*third (1)"]);
        let saved = written(&path);
        assert_eq!(saved.get("session3"), None);
        assert_eq!(
            saved["session2"],
            json!([[[0, 7000], "F", "", 1_795_000_000]])
        );
        assert_eq!(saved["properties"]["sessionN"], json!(2));
        assert_eq!(saved["properties"]["session"], json!(2));
        let sessions = &saved["properties"]["sessionData"];
        assert_eq!(sessions.get("3"), None);
        assert_eq!(sessions["2"]["name"], json!("third"));
        assert_eq!(sessions["2"]["rank"], json!(2));

        let (reopened, solves) = SolveFile::open(&path).unwrap();
        assert_eq!(listing(&reopened), listing(&file));
        assert_eq!(solves, third);
    }

    #[test]
    fn deleting_keeps_the_rest_of_the_list_in_order() {
        // Listed as c, a, b. Deleting `a` gives its id to `c`.
        let (_dir, path) = file_with(concat!(
            r#"{"session1":[],"session2":[],"session3":[],"#,
            r#""properties":{"sessionN":3,"session":2,"sessionData":"{"#,
            r#"\"1\":{\"name\":\"a\",\"rank\":2},"#,
            r#"\"2\":{\"name\":\"b\",\"rank\":3},"#,
            r#"\"3\":{\"name\":\"c\",\"rank\":1}}"}}"#,
        ));
        let (mut file, _) = SolveFile::open(&path).unwrap();
        assert_eq!(listing(&file), ["c (0)", "a (0)", "*b (0)"]);
        let a = file.sessions()[1].id;

        file.delete(a);

        assert_eq!(listing(&file), ["c (0)", "*b (0)"]);
    }

    #[test]
    fn the_current_session_and_the_only_session_are_never_deleted() {
        let (_dir, path) = file_with(CSTIMER_EXPORT);
        let (mut file, _) = SolveFile::open(&path).unwrap();
        file.delete(file.current());
        assert_eq!(listing(&file), ["*2026-11-23 (2)", "2 (1)"]);

        let (mut file, _) = SolveFile::open(path.with_file_name("new.txt")).unwrap();
        file.delete(file.current());
        assert_eq!(listing(&file), ["*zvtimer (0)"]);
    }

    #[test]
    fn names_are_stored_as_html_like_cstimer_does() {
        let (_dir, path) = file_with(CSTIMER_EXPORT);
        let (mut file, _) = SolveFile::open(&path).unwrap();
        let second = file.sessions()[1].id;

        file.rename(second, "R&D <fast>");
        file.write().unwrap();

        assert_eq!(
            written(&path)["properties"]["sessionData"]["2"]["name"],
            json!("R&amp;D &lt;fast&gt;")
        );
        let (reopened, _) = SolveFile::open(&path).unwrap();
        assert_eq!(listing(&reopened), ["*2026-11-23 (2)", "R&D <fast> (1)"]);
    }
}
