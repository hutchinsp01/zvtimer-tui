//! Drawing. Everything here is a pure function of the app's state.

use std::cmp::Ordering;
use std::path::Path;
use std::time::Instant;

use chrono::{DateTime, Local};
use kewb::Color as Sticker;
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Padding, Paragraph, Row, Table, Wrap};
use tui_big_text::{BigText, PixelSize};

use crate::app::{AlgPrompt, App, Confirm, NameFor, NamePrompt, Prompt, ScrambleMenu};
use crate::cases::{self, CaseSet};
use crate::f2l;
use crate::judge::Progress;
use crate::oll::{self, Diagram};
use crate::pll::{self, Picture};
use crate::recognition;
use crate::scramble::ScrambleType;
use crate::smartcube::Status;
use crate::solve::{Outcome, format_ms};
use crate::stages;
use crate::storage::SessionId;
use crate::timer::TimerState;

const SIDE_PANEL_WIDTH: u16 = 40;
const RECORD_STYLE: Style = Style::new().fg(Color::Green).add_modifier(Modifier::BOLD);
const STATS_PANEL_HEIGHT: u16 = 7;
const PICKER_WIDTH: u16 = 58;
/// How much of a session's name fits in the title of the solve list.
const TITLE_NAME_WIDTH: usize = 24;
const SCRAMBLE_MENU_WIDTH: u16 = 78;
const SCRAMBLE_MENU_HEIGHT: u16 = 21;
/// The width of the side of a tab of cases that shows the highlighted one.
const CASE_WIDTH: u16 = 22;
/// The clock is left at least this much height by the panel of cases under
/// it: enough for its largest lettering.
const CLOCK_MIN_HEIGHT: u16 = 12;
/// The most rows of cases shown under the clock before they are put in
/// more columns, if there is the width for those.
const CASES_MAX_ROWS: usize = 15;
/// The width of a column of cases: its number, solves, DNFs, best, mean,
/// recent mean and how well it is remembered, and the gap before the next
/// column.
const CASE_COLUMN_WIDTH: u16 = 38;
/// The most cases of F2L listed under the clock.
const F2L_MAX_ROWS: usize = 10;
/// The room given to a way of doing a case of F2L.
const F2L_WAY_WIDTH: usize = 24;
/// How much wider a column of cases is with their recognition times.
const CASE_RECOGNITION_WIDTH: u16 = 7;
/// How much of a case's name is shown when there is only one column.
const CASE_NAME_WIDTH: usize = 18;
/// The orange of a cube's stickers, which terminals have no name for.
const ORANGE: Color = Color::Indexed(208);

pub fn draw(frame: &mut Frame, app: &App, now: Instant) {
    let area = frame.area();

    // Nothing but the clock while solving.
    if app.timer.is_running() {
        draw_clock(frame, app, now, area);
        return;
    }

    let [scramble_area, body, footer] = Layout::vertical([
        Constraint::Length(4),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let [main, side] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(SIDE_PANEL_WIDTH)]).areas(body);
    // The cases being practised go under the clock, if there are any and
    // there is room.
    let (case_set, cases) = shown_cases(app);
    let cases_layout = CasesLayout::fit(cases.len(), case_column_width(app, case_set), main);
    // Failing those, the cases of F2L that a smart cube has seen.
    let f2l_rows = match cases_layout {
        None => f2l_rows(app, main),
        Some(_) => 0,
    };
    let cases_height = match cases_layout {
        Some(layout) => layout.rows as u16 + 3,
        None if f2l_rows > 0 => f2l_rows + 3,
        None => 0,
    };
    let [clock_area, cases_area] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(cases_height)]).areas(main);
    let [solves_area, stats_area] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(STATS_PANEL_HEIGHT)]).areas(side);

    draw_scramble(frame, app, scramble_area);
    let clock_block = Block::bordered();
    draw_clock(frame, app, now, clock_block.inner(clock_area));
    frame.render_widget(clock_block, clock_area);
    if let Some(layout) = cases_layout {
        draw_cases(frame, app, case_set, &cases, layout, cases_area);
    } else if f2l_rows > 0 {
        draw_f2l(frame, app, usize::from(f2l_rows), cases_area);
    }
    draw_solves(frame, app, solves_area);
    draw_stats(frame, app, stats_area);
    draw_footer(frame, app, footer);
    if let Some(highlighted) = app.picker {
        // Over the clock, leaving the current session's solves in view, as
        // long as there is room for it there.
        let area = if main.width >= PICKER_WIDTH {
            main
        } else {
            body
        };
        draw_picker(frame, app, highlighted, area);
    }
    if let Some(menu) = &app.scramble_menu {
        draw_scramble_menu(frame, app, menu, body);
    }
}

fn draw_scramble(frame: &mut Frame, app: &App, area: Rect) {
    let scramble = match &app.scramble {
        // A case is shown to a smart cube, not scrambled to.
        Some(_) if app.pattern().is_some() => {
            Line::from("no scramble needed: a case comes up, and is done on the cube as it is")
                .dim()
        }
        Some(scramble) => scramble_line(scramble, app.scramble_progress()),
        None => Line::from("generating scramble…").dim(),
    };
    let cube = match &app.cube_status {
        None => String::new(),
        Some(Status::Looking) => " cube: looking… ".to_owned(),
        Some(Status::Connecting(name)) => format!(" cube: connecting to {name}… "),
        Some(Status::Connected(name)) => match app.cube_battery {
            Some(level) => format!(" cube: {name} · battery {level}% "),
            None => format!(" cube: {name} "),
        },
        Some(Status::Lost(why)) => format!(" cube: {why} "),
    };
    let choice = &app.scramble_choice;
    let title = match choice.practised() {
        None => format!(" Scramble · {} ", choice.kind.name()),
        Some((set, [])) => format!(" Scramble · {} · every case ", set.name()),
        Some((set, [case])) => format!(" Scramble · {} ", cases::tag((set, *case))),
        Some((set, cases)) => format!(" Scramble · {} · {} cases ", set.name(), cases.len()),
    };
    let block = Block::bordered()
        .title(title)
        .title_bottom(Line::from(cube).dim())
        .title_bottom(
            Line::from(format!(" {} ", display_path(app.file().path())))
                .dim()
                .right_aligned(),
        );
    let paragraph = Paragraph::new(scramble)
        .centered()
        .wrap(Wrap { trim: true })
        .block(block);
    frame.render_widget(paragraph, area);
}

/// A scramble with the turns a smart cube has made of it greyed out, and
/// the half turn it is half way through in yellow. Struck through in red if
/// the cube has left the scramble.
fn scramble_line(scramble: &str, progress: Option<Progress>) -> Line<'static> {
    let (done, half) = match progress {
        Some(Progress::Done { turns, half }) => (turns, half),
        Some(Progress::Off) => return Line::from(scramble.to_owned()).red().crossed_out(),
        None => (0, false),
    };
    let turns = scramble
        .split_whitespace()
        .enumerate()
        .flat_map(|(place, turn)| {
            let turn = Span::from(turn.to_owned());
            let turn = match place.cmp(&done) {
                Ordering::Less => turn.fg(Color::DarkGray),
                Ordering::Equal if half => turn.yellow().bold(),
                _ => turn.bold(),
            };
            [turn, Span::from(" ")]
        });
    let mut turns: Vec<Span> = turns.collect();
    turns.pop();
    Line::from(turns)
}

/// The big time readout and the hint underneath it.
fn draw_clock(frame: &mut Frame, app: &App, now: Instant, area: Rect) {
    // What there is to say about the stages of solves goes under the hint.
    let mut stage_lines = Vec::new();
    let (text, style, hint) = match app.timer.state() {
        TimerState::Idle => {
            let text = match app.solves.last() {
                Some(solve) => solve.display(),
                None => format_ms(0),
            };
            // Space does nothing while the keyboard is busy elsewhere.
            let busy = app.prompt.is_some() || app.picker.is_some() || app.scramble_menu.is_some();
            let ready = app.cube_ready();
            // Whole solves on a smart cube have stages, and its cases have
            // recognition times.
            if !busy {
                stage_lines = stages::summary(app.file(), &app.solves);
            }
            if !busy && stage_lines.is_empty() {
                stage_lines = recognition::summary(app.file(), &app.solves);
            }
            let hint = if busy {
                ""
            } else if app.pattern().is_some() && !ready {
                "solve the cube's first two layers to carry on"
            } else if app.cube_next_pending() {
                "the next case is coming · any key to stop"
            } else if app.pattern().is_some() {
                "hold space, then release: a case comes up and the clock starts"
            } else if ready {
                "scrambled · the cube's first turn starts the clock"
            } else if app.scramble_progress() == Some(Progress::Off) {
                "the cube has left the scramble: undo the last turn, or solve it and start again"
            } else if app.cube_live() {
                "scramble the cube, and its next turn starts the clock"
            } else {
                "hold space, then release to start"
            };
            // Green as when space has been held long enough: the next thing
            // done starts the clock.
            let style = if ready && app.pattern().is_none() {
                Style::new().fg(Color::Green)
            } else {
                Style::new()
            };
            (text, style, hint)
        }
        TimerState::Holding { .. } => (format_ms(0), Style::new().fg(Color::Red), "keep holding…"),
        TimerState::Ready => (
            format_ms(0),
            Style::new().fg(Color::Green),
            "release to start",
        ),
        TimerState::Running { .. } => {
            let elapsed = app.timer.elapsed(now).unwrap_or_default();
            stage_lines.extend(app.stages.running_hint());
            let hint = if app.cube_judging() {
                "stops when solved · any key to give up · esc to throw away"
            } else {
                "any key to stop"
            };
            (format_ms(elapsed.as_millis() as u64), Style::new(), hint)
        }
    };

    // The algorithm for a case being learnt goes under the hint, but only
    // once the clock is running: before that it would give away which case
    // the scramble is of, and telling that is part of what is practised.
    let running = app.timer.is_running();
    let help = app.help().filter(|_| running).map(|(case, alg)| {
        Line::from(vec![
            Span::from(format!("{} · ", cases::tag(case))).dim(),
            Span::from(alg.to_owned()).yellow().bold(),
        ])
    });
    let help_height = if help.is_some() { 2 } else { 0 };
    // The case being done on a smart cube, as the turns so far have left it.
    let busy = app.prompt.is_some() || app.picker.is_some() || app.scramble_menu.is_some();
    let pattern = app.pattern_now().filter(|_| !busy).map(|((set, _), cube)| {
        // As large as leaves room for the time in its smaller
        // lettering, the hint and the gaps between them.
        let taken = stage_lines.len() as u16 + help_height + 7;
        let size = (1..=BIGGEST_CASE)
            .rev()
            .find(|&size| {
                let (width, height) = big_case_size(size);
                width <= area.width && height + taken <= area.height
            })
            .unwrap_or(1);
        big_case_lines(set, &cube, size)
    });
    let pattern_height = pattern.as_ref().map_or(0, |lines| lines.len() as u16 + 1);
    let stage_height = stage_lines.len() as u16;
    let room_for_time = Rect {
        height: area
            .height
            .saturating_sub(stage_height + help_height + pattern_height),
        ..area
    };
    let (time, time_height) = big_time(&text, style, room_for_time);
    let [
        time_area,
        _,
        hint_area,
        pattern_area,
        help_area,
        stages_area,
    ] = Layout::vertical([
        Constraint::Length(time_height),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(pattern_height),
        Constraint::Length(help_height),
        Constraint::Length(stage_height),
    ])
    .flex(Flex::Center)
    .areas(area);
    let stage_lines: Vec<Line> = stage_lines.into_iter().map(Line::from).collect();
    frame.render_widget(Paragraph::new(stage_lines).dim().centered(), stages_area);

    match time {
        Some(big) => frame.render_widget(big, time_area),
        None => frame.render_widget(Line::from(text).style(style).bold().centered(), time_area),
    }
    frame.render_widget(Line::from(hint).dim().centered(), hint_area);
    if let Some(pattern) = pattern {
        // A line's gap under the hint.
        let [_, pattern_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(pattern_area);
        frame.render_widget(Paragraph::new(pattern).centered(), pattern_area);
    }
    if let Some(help) = help {
        // A line's gap under the hint.
        let [_, help_area] = Layout::vertical([Constraint::Length(1); 2]).areas(help_area);
        frame.render_widget(help.centered(), help_area);
    }
}

/// The time in the largest block lettering that fits `area`, and its height.
/// `None` if the area is too small for any, in which case the caller falls
/// back to a single line of ordinary text.
fn big_time(text: &str, style: Style, area: Rect) -> (Option<BigText<'static>>, u16) {
    // Glyphs are 8x8 pixels; these are the cells one glyph takes up.
    let sizes = [(PixelSize::Full, 8, 8), (PixelSize::Quadrant, 4, 4)];
    let glyphs = text.chars().count() as u16;
    // Leave room for the hint underneath.
    let available_height = area.height.saturating_sub(2);

    for (pixel_size, glyph_width, glyph_height) in sizes {
        if glyphs * glyph_width <= area.width && glyph_height <= available_height {
            let big = BigText::builder()
                .pixel_size(pixel_size)
                .style(style)
                .lines([Line::from(text.to_owned())])
                .centered()
                .build();
            return (Some(big), glyph_height);
        }
    }
    (None, 1)
}

/// The solve list, newest first, with the rolling averages as of each solve.
/// Times and averages that set a new session record are highlighted.
fn draw_solves(frame: &mut Frame, app: &App, area: Rect) {
    let title = match app.current_session() {
        Some(session) => format!(" Solves · {} ", truncate(&session.name, TITLE_NAME_WIDTH)),
        None => " Solves ".to_owned(),
    };
    let block = Block::bordered().title(title);
    let visible_rows = block.inner(area).height.saturating_sub(1) as usize;
    // The case of each solve gets a column once any solve has one, headed
    // with the set the cases are of if they are all of one, and as the
    // last layer's if not.
    let cases = &app.solve_cases;
    let mut sets = cases.iter().flatten().map(|&(set, _)| set);
    let cases_title = match sets.next() {
        Some(set) if sets.all(|other| other == set) => Some(set.name().to_lowercase()),
        Some(_) => Some("ll".to_owned()),
        None => None,
    };

    // Row 0 is the newest solve. Scroll just far enough to keep the selected
    // row in view.
    let count = app.solves.len();
    let selected_row = count.saturating_sub(app.selected + 1);
    let first_row = (selected_row + 1).saturating_sub(visible_rows);

    let average = |average: Option<Outcome>| average.map(|a| a.to_string()).unwrap_or_default();
    let stats = &app.stats;
    let rows = (first_row..count).take(visible_rows).map(|row| {
        let index = count - 1 - row;
        // Each cell's text, and whether it was a record.
        let case = cases
            .get(index)
            .copied()
            .flatten()
            .and_then(|(set, number)| set.case(number))
            .map(|case| case.label.clone());
        let mut cells = vec![
            ((index + 1).to_string(), false),
            (app.solves[index].display(), stats.single_records[index]),
            (average(stats.ao5[index]), stats.ao5_records[index]),
            (average(stats.ao12[index]), stats.ao12_records[index]),
        ];
        if cases_title.is_some() {
            cells.push((case.unwrap_or_default(), false));
        }
        let row_style = if index == app.selected {
            Style::new().reversed()
        } else {
            Style::new()
        };
        Row::new(cells.into_iter().map(|(text, is_record)| {
            let style = if is_record {
                RECORD_STYLE
            } else {
                Style::new()
            };
            Line::from(text).style(style).right_aligned()
        }))
        .style(row_style)
    });

    let mut header = vec!["#", "time", "ao5", "ao12"];
    let mut widths = vec![
        Constraint::Length(5),
        Constraint::Length(9),
        Constraint::Length(8),
        Constraint::Length(8),
    ];
    if let Some(title) = &cases_title {
        header.push(title);
        widths.push(Constraint::Length(3));
    }
    let header = header
        .into_iter()
        .map(|title| Line::from(title).right_aligned());
    let table = Table::new(rows, widths)
        .header(Row::new(header).dim())
        .block(block);
    frame.render_widget(table, area);
}

fn draw_stats(frame: &mut Frame, app: &App, area: Rect) {
    let stats = &app.stats;
    let time = |ms: Option<u64>| ms.map(format_ms).unwrap_or_else(|| "–".to_owned());
    let average = |average: Option<Outcome>| {
        average
            .map(|a| a.to_string())
            .unwrap_or_else(|| "–".to_owned())
    };

    let solves = match stats.dnfs {
        0 => stats.count.to_string(),
        dnfs => format!("{} ({dnfs} DNF)", stats.count),
    };
    let row = |label: &'static str, value: String, best: Option<String>| {
        let mut spans = vec![
            Span::from(format!(" {label:<7}")).dim(),
            Span::from(format!("{value:<10}")),
        ];
        if let Some(best) = best {
            spans.push(Span::from("best ").dim());
            spans.push(Span::from(best));
        }
        Line::from(spans)
    };

    let lines = vec![
        row("solves", solves, None),
        row("best", time(stats.best), None),
        row("mean", time(stats.mean), None),
        row(
            "ao5",
            average(stats.current_ao5()),
            Some(average(stats.best_ao5())),
        ),
        row(
            "ao12",
            average(stats.current_ao12()),
            Some(average(stats.best_ao12())),
        ),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Stats ")),
        area,
    );
}

/// The session picker: every session in the file, drawn over the middle of
/// `area`.
fn draw_picker(frame: &mut Frame, app: &App, highlighted: usize, area: Rect) {
    // A row for each session, one for the column headings, and the border.
    let rows = u16::try_from(app.sessions.len()).unwrap_or(u16::MAX);
    let area = area.centered(
        Constraint::Length(PICKER_WIDTH),
        Constraint::Length(rows.saturating_add(3)),
    );
    let block = Block::bordered()
        .title(" Sessions ")
        .padding(Padding::horizontal(1));
    let visible_rows = block.inner(area).height.saturating_sub(1) as usize;

    // Scroll just far enough to keep the highlighted row in view.
    let first_row = (highlighted + 1).saturating_sub(visible_rows);
    let rows = app
        .sessions
        .iter()
        .enumerate()
        .skip(first_row)
        .take(visible_rows)
        .map(|(index, session)| {
            let current = if session.is_current { "●" } else { "" };
            let last_solve = match session.last_solve {
                Some(time) => format_date(time),
                None => "–".to_owned(),
            };
            let style = if index == highlighted {
                Style::new().reversed()
            } else {
                Style::new()
            };
            Row::new([
                Line::from(current),
                Line::from(session.name.as_str()),
                Line::from(session.solves.to_string()).right_aligned(),
                Line::from(last_solve).right_aligned(),
            ])
            .style(style)
        });

    let header = [
        Line::from(""),
        Line::from("session"),
        Line::from("solves").right_aligned(),
        Line::from("last solve").right_aligned(),
    ];
    let widths = [
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(6),
        Constraint::Length(11),
    ];
    let table = Table::new(rows, widths)
        .header(Row::new(header).dim())
        .block(block);
    frame.render_widget(Clear, area);
    frame.render_widget(table, area);
}

/// The cases worth showing stats for, as a set and indexes into its cases:
/// those the session's scrambles are for, and any others of that set it has
/// solves of. A session whose scrambles aren't for cases shows the first
/// set it has solves of.
fn shown_cases(app: &App) -> (CaseSet, Vec<usize>) {
    let has_solves = |set: CaseSet| app.case_stats(set).iter().any(|stats| stats.solves > 0);
    let practised = app.scramble_choice.practised();
    let set = match practised {
        Some((set, _)) => set,
        None => CaseSet::ALL
            .into_iter()
            .find(|&set| has_solves(set))
            .unwrap_or(CaseSet::Oll),
    };
    let chosen = practised.map_or(&[][..], |(_, chosen)| chosen);
    let stats = app.case_stats(set);
    let shown = set
        .cases()
        .iter()
        .enumerate()
        .filter(|&(index, case)| stats[index].solves > 0 || chosen.contains(&case.number))
        .map(|(index, _)| index)
        .collect();
    (set, shown)
}

/// How wide a column of a set's cases is: wider if a smart cube has timed
/// how long any of them took to recognise.
fn case_column_width(app: &App, set: CaseSet) -> u16 {
    let recognised = app.case_recognition(set).iter().any(Option::is_some);
    CASE_COLUMN_WIDTH
        + if recognised {
            CASE_RECOGNITION_WIDTH
        } else {
            0
        }
}

/// How the panel of cases is laid out: in columns, filled one after another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CasesLayout {
    columns: usize,
    rows: usize,
}

impl CasesLayout {
    /// The layout for this many cases, in columns this wide, under a clock
    /// that has `area` to share with them: as few columns as keep the rows to `CASES_MAX_ROWS`,
    /// and more rows than that if there is the height for them but not the
    /// width for the columns. `None` if there are no cases or no room.
    fn fit(cases: usize, column_width: u16, area: Rect) -> Option<Self> {
        let room = area.height.saturating_sub(CLOCK_MIN_HEIGHT + 3) as usize;
        if cases == 0 || room == 0 {
            return None;
        }
        let max_columns = (area.width.saturating_sub(4) / column_width).max(1) as usize;
        let columns = cases.div_ceil(room.min(CASES_MAX_ROWS)).min(max_columns);
        let rows = cases.div_ceil(columns).min(room);
        Some(Self { columns, rows })
    }
}

/// How the solves of each case in `cases` have gone in this session: how
/// many, how many of them DNFs, the best, the mean of them all, the mean of
/// the latest, the chance the case would be remembered now, and, if a smart
/// cube has timed it, the mean time taken to recognise the case lately.
fn draw_cases(
    frame: &mut Frame,
    app: &App,
    set: CaseSet,
    cases: &[usize],
    layout: CasesLayout,
    area: Rect,
) {
    let fit = layout.columns * layout.rows;
    let note = if fit < cases.len() {
        format!(" {fit} of {} cases ", cases.len())
    } else {
        String::new()
    };
    let block = Block::bordered()
        .title(format!(" {} cases ", set.name()))
        .title_bottom(Line::from(note).dim().right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // With one column there is room to say what each case is called.
    let name_width = if layout.columns == 1 {
        CASE_NAME_WIDTH
    } else {
        0
    };
    let column_width = case_column_width(app, set);
    let recognised = column_width > CASE_COLUMN_WIDTH;
    let entry =
        |number: &str,
         name: &str,
         [solves, dnfs, best, mean, recent, recall, recognition]: [&str; 7]| {
            let name = match name_width {
                0 => String::new(),
                width => format!(" {:<width$}", truncate(name, width)),
            };
            // Numbers line up on the right, and letters on the left.
            let number = match set {
                CaseSet::Oll => format!("{number:>2}"),
                CaseSet::Pll => format!("{number:<2}"),
            };
            let recognition = match recognised {
                true => format!(" {recognition:>6}"),
                false => String::new(),
            };
            format!(
                "{number}{name} {solves:>3} {dnfs:>3} {best:>6} {mean:>6} {recent:>6} {recall:>4}{recognition}"
            )
        };
    let recent = format!("last{}", cases::RECENT);
    let count = |count: usize| match count {
        0 => String::new(),
        count => count.to_string(),
    };
    let time = |ms: Option<u64>| ms.map(format_ms).unwrap_or_default();
    let recall = |case| match app.case_recall(case) {
        Some(recall) => format!("{:.0}%", recall * 100.0),
        None => String::new(),
    };

    let width = column_width + name_width as u16;
    let columns = Layout::horizontal(vec![Constraint::Length(width); layout.columns]).split(inner);
    for (column, &column_area) in cases.chunks(layout.rows).zip(columns.iter()) {
        let header = entry(
            "#",
            "case",
            ["n", "dnf", "best", "mean", &recent, "mem", "reco"],
        );
        let header = Line::from(header).dim();
        let rows = column.iter().map(|&index| {
            let stats = app.case_stats(set)[index];
            let case = &set.cases()[index];
            Line::from(entry(
                &case.label,
                case.shape,
                [
                    &count(stats.solves),
                    &count(stats.dnfs),
                    &time(stats.best),
                    &time(stats.mean),
                    &time(stats.recent),
                    &recall((set, case.number)),
                    &time(app.case_recognition(set)[index]),
                ],
            ))
        });
        let lines: Vec<Line> = std::iter::once(header).chain(rows).collect();
        frame.render_widget(Paragraph::new(lines), column_area);
    }
}

/// How many of the cases of F2L there is room to list under a clock that
/// has `area` to share with them.
fn f2l_rows(app: &App, area: Rect) -> u16 {
    let room = area.height.saturating_sub(CLOCK_MIN_HEIGHT + 3) as usize;
    app.f2l_stats().len().min(room).min(F2L_MAX_ROWS) as u16
}

/// How the cases of F2L have gone in this session's solves on a smart
/// cube, the slowest first: how often each came up, the mean time it took,
/// how much of that went by before its first turn, how many quarter turns
/// it took, and how many a short way of doing it takes.
fn draw_f2l(frame: &mut Frame, app: &App, rows: usize, area: Rect) {
    let stats = app.f2l_stats();
    let note = if rows < stats.len() {
        format!(" the slowest {rows} of {} cases ", stats.len())
    } else {
        " slowest first ".to_owned()
    };
    let block = Block::bordered()
        .title(" F2L cases ")
        .title_bottom(Line::from(note).dim().right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // The numbers come first, and what there is room for of the words.
    let entry = |[number, count, mean, look, turns, short]: [&str; 6], way: &str, case: &str| {
        format!(
            "{number:>2} {count:>3} {mean:>6} {look:>6} {turns:>5} {short:>5}  {way:<F2L_WAY_WIDTH$}  {case}"
        )
    };
    let numbers = ["#", "n", "mean", "look", "turns", "short"];
    let header = Line::from(entry(numbers, "a short way", "case")).dim();
    let rows = stats.iter().take(rows).map(|stats| {
        let number = f2l::number(stats.case).map(|number| number.to_string());
        let short = f2l::solution_turns(stats.case).map(|turns| turns.to_string());
        Line::from(entry(
            [
                number.as_deref().unwrap_or("–"),
                &stats.count.to_string(),
                &format_ms(stats.mean),
                &format_ms(stats.look),
                &format!("{}.{}", stats.turns / 10, stats.turns % 10),
                short.as_deref().unwrap_or(""),
            ],
            f2l::solution(stats.case).unwrap_or(""),
            &f2l::label(stats.case),
        ))
    });
    let lines: Vec<Line> = std::iter::once(header).chain(rows).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// The menu for choosing what scrambles are of, drawn over the middle of
/// `area`: a tab for each type, and under them what the open tab has to
/// choose from.
fn draw_scramble_menu(frame: &mut Frame, app: &App, menu: &ScrambleMenu, area: Rect) {
    let area = area.centered(
        Constraint::Length(SCRAMBLE_MENU_WIDTH),
        Constraint::Length(SCRAMBLE_MENU_HEIGHT),
    );
    let chosen = |set| menu.list(set).chosen.iter().filter(|&&on| on).count();
    let note = match menu.tab.case_set().map(chosen) {
        None => String::new(),
        Some(0) => " none chosen: every case comes up ".to_owned(),
        Some(count) => format!(" {count} chosen "),
    };
    let block = Block::bordered()
        .title(" Scramble ")
        .title_bottom(Line::from(note).dim().right_aligned())
        .padding(Padding::horizontal(1));
    let [tabs_area, _, tab_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(block.inner(area));
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);

    let tabs = ScrambleType::ALL.into_iter().flat_map(|tab| {
        let name = Span::from(format!(" {} ", tab.name()));
        let name = if tab == menu.tab {
            name.bold().reversed()
        } else {
            name.dim()
        };
        [name, Span::from(" ")]
    });
    frame.render_widget(Line::from_iter(tabs), tabs_area);

    match menu.tab.case_set() {
        None => frame.render_widget(
            Paragraph::new("Scrambles of the whole cube, from a random state.").dim(),
            tab_area,
        ),
        Some(set) => draw_cases_tab(frame, app, menu, set, tab_area),
    }
}

/// The list of a set's cases with how the solves of each have gone, and a
/// picture of the highlighted one beside it.
fn draw_cases_tab(frame: &mut Frame, app: &App, menu: &ScrambleMenu, set: CaseSet, area: Rect) {
    let [list_area, case_area] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(CASE_WIDTH)]).areas(area);
    let list = menu.list(set);
    let cases = set.cases();

    // Scroll to keep the highlighted row in the middle where that's
    // possible, so the cases either side of it can be seen.
    let visible_rows = list_area.height.saturating_sub(1) as usize;
    let first_row = list
        .highlighted
        .saturating_sub(visible_rows / 2)
        .min(cases.len().saturating_sub(visible_rows));
    let time = |ms: Option<u64>| ms.map(format_ms).unwrap_or_default();
    // Numbers line up on the right, and letters on the left.
    let label = |label: &str| match set {
        CaseSet::Oll => Line::from(label.to_owned()).right_aligned(),
        CaseSet::Pll => Line::from(label.to_owned()),
    };
    let rows = cases
        .iter()
        .enumerate()
        .skip(first_row)
        .take(visible_rows)
        .map(|(index, case)| {
            let tick = if list.chosen[index] { "✓" } else { "" };
            let learning = if app.algs.is_learning((set, case.number)) {
                "?"
            } else {
                ""
            };
            let style = if index == list.highlighted {
                Style::new().reversed()
            } else {
                Style::new()
            };
            let stats = app.case_stats(set)[index];
            let solves = match stats.solves {
                0 => String::new(),
                solves => solves.to_string(),
            };
            Row::new([
                Line::from(tick).green(),
                Line::from(learning).yellow(),
                label(&case.label),
                Line::from(case.shape),
                Line::from(solves).right_aligned(),
                Line::from(time(stats.best)).right_aligned(),
                Line::from(time(stats.mean)).right_aligned(),
                Line::from(time(stats.recent)).right_aligned(),
            ])
            .style(style)
        });
    let header = [
        Line::from(""),
        Line::from(""),
        label("#"),
        Line::from("case"),
        Line::from("solves").right_aligned(),
        Line::from("best").right_aligned(),
        Line::from("mean").right_aligned(),
        Line::from(format!("last{}", cases::RECENT)).right_aligned(),
    ];
    let widths = [
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(6),
        Constraint::Length(6),
        Constraint::Length(6),
        Constraint::Length(6),
    ];
    let table = Table::new(rows, widths).header(Row::new(header).dim());
    frame.render_widget(table, list_area);

    let Some(case) = cases.get(list.highlighted) else {
        return;
    };
    let picture = match set {
        CaseSet::Oll => oll::case(case.number).map(|case| diagram_lines(&case.diagram)),
        CaseSet::Pll => pll::case(case.number).map(|case| picture_lines(&case.picture)),
    };
    let [diagram_area, _, alg_area, note_area] = Layout::vertical([
        Constraint::Length(5),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(case_area.inner(Margin::new(1, 1)));
    frame.render_widget(
        Paragraph::new(picture.unwrap_or_default()).centered(),
        diagram_area,
    );
    frame.render_widget(
        Paragraph::new(app.algs.alg((set, case.number)))
            .dim()
            .centered()
            .wrap(Wrap { trim: true }),
        alg_area,
    );
    let own = app.algs.own((set, case.number)).map(|_| "your alg");
    let learning = app
        .algs
        .is_learning((set, case.number))
        .then_some("learning: alg shown");
    let notes = [own, learning].into_iter().flatten().map(Line::from);
    frame.render_widget(
        Paragraph::new(Vec::from_iter(notes)).yellow().centered(),
        note_area,
    );
}

/// The largest a case is drawn under the clock: how many rows of the screen
/// each sticker of the top face takes.
const BIGGEST_CASE: u16 = 4;

/// How wide and how tall `big_case_lines` draws a case at a size.
fn big_case_size(size: u16) -> (u16, u16) {
    if size < 2 {
        return (10, 5);
    }
    // Three stickers and the gaps after them, between two bars, which are
    // a little over half as wide as a sticker and two rows deep.
    (3 * (2 * size + 1) + 2 * (size + 1) + 1, 3 * size + 4)
}

/// A case seen from above, drawn large for doing on a smart cube: each
/// sticker a block of solid colour with a gap round it, and the stickers on
/// the sides of the top layer as bars beside the face. An OLL case is in
/// yellow and grey alone, since only which stickers are yellow matters to
/// it, and a PLL case has the colours of its sides. At the smallest size it
/// is drawn as it is in the scramble menu.
fn big_case_lines(set: CaseSet, cube: &kewb::CubieCube, size: u16) -> Vec<Line<'static>> {
    let stickers = oll::top_layer(cube);
    if size < 2 {
        return match set {
            CaseSet::Oll => diagram_lines(&oll::diagram(cube)),
            CaseSet::Pll => picture_lines(&stickers),
        };
    }
    // Colours from the 256 every terminal has, which are the same whatever
    // its theme makes of the first sixteen.
    let yellow = Color::Indexed(226);
    let colour = |row: usize, column: usize| -> Option<Color> {
        let sticker = stickers[row][column]?;
        let on_top = (1..4).contains(&row) && (1..4).contains(&column);
        Some(match (set, sticker) {
            (_, Sticker::U) => yellow,
            (CaseSet::Oll, _) if on_top => Color::Indexed(238),
            (CaseSet::Oll, _) => return None,
            (CaseSet::Pll, Sticker::F) => Color::Indexed(40),
            (CaseSet::Pll, Sticker::R) => ORANGE,
            (CaseSet::Pll, Sticker::B) => Color::Indexed(27),
            (CaseSet::Pll, Sticker::L) => Color::Indexed(196),
            (CaseSet::Pll, Sticker::D) => Color::Indexed(255),
        })
    };

    let size = usize::from(size);
    let mut lines = Vec::new();
    for row in 0..5 {
        // A row of the face is `size` rows of the screen, the last of them
        // filled only in its top half, which leaves a gap under it. A row
        // of bars is two rows of the screen, likewise.
        let rows = if (1..4).contains(&row) { size } else { 2 };
        for part in 0..rows {
            let fill = if part + 1 == rows { "▀" } else { "█" };
            let spans = (0..5).flat_map(|column| {
                let width = if (1..4).contains(&column) {
                    2 * size
                } else {
                    size + 1
                };
                let cell = match colour(row, column) {
                    Some(colour) => Span::styled(fill.repeat(width), Style::new().fg(colour)),
                    None => Span::from(" ".repeat(width)),
                };
                // A column's gap after every sticker but the last.
                [cell, Span::from(if column < 4 { " " } else { "" })]
            });
            lines.push(Line::from_iter(spans));
        }
    }
    lines
}

/// A case seen from above, two columns to a sticker. The top face is solid:
/// yellow where it is oriented and grey where it isn't. Around it, a thin
/// yellow bar marks each sticker that should be on top but faces sideways.
fn diagram_lines(diagram: &Diagram) -> Vec<Line<'static>> {
    let yellow = Style::new().fg(Color::Yellow);
    let grey = Style::new().fg(Color::DarkGray);

    diagram
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            let spans = cells.iter().enumerate().map(|(column, &on)| {
                // The bars hug the face they are beside.
                let bar = match (row, column) {
                    (0, _) => "▄▄",
                    (4, _) => "▀▀",
                    (_, 0) => " █",
                    (_, 4) => "█ ",
                    _ => "██",
                };
                let on_top = (1..4).contains(&row) && (1..4).contains(&column);
                match (on, on_top) {
                    (true, _) => Span::styled(bar, yellow),
                    (false, true) => Span::styled("░░", grey),
                    (false, false) => Span::from("  "),
                }
            });
            Line::from_iter(spans)
        })
        .collect()
}

/// A PLL case seen from above, drawn as an OLL case is. The top face is
/// all yellow, and the bars around it are the colours of the stickers on
/// the sides of the top layer, which is what tells the cases apart.
fn picture_lines(picture: &Picture) -> Vec<Line<'static>> {
    // The cube held as for the OLL cases, yellow on top, and with green
    // at the front.
    let colour = |sticker: Sticker| match sticker {
        Sticker::U => Color::Yellow,
        Sticker::F => Color::Green,
        Sticker::R => ORANGE,
        Sticker::B => Color::Blue,
        Sticker::L => Color::Red,
        Sticker::D => Color::White,
    };
    picture
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            let spans = cells.iter().enumerate().map(|(column, &sticker)| {
                let bar = match (row, column) {
                    (0, _) => "▄▄",
                    (4, _) => "▀▀",
                    (_, 0) => " █",
                    (_, 4) => "█ ",
                    _ => "██",
                };
                match sticker {
                    Some(sticker) => Span::styled(bar, Style::new().fg(colour(sticker))),
                    None => Span::from("  "),
                }
            });
            Line::from_iter(spans)
        })
        .collect()
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let line = match (&app.prompt, &app.error) {
        (Some(Prompt::Name(name)), _) => return draw_name_prompt(frame, app, name, area),
        (Some(Prompt::Alg(alg)), _) => return draw_alg_prompt(frame, alg, area),
        (Some(Prompt::Confirm(action)), _) => Line::from(question(app, *action)).yellow(),
        (None, Some(error)) => Line::from(format!(" {error}")).red(),
        (None, None) if app.picker.is_some() => Line::from(
            " ↑↓ select · enter switch · n new · m merge into current · r rename · x delete · esc close",
        )
        .dim(),
        (None, None) if app.scramble_menu.is_some() => {
            let tab = app.scramble_menu.as_ref().map(|menu| menu.tab);
            Line::from(match tab.and_then(ScrambleType::case_set) {
                Some(CaseSet::Oll) => {
                    " ←→ type · ↑↓ case · space pick · a all · c clear · 1-57 jump · e alg · ? learn · enter use · esc cancel"
                }
                Some(CaseSet::Pll) => {
                    " ←→ type · ↑↓ case · space pick · a all · c clear · e alg · ? learn · enter use · esc cancel"
                }
                None => " ←→ type · enter use · esc cancel",
            })
            .dim()
        }
        (None, None) if app.cube_live() => Line::from(
            " ↑↓ select · 2 +2 · d DNF · x delete · n next · s sessions · t scramble · b drop cube · z cube is solved · q quit",
        )
        .dim(),
        (None, None) => Line::from(
            " ↑↓ select · 2 +2 · d DNF · x delete · n next · p split · s sessions · t scramble · b cube · q quit",
        )
        .dim(),
    };
    frame.render_widget(line, area);
}

/// What is asked before doing something that can't be undone.
fn question(app: &App, action: Confirm) -> String {
    let (question, verb) = match action {
        Confirm::DeleteSolve => {
            let solve = app
                .selected_solve()
                .map(|solve| solve.display())
                .unwrap_or_default();
            (
                format!("Delete solve {} ({solve})?", app.selected + 1),
                "delete",
            )
        }
        Confirm::DeleteSession(id) => {
            let (name, solves) = describe_session(app, id);
            (
                format!("Delete session \"{name}\" and its {solves}?"),
                "delete",
            )
        }
        Confirm::MergeSession(id) => {
            let (name, solves) = describe_session(app, id);
            let current = app
                .current_session()
                .map(|session| session.name.as_str())
                .unwrap_or_default();
            (
                format!("Merge \"{name}\" ({solves}) into \"{current}\"?"),
                "merge",
            )
        }
    };
    format!(" {question} y to {verb}, any other key to cancel")
}

/// A session's name, and how many solves it has in words.
fn describe_session(app: &App, id: SessionId) -> (&str, String) {
    let Some(session) = app.session(id) else {
        return ("", "0 solves".to_owned());
    };
    let solves = match session.solves {
        1 => "1 solve".to_owned(),
        solves => format!("{solves} solves"),
    };
    (&session.name, solves)
}

/// A session name being typed, with the cursor after it. Until something is
/// typed, the name that enter will give is shown in its place.
fn draw_name_prompt(frame: &mut Frame, app: &App, name: &NamePrompt, area: Rect) {
    let label = match name.purpose {
        NameFor::NewSession => " New session name: ".to_owned(),
        NameFor::Split => {
            let (first, last) = (app.selected + 1, app.solves.len());
            let solves = if first == last {
                format!("solve {first}")
            } else {
                format!("solves {first}–{last}")
            };
            format!(" Move {solves} to a new session named: ")
        }
        NameFor::Rename(id) => format!(" Rename \"{}\" to: ", describe_session(app, id).0),
    };
    let label = Span::from(label).yellow();
    let typed = Span::from(name.input.as_str()).bold();
    let cursor = area
        .x
        .saturating_add((label.width() + typed.width()) as u16);

    let mut spans = vec![label, typed];
    if name.input.is_empty() {
        spans.push(Span::from(name.default.as_str()).dim());
    }
    spans.push(Span::from("   enter to accept · esc to cancel").dim());
    frame.render_widget(Line::from(spans), area);
    if cursor < area.right() && area.height > 0 {
        frame.set_cursor_position((cursor, area.y));
    }
}

/// The user's algorithm for a case being typed, with the cursor after it.
/// Until something is typed, the algorithm the case comes with is shown in
/// its place, which is what enter will go back to.
fn draw_alg_prompt(frame: &mut Frame, alg: &AlgPrompt, area: Rect) {
    let (set, number) = alg.case;
    let label = Span::from(format!(" Your alg for {}: ", cases::tag(alg.case))).yellow();
    let typed = Span::from(alg.input.as_str()).bold();
    let cursor = area
        .x
        .saturating_add((label.width() + typed.width()) as u16);

    let mut spans = vec![label, typed];
    if alg.input.is_empty() {
        let built_in = set.case(number).map_or("", |case| case.alg);
        spans.push(Span::from(built_in).dim());
    }
    spans.push(match &alg.problem {
        Some(problem) => Span::from(format!("   {problem}")).red(),
        None => Span::from("   enter to accept · esc to cancel").dim(),
    });
    frame.render_widget(Line::from(spans), area);
    if cursor < area.right() && area.height > 0 {
        frame.set_cursor_position((cursor, area.y));
    }
}

/// The local date of a Unix time, as in `8 Dec 2026`.
fn format_date(timestamp: i64) -> String {
    match DateTime::from_timestamp(timestamp, 0) {
        Some(time) => time.with_timezone(&Local).format("%-d %b %Y").to_string(),
        None => "–".to_owned(),
    }
}

/// `text` cut down to `width` characters, the last of them an ellipsis if
/// anything was cut.
fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// The path with the home directory shortened to `~`.
fn display_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scramble::{ScrambleQueue, Scrambler};
    use crate::solve::{Penalty, Solve};
    use crate::storage::SolveFile;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Cell;
    use ratatui::layout::Position;
    use std::time::Duration;

    struct Fixed;

    impl Scrambler for Fixed {
        fn next_scramble(&mut self) -> String {
            "R U R' U' F2 D".to_owned()
        }
    }

    fn app_with(solves: Vec<Solve>) -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (file, _) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
        (app_on(file, solves), dir)
    }

    /// An app opened on a solves file with these contents.
    fn app_with_file(contents: &str) -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solves.txt");
        std::fs::write(&path, contents).unwrap();
        let (file, solves) = SolveFile::open(path).unwrap();
        (app_on(file, solves), dir)
    }

    fn app_on(file: SolveFile, solves: Vec<Solve>) -> App {
        let scrambles = ScrambleQueue::spawn(|| Fixed);
        let mut app = App::new(file, solves, scrambles, Duration::from_millis(300), true);
        while app.scramble.is_none() {
            std::thread::sleep(Duration::from_millis(1));
            app.tick(Instant::now());
        }
        app
    }

    /// A session called "morning" with three solves and one called "evening"
    /// with one, the first of them current.
    const TWO_SESSIONS: &str = concat!(
        r#"{"session1":[[[0,10000],"A","",1796000000],[[0,11000],"A","",1796000100],"#,
        r#"[[0,12000],"A","",1796000200]],"#,
        r#""session2":[[[0,20000],"B","",1796300000]],"#,
        r#""properties":{"sessionN":2,"sessionData":"{"#,
        r#"\"1\":{\"name\":\"morning\",\"opt\":{},\"rank\":1},"#,
        r#"\"2\":{\"name\":\"evening\",\"opt\":{},\"rank\":2}}"}}"#,
    );

    fn press(app: &mut App, keys: &str) {
        for c in keys.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                c => KeyCode::Char(c),
            };
            let key = KeyEvent::new(code, KeyModifiers::NONE);
            app.handle_event(Event::Key(key), Instant::now());
        }
    }

    fn solve(time_ms: u64, penalty: Penalty) -> Solve {
        Solve {
            time_ms,
            penalty,
            scramble: "R U".to_owned(),
            comment: String::new(),
            timestamp: 0,
        }
    }

    /// Renders the app and returns each line of the screen as text, keeping
    /// only the cells `keep` accepts. Runs of spaces are collapsed so
    /// assertions don't depend on exact column widths.
    fn render_cells(
        app: &App,
        width: u16,
        height: u16,
        keep: impl Fn(&Cell) -> bool,
    ) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, Instant::now()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                let line: String = (0..width)
                    .map(|x| &buffer[(x, y)])
                    .filter(|cell| keep(cell))
                    .map(Cell::symbol)
                    .collect();
                line.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .collect()
    }

    /// The whole screen as text.
    fn render(app: &App, width: u16, height: u16) -> String {
        render_cells(app, width, height, |_| true).join("\n")
    }

    /// The text drawn in the record highlight, one entry per line that has any.
    fn highlighted(app: &App, width: u16, height: u16) -> Vec<String> {
        let is_highlighted = |cell: &Cell| cell.fg == Color::Green;
        let mut lines = render_cells(app, width, height, is_highlighted);
        lines.retain(|line| !line.is_empty());
        lines
    }

    #[test]
    fn shows_the_scramble_solves_and_stats() {
        let solves = vec![
            solve(61_230, Penalty::None),
            solve(10_000, Penalty::PlusTwo),
            solve(20_000, Penalty::Dnf),
            solve(30_000, Penalty::None),
            solve(40_000, Penalty::None),
        ];
        let (app, _dir) = app_with(solves);

        let screen = render(&app, 100, 30);

        assert!(screen.contains("R U R' U' F2 D"), "{screen}");
        assert!(
            screen.contains("hold space, then release to start"),
            "{screen}"
        );
        // Number, time, then the ao5 as of that solve.
        assert!(screen.contains("│ 5 40.00 43.74 │"), "{screen}");
        assert!(screen.contains("│ 3 DNF │"), "{screen}");
        assert!(screen.contains("│ 2 12.00+ │"), "{screen}");
        assert!(screen.contains("│ 1 1:01.23 │"), "{screen}");
        assert!(screen.contains("solves 5 (1 DNF)"), "{screen}");
        assert!(screen.contains("best 12.00"), "{screen}");
        assert!(screen.contains("mean 35.81"), "{screen}");
        assert!(screen.contains("ao5 43.74 best 43.74"), "{screen}");
        assert!(screen.contains("ao12 – best –"), "{screen}");
    }

    #[test]
    fn highlights_times_and_averages_that_were_records() {
        let times = [
            30_000, 30_000, 30_000, 30_000, 30_000, 20_000, 20_000, 40_000,
        ];
        let solves = times.map(|ms| solve(ms, Penalty::None)).to_vec();
        let (app, _dir) = app_with(solves);

        // Newest first. Solve 8 sets no records. Solve 7 only ties the best
        // single but brings the ao5 down to 26.67. Solve 6 is the first time
        // to beat 30.00.
        assert_eq!(highlighted(&app, 100, 30), ["26.67", "20.00"]);
    }

    #[test]
    fn nothing_is_highlighted_without_records() {
        let solves = vec![solve(30_000, Penalty::None); 6];
        let (app, _dir) = app_with(solves);

        assert_eq!(highlighted(&app, 100, 30), Vec::<String>::new());
    }

    #[test]
    fn scrolls_to_keep_the_selected_solve_visible() {
        let solves = (1..=50).map(|n| solve(n * 1000, Penalty::None)).collect();
        let (mut app, _dir) = app_with(solves);

        let screen = render(&app, 100, 20);
        assert!(screen.contains("│ 50 50.00"), "{screen}");
        assert!(!screen.contains("│ 1 1.00"), "{screen}");

        app.selected = 0;
        let screen = render(&app, 100, 20);
        assert!(screen.contains("│ 1 1.00"), "{screen}");
        assert!(!screen.contains("│ 50 50.00"), "{screen}");
    }

    #[test]
    fn asks_before_deleting() {
        let (mut app, _dir) = app_with(vec![solve(12_340, Penalty::None)]);
        app.prompt = Some(Prompt::Confirm(Confirm::DeleteSolve));

        let screen = render(&app, 100, 20);

        assert!(screen.contains("Delete solve 1 (12.34)?"), "{screen}");
    }

    #[test]
    fn names_the_current_session_above_its_solves() {
        let (app, _dir) = app_with_file(TWO_SESSIONS);
        assert!(render(&app, 100, 30).contains("┌ Solves · morning ─"));

        let (mut app, _dir) = app_with(vec![]);
        press(&mut app, "sr");
        press(&mut app, " and a name that goes on and\n");
        let screen = render(&app, 100, 30);
        assert!(
            screen.contains("┌ Solves · zvtimer and a name that… ─"),
            "{screen}"
        );
    }

    #[test]
    fn the_picker_lists_every_session() {
        let (mut app, _dir) = app_with_file(TWO_SESSIONS);
        assert!(!render(&app, 100, 30).contains("Sessions"));

        press(&mut app, "sj");
        let screen = render(&app, 100, 30);

        assert!(screen.contains("┌ Sessions ─"), "{screen}");
        assert!(screen.contains("session solves last solve"), "{screen}");
        let morning = format!("│ ● morning 3 {} │", format_date(1_796_000_200));
        let evening = format!("│ evening 1 {} │", format_date(1_796_300_000));
        assert!(screen.contains(&morning), "{screen}");
        assert!(screen.contains(&evening), "{screen}");
        assert!(
            screen.contains("enter switch · n new · m merge"),
            "{screen}"
        );

        // The highlight is on the second session, not the current one.
        let reversed = |cell: &Cell| cell.modifier.contains(Modifier::REVERSED);
        let highlighted = render_cells(&app, 100, 30, reversed).join("\n");
        assert!(highlighted.contains("evening"), "{highlighted}");
        assert!(!highlighted.contains("morning"), "{highlighted}");
    }

    #[test]
    fn a_session_without_solves_has_no_last_solve() {
        let (mut app, _dir) = app_with(vec![]);
        press(&mut app, "s");

        let screen = render(&app, 100, 30);

        assert!(screen.contains("│ ● zvtimer 0 – │"), "{screen}");
    }

    #[test]
    fn the_picker_scrolls_to_keep_the_highlight_visible() {
        let mut file = serde_json::Map::new();
        for id in 1..=30 {
            file.insert(format!("session{id}"), serde_json::json!([]));
        }
        file.insert(
            "properties".to_owned(),
            serde_json::json!({ "sessionN": 30 }),
        );
        let (mut app, _dir) = app_with_file(&serde_json::Value::Object(file).to_string());
        press(&mut app, "s");

        let screen = render(&app, 100, 16);
        assert!(screen.contains("│ ● zvtimer 0 – │"), "{screen}");
        assert!(!screen.contains("│ 30 0 – │"), "{screen}");

        press(&mut app, &"j".repeat(29));
        let screen = render(&app, 100, 16);
        assert!(screen.contains("│ 30 0 – │"), "{screen}");
        assert!(!screen.contains("│ ● zvtimer 0 – │"), "{screen}");
    }

    #[test]
    fn asks_before_merging_or_deleting_a_session() {
        let (mut app, _dir) = app_with_file(TWO_SESSIONS);

        press(&mut app, "sjm");
        let screen = render(&app, 100, 20);
        assert!(
            screen.contains("Merge \"evening\" (1 solve) into \"morning\"? y to merge"),
            "{screen}"
        );

        press(&mut app, "nkx");
        let screen = render(&app, 100, 20);
        assert!(
            screen.contains("Delete session \"morning\" and its 3 solves? y to delete"),
            "{screen}"
        );
    }

    #[test]
    fn asks_for_a_name_showing_the_one_enter_will_give() {
        let (mut app, _dir) = app_with_file(TWO_SESSIONS);

        press(&mut app, "sn");
        let Some(Prompt::Name(name)) = &app.prompt else {
            panic!("expected a name prompt");
        };
        let today = name.default.clone();
        let screen = render(&app, 100, 20);
        assert!(
            screen.contains(&format!("New session name: {today} enter to accept")),
            "{screen}"
        );

        press(&mut app, "3x3");
        let screen = render(&app, 100, 20);
        assert!(
            screen.contains("New session name: 3x3 enter to accept"),
            "{screen}"
        );
        assert!(!screen.contains(&today), "{screen}");
    }

    #[test]
    fn puts_the_cursor_after_the_name_being_typed() {
        let (mut app, _dir) = app_with(vec![]);
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        let mut cursor_after_drawing = |app: &App| {
            terminal
                .draw(|frame| draw(frame, app, Instant::now()))
                .unwrap();
            terminal.get_cursor_position().unwrap()
        };

        press(&mut app, "sn");
        let label = " New session name: ".len() as u16;
        assert_eq!(cursor_after_drawing(&app), Position::new(label, 19));

        press(&mut app, "abc");
        assert_eq!(cursor_after_drawing(&app), Position::new(label + 3, 19));
    }

    #[test]
    fn says_which_solves_a_split_will_move() {
        let solves = vec![solve(10_000, Penalty::None); 5];
        let (mut app, _dir) = app_with(solves);

        press(&mut app, "jjp");
        let screen = render(&app, 100, 20);
        assert!(
            screen.contains("Move solves 3–5 to a new session named:"),
            "{screen}"
        );

        press(&mut app, "\n");
        press(&mut app, "p");
        let screen = render(&app, 100, 20);
        assert!(
            screen.contains("Move solve 3 to a new session named:"),
            "{screen}"
        );
    }

    #[test]
    fn renaming_starts_from_the_name_a_session_has() {
        let (mut app, _dir) = app_with_file(TWO_SESSIONS);

        press(&mut app, "sjr");
        let screen = render(&app, 100, 20);

        assert!(
            screen.contains("Rename \"evening\" to: evening enter to accept"),
            "{screen}"
        );
    }

    #[test]
    fn shows_what_went_wrong_in_the_picker() {
        let (mut app, _dir) = app_with(vec![]);

        press(&mut app, "sx");
        let screen = render(&app, 100, 20);

        assert!(
            screen.contains("The only session can't be deleted"),
            "{screen}"
        );
    }

    #[test]
    fn the_scramble_menu_has_a_tab_for_each_type() {
        let (mut app, _dir) = app_with(vec![]);
        assert!(render(&app, 100, 30).contains("┌ Scramble · 3x3x3 ─"));
        let reversed = |cell: &Cell| cell.modifier.contains(Modifier::REVERSED);

        press(&mut app, "t");
        let screen = render(&app, 100, 30);
        assert!(screen.contains("┌ Scramble ─"), "{screen}");
        assert!(screen.contains("│ 3x3x3 OLL"), "{screen}");
        assert!(screen.contains("Scrambles of the whole cube"), "{screen}");
        assert!(
            screen.contains("←→ type · enter use · esc cancel"),
            "{screen}"
        );
        assert!(!screen.contains("hold space"), "{screen}");
        assert!(!screen.contains("Cross: Sune"), "{screen}");
        assert_eq!(render_cells(&app, 100, 30, reversed).join(""), "3x3x3");

        press(&mut app, "l");
        let screen = render(&app, 100, 30);
        assert!(
            screen.contains("# case solves best mean last12"),
            "{screen}"
        );
        assert!(screen.contains("1 Dot"), "{screen}");
        assert!(
            screen.contains("none chosen: every case comes up"),
            "{screen}"
        );
        assert!(screen.contains("space pick · a all"), "{screen}");
        assert!(!screen.contains("Scrambles of the whole cube"), "{screen}");
    }

    #[test]
    fn the_oll_tab_shows_the_highlighted_case() {
        let (mut app, _dir) = app_with(vec![]);

        press(&mut app, "tl27 ");
        let screen = render(&app, 100, 30);

        assert!(screen.contains("1 chosen"), "{screen}");
        assert!(screen.contains("✓ 27 Cross: Sune"), "{screen}");
        assert!(screen.contains("26 Cross: Antisune"), "{screen}");
        assert!(screen.contains("R U R' U R U2 R'"), "{screen}");

        // The case's picture: its top colour is drawn in yellow.
        let yellow = |cell: &Cell| cell.fg == Color::Yellow;
        let mut picture = render_cells(&app, 100, 30, yellow);
        picture.retain(|line| !line.is_empty());
        assert_eq!(picture, ["▄▄", "███", "██████", "████", "▀▀"]);

        let reversed = |cell: &Cell| cell.modifier.contains(Modifier::REVERSED);
        let mut highlighted = render_cells(&app, 100, 30, reversed);
        highlighted.retain(|line| !line.is_empty());
        assert_eq!(highlighted, ["OLL", "✓ 27 Cross: Sune"]);
    }

    #[test]
    fn pll_cases_are_shown_as_oll_cases_are() {
        let t_perm = Solve {
            comment: "PLL T".to_owned(),
            ..solve(2_500, Penalty::None)
        };
        let (mut app, _dir) = app_with(vec![t_perm]);

        press(&mut app, "tll16 ");
        let screen = render(&app, 100, 30);
        assert!(screen.contains("│ 3x3x3 OLL PLL"), "{screen}");
        assert!(screen.contains("1 chosen"), "{screen}");
        assert!(
            screen.contains("# case solves best mean last12"),
            "{screen}"
        );
        assert!(
            screen.contains("✓ T Adjacent swap 1 2.50 2.50 2.50"),
            "{screen}"
        );
        assert!(screen.contains("Ua Edges only"), "{screen}");
        assert!(screen.contains("R U R' U' R' F R2"), "{screen}");
        assert!(!screen.contains("1-57 jump"), "{screen}");

        // The case's picture: all of the top face is yellow, and the
        // stickers around it are the colours of the sides.
        let yellow = |cell: &Cell| cell.fg == Color::Yellow;
        let mut top = render_cells(&app, 100, 30, yellow);
        top.retain(|line| !line.is_empty());
        assert_eq!(top, ["██████", "██████", "██████"]);
        // Three stickers of each, a block or two wide.
        let mut blocks = 0;
        for side in [Color::Green, Color::Red, Color::Blue, ORANGE] {
            let stickers: String = render_cells(&app, 100, 30, |cell| cell.fg == side).concat();
            let count = stickers.chars().filter(|&c| "█▄▀".contains(c)).count();
            assert!((3..=6).contains(&count), "{side:?}: {count}");
            blocks += count;
        }
        assert_eq!(blocks, 6 + 6 + 3 + 3);

        // Once chosen, the case is named over the scramble and listed
        // under the clock, and the solves say which they were of.
        press(&mut app, "\n");
        let screen = render(&app, 100, 34);
        assert!(screen.contains("┌ Scramble · PLL T ─"), "{screen}");
        assert!(screen.contains("┌ PLL cases ─"), "{screen}");
        assert!(
            screen.contains("│ T Adjacent swap 1 2.50 2.50 2.50 1% │"),
            "{screen}"
        );
        assert!(screen.contains("│ # time ao5 ao12 pll │"), "{screen}");
        assert!(screen.contains("│ 1 2.50 T │"), "{screen}");
    }

    #[test]
    fn a_case_being_learnt_has_its_algorithm_shown_with_the_clock() {
        let (mut app, _dir) = app_with(vec![]);
        // The antisune's algorithm leaves the sune.
        app.scramble = Some("R U2 R' U' R U' R'".to_owned());
        let screen = render(&app, 100, 30);
        assert!(!screen.contains("OLL 27"), "{screen}");

        // Marked on the OLL tab, where its own algorithm is typed in.
        press(&mut app, "tl27?");
        let screen = render(&app, 100, 30);
        assert!(screen.contains("? 27 Cross: Sune"), "{screen}");
        assert!(screen.contains("learning: alg shown"), "{screen}");
        assert!(screen.contains("e alg · ? learn"), "{screen}");
        assert!(!screen.contains("your alg"), "{screen}");

        press(&mut app, "e");
        let screen = render(&app, 100, 30);
        assert!(
            screen.contains("Your alg for OLL 27: R U R' U R U2 R' enter to accept"),
            "{screen}"
        );
        press(&mut app, "R U R'\n");
        let screen = render(&app, 100, 30);
        assert!(
            screen.contains("Your alg for OLL 27: R U R' that doesn't solve OLL 27"),
            "{screen}"
        );
        press(&mut app, " U R U2' R'\n");
        let screen = render(&app, 100, 30);
        assert!(screen.contains("R U R' U R U2' R'"), "{screen}");
        assert!(screen.contains("your alg"), "{screen}");

        // Under the clock while solving, but not before, when it would
        // say which case is coming.
        press(&mut app, "\n");
        app.scramble = Some("R U2 R' U' R U' R'".to_owned());
        let screen = render(&app, 100, 30);
        assert!(!screen.contains("R U R' U R U2' R'"), "{screen}");
        let now = Instant::now();
        let space = |kind| {
            Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char(' '),
                KeyModifiers::NONE,
                kind,
            ))
        };
        app.handle_event(space(KeyEventKind::Press), now);
        app.tick(now + Duration::from_millis(400));
        app.handle_event(
            space(KeyEventKind::Release),
            now + Duration::from_millis(400),
        );
        assert!(app.timer.is_running());
        let screen = render(&app, 100, 30);
        assert!(screen.contains("OLL 27 · R U R' U R U2' R'"), "{screen}");
        assert!(!screen.contains("Scramble"), "{screen}");

        // Not for a scramble of another case.
        app.handle_event(space(KeyEventKind::Press), now + Duration::from_millis(900));
        app.scramble = Some("U2 R U R' U R U2 R'".to_owned());
        let screen = render(&app, 100, 30);
        assert!(!screen.contains("OLL 2"), "{screen}");
    }

    #[test]
    fn solves_of_both_sets_of_cases_are_told_apart() {
        let of_case = |case: &str| Solve {
            comment: case.to_owned(),
            ..solve(2_000, Penalty::None)
        };
        let (app, _dir) = app_with(vec![of_case("OLL 27"), of_case("PLL T")]);

        // The first set there are solves of is the one listed.
        let screen = render(&app, 100, 34);
        assert!(screen.contains("│ # time ao5 ao12 ll │"), "{screen}");
        assert!(screen.contains("┌ OLL cases ─"), "{screen}");
        assert!(!screen.contains("PLL cases"), "{screen}");
    }

    #[test]
    fn solves_of_oll_cases_show_which_and_the_oll_tab_shows_their_stats() {
        let of_case = |time_ms, case: &str| Solve {
            comment: case.to_owned(),
            ..solve(time_ms, Penalty::None)
        };
        // The last is from before cases were recorded: it is told by its
        // scramble, which leaves the sune.
        let solves = vec![
            solve(61_230, Penalty::None),
            of_case(2_000, "OLL 27"),
            of_case(3_000, "OLL 27"),
            of_case(4_500, "OLL 5"),
            Solve {
                scramble: "R U2 R' U' R U' R'".to_owned(),
                ..solve(1_000, Penalty::None)
            },
        ];
        let (mut app, _dir) = app_with(solves);

        let screen = render(&app, 100, 30);
        assert!(screen.contains("│ # time ao5 ao12 oll │"), "{screen}");
        assert!(screen.contains("│ 5 1.00 3.17 27 │"), "{screen}");
        assert!(screen.contains("│ 4 4.50 5 │"), "{screen}");
        assert!(screen.contains("│ 2 2.00 27 │"), "{screen}");
        assert!(screen.contains("│ 1 1:01.23 │"), "{screen}");

        // Solves, best, mean and the mean of the latest.
        press(&mut app, "tl27");
        let screen = render(&app, 100, 30);
        assert!(
            screen.contains("27 Cross: Sune 3 1.00 2.00 2.00"),
            "{screen}"
        );
        press(&mut app, "5");
        let screen = render(&app, 100, 30);
        assert!(screen.contains("5 Square 1 4.50 4.50 4.50"), "{screen}");
    }

    #[test]
    fn the_cases_being_practised_are_listed_under_the_clock() {
        let of_case = |time_ms, penalty, case: &str| Solve {
            comment: case.to_owned(),
            ..solve(time_ms, penalty)
        };
        let solves = vec![
            solve(61_230, Penalty::None),
            of_case(2_000, Penalty::None, "OLL 27"),
            of_case(3_000, Penalty::None, "OLL 27"),
            of_case(9_000, Penalty::Dnf, "OLL 27"),
            of_case(4_500, Penalty::None, "OLL 5"),
        ];
        let (mut app, _dir) = app_with(solves);

        // Solves, DNFs, best, mean, the mean of the latest and the chance
        // the case is remembered. Neither mean counts the DNF.
        let screen = render(&app, 100, 34);
        assert!(screen.contains("┌ OLL cases ─"), "{screen}");
        assert!(
            screen.contains("│ # case n dnf best mean last12 mem │"),
            "{screen}"
        );
        // The solves are from long ago, so the cases are taken to be
        // forgotten.
        assert!(
            screen.contains("│ 5 Square 1 4.50 4.50 4.50 1% │"),
            "{screen}"
        );
        assert!(
            screen.contains("│ 27 Cross: Sune 3 1 2.00 2.50 2.50 0% │"),
            "{screen}"
        );
        assert!(screen.contains("hold space"), "{screen}");

        // A case chosen for the session is listed before it has a solve.
        press(&mut app, "tl26 \n");
        let screen = render(&app, 100, 34);
        assert!(screen.contains("│ 26 Cross: Antisune │"), "{screen}");
        assert!(
            screen.contains("│ 27 Cross: Sune 3 1 2.00 2.50 2.50 0% │"),
            "{screen}"
        );
    }

    #[test]
    fn there_is_no_list_of_cases_without_any_or_without_room() {
        let (app, _dir) = app_with(vec![solve(12_340, Penalty::None)]);
        assert!(!render(&app, 100, 40).contains("OLL cases"));

        let of_sune = Solve {
            comment: "OLL 27".to_owned(),
            ..solve(2_000, Penalty::None)
        };
        let (app, _dir) = app_with(vec![of_sune]);
        assert!(render(&app, 100, 40).contains("OLL cases"));
        assert!(!render(&app, 100, 20).contains("OLL cases"));
    }

    #[test]
    fn many_cases_go_in_columns() {
        let (mut app, _dir) = app_with(vec![]);
        // Every case chosen.
        press(&mut app, "tla\n");

        // Width for one column, which is as long as there is height for.
        // Then for three, which hold all 57, and for four of fifteen.
        let screen = render(&app, 100, 40);
        assert!(screen.contains("│ 20 Dot │"), "{screen}");
        assert!(screen.contains("20 of 57 cases"), "{screen}");

        let screen = render(&app, 160, 40);
        let header = "# n dnf best mean last12 mem";
        assert!(
            screen.contains(&format!("│ {header} {header} {header} │")),
            "{screen}"
        );
        assert!(screen.contains("│ 1 20 39 │"), "{screen}");
        assert!(screen.contains("│ 19 38 57 │"), "{screen}");
        assert!(!screen.contains("of 57 cases"), "{screen}");

        let screen = render(&app, 200, 40);
        assert!(screen.contains("│ 1 16 31 46 │"), "{screen}");
        assert!(screen.contains("│ 12 27 42 57 │"), "{screen}");
        assert!(!screen.contains("of 57 cases"), "{screen}");
    }

    #[test]
    fn the_scramble_is_labelled_with_what_it_is_of() {
        let (mut app, _dir) = app_with(vec![]);

        press(&mut app, "tl27 \n");
        assert!(render(&app, 100, 30).contains("┌ Scramble · OLL 27 ─"));

        press(&mut app, "t1 \n");
        assert!(render(&app, 100, 30).contains("┌ Scramble · OLL · 2 cases ─"));

        press(&mut app, "tc\n");
        assert!(render(&app, 100, 30).contains("┌ Scramble · OLL · every case ─"));

        press(&mut app, "th\n");
        assert!(render(&app, 100, 30).contains("┌ Scramble · 3x3x3 ─"));
    }

    #[test]
    fn the_oll_tab_scrolls_to_its_ends() {
        let (mut app, _dir) = app_with(vec![]);

        press(&mut app, "tl");
        let screen = render(&app, 100, 30);
        assert!(screen.contains("│ 1 Dot"), "{screen}");
        assert!(!screen.contains("57 Corners oriented"), "{screen}");

        press(&mut app, "57");
        let screen = render(&app, 100, 30);
        assert!(screen.contains("57 Corners oriented"), "{screen}");
        assert!(!screen.contains("│ 1 Dot"), "{screen}");
    }

    #[test]
    fn survives_tiny_and_empty_screens() {
        let sizes = [(0, 0), (1, 1), (10, 3), (40, 8), (200, 60)];
        let (mut app, _dir) = app_with(vec![solve(12_340, Penalty::None)]);
        for (width, height) in sizes {
            render(&app, width, height);
        }

        // With the picker open, and then a name being typed in it.
        for keys in ["s", "n", "\nt", "l57"] {
            press(&mut app, keys);
            for (width, height) in sizes {
                render(&app, width, height);
            }
        }
    }

    /// An app following a smart cube that is solved.
    fn app_with_cube(scramble: Option<&str>) -> (App, tempfile::TempDir) {
        use crate::smartcube::Update;
        let (mut app, dir) = app_with(vec![]);
        if let Some(scramble) = scramble {
            app.scramble = Some(scramble.to_owned());
        }
        app.cube_update(Update::Status(Status::Connected("GAN16ui_FF89".into())));
        app.cube_update(Update::Battery(80));
        app.cube_update(Update::State {
            cube: kewb::CubieCube::default(),
            turned: false,
            at: Instant::now(),
        });
        (app, dir)
    }

    #[test]
    fn a_case_is_shown_for_a_smart_cube_rather_than_scrambled_to() {
        let case = CaseSet::Pll.labelled("T").unwrap();
        let turns: Vec<String> = case.setup.iter().map(ToString::to_string).collect();
        let scramble = turns.join(" ");
        let (mut app, _dir) = app_with_cube(Some(&scramble));

        // Nothing of the case is given away before the clock starts.
        let screen = render(&app, 120, 40);
        assert!(screen.contains("no scramble needed"));
        assert!(!screen.contains(&scramble));
        assert!(screen.contains("cube: GAN16ui_FF89 · battery 80%"));
        assert!(screen.contains("a case comes up and the clock starts"));
        assert!(!screen.contains("██████"));
        assert!(screen.contains("z cube is solved"));

        // Its picture comes up with the clock: the top face is three
        // stickers wide.
        start_case(&mut app);
        let screen = render(&app, 120, 40);
        assert!(screen.contains("██████"));
        assert!(screen.contains("stops when solved"));
    }

    #[test]
    fn how_long_a_smart_cubes_cases_took_to_recognise_is_shown() {
        use crate::smartcube::Update;
        let case = CaseSet::Pll.labelled("T").unwrap();
        let turns: Vec<String> = case.setup.iter().map(ToString::to_string).collect();
        let (mut app, _dir) = app_with_cube(Some(&turns.join(" ")));
        assert!(!render(&app, 140, 40).contains("reco"));

        // The clock starts 400 ms from now. The first turn comes half a
        // second later and the last 1.3 s after that.
        let now = start_case(&mut app);
        let alg = oll::face_turns(case.alg);
        for (turns, at) in [(&alg[..1], 900), (&alg[..], 2200)] {
            app.cube_update(Update::State {
                cube: kewb::CubieCube::default().apply_moves(turns),
                turned: true,
                at: now + Duration::from_millis(at),
            });
        }
        assert!(app.timer.is_idle());

        let screen = render(&app, 140, 40);
        assert!(screen.contains("recognition 0.50 · execution 1.30"));
        let header = screen.lines().find(|line| line.contains("mem")).unwrap();
        assert!(header.contains("reco"));
        let row = screen.lines().find(|line| line.contains("│ T ")).unwrap();
        assert!(row.contains("% 0.50"), "{row}");
    }

    /// Holds space from now for 400 ms and lets go, which brings a case up
    /// for a smart cube. Returns when now was.
    fn start_case(app: &mut App) -> Instant {
        let key = |kind| {
            Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char(' '),
                KeyModifiers::NONE,
                kind,
            ))
        };
        let now = Instant::now();
        app.handle_event(key(KeyEventKind::Press), now);
        app.handle_event(key(KeyEventKind::Release), now + Duration::from_millis(400));
        assert!(app.timer.is_running());
        now
    }

    #[test]
    fn a_whole_solve_on_a_smart_cube_is_still_scrambled() {
        let (app, _dir) = app_with_cube(None);

        let screen = render(&app, 120, 40);
        assert!(screen.contains("R U R' U' F2 D"));
        assert!(screen.contains("scramble the cube, and its next turn starts the clock"));
    }

    #[test]
    fn the_cases_of_f2l_a_smart_cube_has_seen_are_listed_slowest_first() {
        let pair = |case, ms, look_ms, turns| f2l::Pair {
            case,
            ms,
            look_ms,
            turns,
        };
        let dir = tempfile::tempdir().unwrap();
        let (mut file, _) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
        let solves = vec![solve(30_000, Penalty::None)];
        let pairs = [pair(27, 4_000, 1_000, 7), pair(14, 9_000, 5_500, 12)];
        f2l::record(&mut file, solves[0].timestamp, &pairs);
        let app = app_on(file, solves);

        let screen = render(&app, 160, 40);
        assert!(screen.contains("F2L cases"));
        let listed: Vec<&str> = screen
            .lines()
            .filter(|line| line.contains("white"))
            .collect();
        assert_eq!(listed.len(), 2);
        assert!(listed[0].contains("white right · edge back, F up"));
        assert!(
            listed[0].contains("4 1 9.00 5.50 12.0 3 R U R'"),
            "{}",
            listed[0]
        );
        assert!(listed[1].contains("white front · edge left, R up"));
        assert!(
            listed[1].contains("3 1 4.00 1.00 7.0 3 F' U' F"),
            "{}",
            listed[1]
        );

        // A narrower screen cuts what the cases are called short, not the
        // numbers.
        let narrow = render(&app, 120, 40);
        assert!(narrow.contains("4 1 9.00 5.50 12.0 3 R U R'"));
        assert!(!narrow.contains("edge back, F up"));

        // There is none without such solves.
        let (app, _dir) = app_with(vec![solve(30_000, Penalty::None)]);
        assert!(!render(&app, 120, 40).contains("F2L cases"));
    }

    #[test]
    fn the_scramble_is_greyed_out_as_a_smart_cube_does_it() {
        use crate::smartcube::Update;
        let (mut app, _dir) = app_with_cube(None);
        let turn_to = |app: &mut App, turns: &str| {
            app.cube_update(Update::State {
                cube: kewb::CubieCube::default().apply_moves(&oll::face_turns(turns)),
                turned: true,
                at: Instant::now(),
            });
        };
        let coloured = |app: &App, colour: Color| {
            let lines = render_cells(app, 120, 40, |cell| cell.fg == colour);
            lines[..4].join("").trim().to_owned()
        };

        assert_eq!(coloured(&app, Color::DarkGray), "");
        // Three turns, and half of the half turn after them.
        turn_to(&mut app, "R U R' U' F");
        assert_eq!(coloured(&app, Color::DarkGray), "RUR'U'");
        assert_eq!(coloured(&app, Color::Yellow), "F2");

        turn_to(&mut app, "R U R' U' F L");
        assert_eq!(coloured(&app, Color::Red), "R U R' U' F2 D");
        assert!(render(&app, 120, 40).contains("the cube has left the scramble"));
    }

    #[test]
    fn why_a_smart_cube_was_lost_is_said() {
        let (mut app, _dir) = app_with(vec![]);
        app.cube_update(crate::smartcube::Update::Status(Status::Lost(
            "no cube found".into(),
        )));

        assert!(render(&app, 120, 40).contains("cube: no cube found"));
    }

    #[test]
    fn a_case_for_a_smart_cube_is_drawn_as_large_as_fits() {
        let cube =
            kewb::CubieCube::default().apply_moves(CaseSet::Pll.labelled("T").unwrap().setup);
        for size in 1..=BIGGEST_CASE {
            let lines = big_case_lines(CaseSet::Pll, &cube, size);
            let (width, height) = big_case_size(size);
            assert_eq!(lines.len(), usize::from(height));
            assert!(lines.iter().all(|line| line.width() == usize::from(width)));
        }

        // In a tall window it is at its largest, and in a short one small
        // enough to leave the time and the hint their room.
        let case = CaseSet::Pll.labelled("T").unwrap();
        let turns: Vec<String> = case.setup.iter().map(ToString::to_string).collect();
        let (mut app, _dir) = app_with_cube(Some(&turns.join(" ")));
        start_case(&mut app);
        let yellow = |cell: &Cell| cell.fg == Color::Indexed(226);
        let rows = |height| {
            let lines = render_cells(&app, 120, height, yellow);
            lines.iter().filter(|line| !line.is_empty()).count()
        };
        assert_eq!(rows(50), 12);
        assert_eq!(rows(17), 6);
    }
}
