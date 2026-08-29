use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use crossterm::{
    cursor::Show,
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};

use super::{analyze, convert, validate};

type Term = Terminal<CrosstermBackend<io::Stdout>>;
const ACCENT: Color = Color::Rgb(0, 201, 167);
const BG: Color = Color::Rgb(9, 13, 24);
const BORDER: Color = Color::Rgb(47, 67, 98);
const MUTED: Color = Color::Rgb(153, 166, 188);

pub fn run() -> anyhow::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
    let result = app(&mut terminal);
    restore_terminal(&mut terminal)?;
    result
}

fn restore_terminal(terminal: &mut Term) -> anyhow::Result<()> {
    let _ = disable_raw_mode();
    execute!(terminal.backend_mut(), LeaveAlternateScreen, Show)?;
    terminal.clear()?;
    terminal.show_cursor()?;
    Ok(())
}

fn app(terminal: &mut Term) -> anyhow::Result<()> {
    let items = [
        "Analyze pack",
        "Convert to Bedrock",
        "Validate pack",
        "Clear cache",
        "Exit",
    ];
    let mut selected = 0usize;
    let mut notice = String::new();
    loop {
        terminal.draw(|frame| draw_home(frame, &items, selected, &notice))?;
        if !event::poll(Duration::from_millis(120))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => break,
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Down => selected = (selected + 1).min(items.len() - 1),
            KeyCode::Enter => match selected {
                0 => match run_action(terminal, Action::Analyze) {
                    Ok(()) => notice = "Analysis finished successfully. The selected pack was read locally and its integrations and asset counts were calculated without uploading any files.".into(),
                    Err(e) if e.to_string() == "cancelled" => {
                        notice = "Selection cancelled. No pack was opened and no files were changed.".into()
                    }
                    Err(e) => notice = format!("The operation could not be completed. Check that the selected path is readable and contains a valid Java resource pack as a .zip file or extracted directory. Bedrock .mcpack files are not accepted. Details: {e}"),
                },
                1 => match run_action(terminal, Action::Convert) {
                    Ok(()) => notice = "Conversion finished successfully. The generated Bedrock .mcpack is ready in the output location reported above.".into(),
                    Err(e) if e.to_string() == "cancelled" => {
                        notice = "Selection cancelled. No pack was opened and no files were changed.".into()
                    }
                    Err(e) => notice = format!("The operation could not be completed. Check that the selected path is readable and contains a valid Java resource pack as a .zip file or extracted directory. Bedrock .mcpack files are not accepted. Details: {e}"),
                },
                2 => match run_action(terminal, Action::Validate) {
                    Ok(()) => notice = "Validation finished successfully. The selected pack passed the core structural checks.".into(),
                    Err(e) if e.to_string() == "cancelled" => {
                        notice = "Selection cancelled. No pack was opened and no files were changed.".into()
                    }
                    Err(e) => notice = format!("The operation could not be completed. Check that the selected path is readable and contains a valid Java resource pack as a .zip file or extracted directory. Bedrock .mcpack files are not accepted. Details: {e}"),
                },
                3 => {
                    if let Some(cache) = safir_core::cache::Cache::default_location() {
                        cache.clear()?;
                    }
                    notice = "Local conversion cache cleared successfully. Future conversions will rebuild their results instead of reusing cached output.".into();
                }
                4 => break,
                _ => {}
            },
            _ => {}
        }
    }
    Ok(())
}

fn draw_home(frame: &mut Frame, items: &[&str], selected: usize, notice: &str) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(7), Constraint::Min(8)])
        .split(area);
    let header = Paragraph::new(vec![
        Line::from(Span::styled(
            "SAFIR PACK CONVERTER",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "Java Edition  →  Bedrock Edition",
            Style::default().fg(Color::Gray),
        )),
        Line::from(Span::styled(
            "OFFLINE · LOCAL PROCESSING",
            Style::default().fg(Color::Green),
        )),
    ])
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::BOTTOM)
            .border_style(Style::default().fg(BORDER)),
    );
    frame.render_widget(header, rows[0]);
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
        .split(rows[1]);
    let menu = List::new(
        items
            .iter()
            .map(|item| ListItem::new(*item))
            .collect::<Vec<_>>(),
    )
    .block(
        Block::default()
            .title(" WORKFLOW ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(BORDER)),
    )
    .highlight_style(
        Style::default()
            .bg(ACCENT)
            .fg(BG)
            .add_modifier(Modifier::BOLD),
    )
    .highlight_symbol("  › ");
    let mut state = ListState::default();
    state.select(Some(selected));
    frame.render_stateful_widget(menu, columns[0], &mut state);
    let status = if notice.is_empty() {
        "Choose an operation from WORKFLOW. Safir will then open the file browser so you can navigate through folders and select a Java .zip pack or extracted resource-pack directory."
    } else {
        notice
    };
    let info = Paragraph::new(vec![
        Line::from(Span::styled(
            "Offline conversion toolkit",
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(status),
        Line::from(""),
        Line::from(Span::styled(
            "↑ ↓ Navigate   ENTER Open/select   BACKSPACE Parent   ESC Cancel   Q Exit",
            Style::default().fg(MUTED),
        )),
    ])
    .wrap(Wrap { trim: true })
    .block(
        Block::default()
            .title(" STATUS ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(BORDER)),
    );
    frame.render_widget(info, columns[1]);
}

enum Action {
    Analyze,
    Convert,
    Validate,
}
fn run_action(terminal: &mut Term, action: Action) -> anyhow::Result<()> {
    let path = select_path(terminal, matches!(action, Action::Convert))?;
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    let result = match action {
        Action::Analyze => analyze(&path, false),
        Action::Convert => convert(&path, None, None, true, &[]),
        Action::Validate => validate(&path),
    };
    execute!(terminal.backend_mut(), EnterAlternateScreen)?;
    enable_raw_mode()?;
    terminal.clear()?;
    result
}

fn select_path(terminal: &mut Term, save_output: bool) -> anyhow::Result<PathBuf> {
    let mut current = std::env::current_dir()?;
    let mut selected = 0usize;
    let mut message = String::new();
    loop {
        let entries = read_entries(&current)?;
        if entries.is_empty() {
            selected = 0;
        } else {
            selected = selected.min(entries.len() - 1);
        }
        terminal.draw(|frame| {
            draw_picker(frame, &current, &entries, selected, save_output, &message)
        })?;
        if !event::poll(Duration::from_millis(120))? {
            continue;
        }
        let Event::Key(KeyEvent {
            code,
            kind: KeyEventKind::Press,
            ..
        }) = event::read()?
        else {
            continue;
        };
        match code {
            KeyCode::Esc => anyhow::bail!("cancelled"),
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Down if !entries.is_empty() => {
                selected = (selected + 1).min(entries.len() - 1)
            }
            KeyCode::Backspace => {
                if let Some(parent) = current.parent() {
                    current = parent.to_path_buf();
                    selected = 0;
                    message.clear();
                }
            }
            KeyCode::Enter => {
                if let Some(entry) = entries.get(selected) {
                    if entry.is_dir() {
                        current = entry.clone();
                        selected = 0;
                        message.clear();
                    } else if is_pack(entry) {
                        return Ok(entry.clone());
                    } else {
                        message = "Choose a Java .zip resource pack or enter an extracted pack directory.".into();
                    }
                }
            }
            _ => {}
        }
    }
}

fn draw_picker(
    frame: &mut Frame,
    current: &Path,
    entries: &[PathBuf],
    selected: usize,
    save: bool,
    message: &str,
) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6),
            Constraint::Min(6),
            Constraint::Length(2),
        ])
        .split(area);
    let title = if save {
        "SELECT PACK TO CONVERT"
    } else {
        "SELECT PACK"
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                title,
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            )),
            Line::from(current.display().to_string()),
            Line::from("ENTER open/select · BACKSPACE parent · ESC cancel"),
        ])
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(Style::default().fg(BORDER)),
        ),
        rows[0],
    );
    let list = if entries.is_empty() {
        List::new(vec![ListItem::new(Span::styled(
            "No folders or Java .zip files here",
            Style::default().fg(MUTED),
        ))])
    } else {
        List::new(
            entries
                .iter()
                .map(|p| {
                    ListItem::new(format!(
                        "{}  {}",
                        if p.is_dir() { "DIR" } else { "PACK" },
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ))
                })
                .collect::<Vec<_>>(),
        )
    }
    .block(
        Block::default()
            .title(" FILES ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(BORDER)),
    )
    .highlight_style(
        Style::default()
            .bg(ACCENT)
            .fg(BG)
            .add_modifier(Modifier::BOLD),
    )
    .highlight_symbol("› ");
    let mut state = ListState::default();
    if !entries.is_empty() {
        state.select(Some(selected));
    }
    frame.render_stateful_widget(list, rows[1], &mut state);
    frame.render_widget(Paragraph::new(if message.is_empty() {
                "Only directories and Java .zip packs are shown. Enter opens folders or selects a pack; Backspace goes to the parent folder. Bedrock .mcpack files are not accepted."
            } else {
                message
            })
        .style(Style::default().fg(if message.is_empty() {
            MUTED
        } else {
            Color::Yellow
        })),
        rows[2],
    );
}

fn read_entries(path: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut entries = fs::read_dir(path)?
        .filter_map(|r| r.ok().map(|e| e.path()))
        .filter(|p| p.is_dir() || is_pack(p))
        .collect::<Vec<_>>();
    entries.sort_by_key(|p| (!p.is_dir(), p.file_name().map(|n| n.to_ascii_lowercase())));
    Ok(entries)
}
fn is_pack(path: &Path) -> bool {
    path.is_dir()
        || matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .as_deref(),
            Some("zip")
        )
}
