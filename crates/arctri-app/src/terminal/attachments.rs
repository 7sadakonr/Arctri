//! `features/agents/attachment-tracker.ts` and `attachment-remove.ts`: what of the attachments is still in the agent's
//! message box, and how to delete one of them with arrow keys and Backspace.
use arctri_core::types::{AgentId, EnvRef};

/// What the person knows an agent CLI by: its name, its slash commands and how its message box looks.
pub struct Meta {
    pub name: &'static str,
    pub commands: &'static [&'static str],
    /// The slash command that starts or toggles remote control, where the chat has one.
    pub remote_control: Option<&'static str>,
    /// The characters its prompt line starts with, after an optional frame.
    prompt: &'static str,
    /// It reports attached media in a line above the message box.
    media_banner: bool,
}

pub fn meta(agent: AgentId) -> Meta {
    match agent {
        AgentId::ClaudeCode => Meta {
            name: "Claude Code",
            commands: &["/model", "/compact", "/clear", "/help"],
            remote_control: Some("/remote-control"),
            prompt: ">❯",
            media_banner: false,
        },
        AgentId::Codex => Meta {
            name: "Codex",
            commands: &["/model", "/approvals", "/status", "/new"],
            remote_control: None,
            prompt: "›",
            media_banner: false,
        },
        AgentId::Antigravity => Meta {
            name: "Antigravity",
            commands: &["/model", "/compact", "/clear", "/help"],
            remote_control: Some("/remote-control"),
            prompt: ">❯›",
            media_banner: true,
        },
    }
}

/// The bytes with which the agent itself pastes the picture on the clipboard.
pub fn paste_image_key(agent: AgentId, env: &EnvRef) -> &'static str {
    if *env == EnvRef::Windows && agent != AgentId::Codex {
        "\x1bv"
    } else {
        "\x16"
    }
}

/// One attachment of the message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tracked {
    pub id: u64,
    /// What was typed into the conversation.
    pub reference: String,
    pub name: String,
    pub image: bool,
    /// A PNG data URL, for the small preview.
    pub thumb: Option<String>,
    /// Where the file is on this machine.
    pub src: Option<String>,
    pub added_at: i64,
    /// Placeholders that were already in the message when this was added.
    pub tokens_before: Vec<String>,
    /// The placeholder the agent turned it into (`[Image #1]`).
    pub token: Option<String>,
    pub seen: bool,
}

/// The number in `[Image #N]`.
pub fn number_of(a: &Tracked) -> Option<u32> {
    let token = a.token.as_deref()?;
    let digits: String = token
        .split_once('#')?
        .1
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn is_banner_token(token: &str) -> bool {
    token.starts_with("[Media #")
}

/// How long an attachment may stay unseen before it counts as gone (the agent has to draw it first).
pub const GRACE_MS: i64 = 3000;

fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !"│|╭╮╰╯─".contains(*c))
        .collect()
}

fn prompt_index(lines: &[String], agent: AgentId) -> Option<usize> {
    let prompt = meta(agent).prompt;
    lines.iter().rposition(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix(['│', '|']).unwrap_or(line).trim_start();
        line.chars().next().is_some_and(|c| prompt.contains(c))
    })
}

fn placeholders(region: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in region.match_indices("[Image #") {
        let rest = &region[at + 8..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 && rest[digits..].starts_with(']') {
            out.push(region[at..at + 9 + digits].to_string());
        }
    }
    out
}

/// The count of a `📎 N media attached` line.
fn banner_of(line: &str) -> Option<usize> {
    let rest = line.split_once('📎')?.1.trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let word = rest[digits.len()..].trim_start();
    let media = ["media ", "Media(s)", "image(s)"]
        .iter()
        .any(|w| word.starts_with(w))
        || word == "media";
    media.then(|| digits.parse().ok()).flatten()
}

/// Media reported right above the message box; older messages in the scrollback are not counted.
fn banner_count(lines: &[String], prompt_at: usize) -> usize {
    for line in lines[..prompt_at].iter().rev().take(60) {
        if let Some(n) = banner_of(line) {
            return n.min(50);
        }
        let text = line.trim();
        let divider = text.chars().count() >= 4 && text.chars().all(|c| "─━═-".contains(c));
        let item = line.starts_with(char::is_whitespace)
            && text
                .split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if !(divider || item || text.to_lowercase().contains("(ctrl+o to collapse)")) {
            break;
        }
    }
    0
}

fn tokens_at(lines: &[String], at: usize, agent: AgentId) -> Vec<String> {
    let mut tokens = placeholders(&lines[at..].join("\n"));
    if meta(agent).media_banner {
        tokens.extend((1..=banner_count(lines, at)).map(|n| format!("[Media #{n}]")));
    }
    tokens
}

/// The placeholders in the message box now.
pub fn placeholders_in(lines: &[String], agent: AgentId) -> Vec<String> {
    prompt_index(lines, agent).map_or_else(Vec::new, |at| tokens_at(lines, at, agent))
}

/// The message box as text without its spaces and frame.
pub fn message_text(lines: &[String], agent: AgentId) -> Option<String> {
    prompt_index(lines, agent).map(|at| squash(&lines[at..].join("\n")))
}

/// The rows of the message box start here.
pub fn message_start(lines: &[String], agent: AgentId) -> Option<usize> {
    prompt_index(lines, agent)
}

/// The attachments still in the message. When the prompt cannot be found (an approval is showing) nothing changes.
/// Placeholders nobody here made (a picture pasted with the agent's own key) are added under `next_id`.
pub fn reconcile(
    lines: &[String],
    list: &[Tracked],
    agent: AgentId,
    now: i64,
    next_id: &mut u64,
) -> Vec<Tracked> {
    let Some(at) = prompt_index(lines, agent) else {
        return list.to_vec();
    };
    let flat = squash(&lines[at..].join("\n"));
    let tokens = tokens_at(lines, at, agent);
    let mut claimed: Vec<String> = list.iter().filter_map(|a| a.token.clone()).collect();
    let mut out = Vec::new();
    for a in list {
        let mut token = a.token.clone();
        let by_ref = flat.contains(&squash(&a.reference));
        if !by_ref && token.is_none() && a.image {
            token = tokens
                .iter()
                .find(|t| !claimed.contains(t) && !a.tokens_before.contains(t))
                .cloned();
            claimed.extend(token.clone());
        }
        let present = by_ref || token.as_ref().is_some_and(|t| tokens.contains(t));
        if present {
            out.push(Tracked {
                token,
                seen: true,
                ..a.clone()
            });
        } else if !a.seen && now - a.added_at < GRACE_MS {
            out.push(a.clone());
        }
    }
    for token in tokens {
        if claimed.contains(&token) {
            continue;
        }
        claimed.push(token.clone());
        *next_id += 1;
        out.push(Tracked {
            id: *next_id,
            reference: token.clone(),
            name: token.trim_matches(['[', ']']).to_string(),
            image: true,
            added_at: now,
            token: Some(token),
            seen: true,
            ..Tracked::default()
        });
    }
    out
}

pub fn is_banner(a: &Tracked) -> bool {
    a.token.as_deref().is_some_and(is_banner_token)
}

/// One character cell of a screen row.
#[derive(Clone, Debug)]
pub struct Cell {
    pub x: usize,
    pub ch: String,
    pub inverse: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MessageRow {
    pub cells: Vec<Cell>,
    /// The terminal cursor's column when it is on this row.
    pub cursor_x: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Right presses (positive) or Left presses that bring the caret right after the text.
    pub moves: i64,
    /// Characters to delete with Backspace once it is there.
    pub width: usize,
}

type Pos = (usize, usize);

fn space(ch: &str) -> bool {
    !ch.is_empty() && ch.chars().all(char::is_whitespace)
}

fn blank(cells: &[Cell], from: usize) -> bool {
    cells.iter().skip(from).all(|c| space(&c.ch))
}

fn content_end(cells: &[Cell]) -> usize {
    cells.len() - cells.iter().rev().take_while(|c| space(&c.ch)).count()
}

/// Matches `needle` from `start`; a long path the agent wrapped goes on at the next row's first non-blank cell.
fn match_at(rows: &[MessageRow], needle: &str, start: Pos) -> Option<(Pos, usize)> {
    let (mut row, mut i) = start;
    let mut pos = 0;
    let mut width = 0;
    while pos < needle.len() {
        let cells = &rows[row].cells;
        if let Some(c) = cells.get(i) {
            if !c.ch.is_empty() && needle[pos..].starts_with(&c.ch) {
                pos += c.ch.len();
                width += 1;
                i += 1;
                continue;
            }
        }
        // only a wrap inside the text can explain this, never before its first character
        if pos == 0 || !blank(cells, i) || row + 1 >= rows.len() {
            return None;
        }
        while needle[pos..].starts_with(' ') {
            pos += 1;
            width += 1;
        }
        row += 1;
        let next = &rows[row].cells;
        i = 0;
        while i < next.len() && space(&next[i].ch) && !needle[pos..].starts_with(' ') {
            i += 1;
        }
        if i >= next.len() {
            return None;
        }
    }
    Some(((row, i), width))
}

/// An `@path` stands on its own: `@a.ts` is not the start of `@a.tsx`.
fn stands_alone(rows: &[MessageRow], needle: &str, start: Pos, end: Pos) -> bool {
    if !needle.starts_with('@') {
        return true;
    }
    let before = start.1.checked_sub(1).map(|i| &rows[start.0].cells[i].ch);
    let after = rows[end.0].cells.get(end.1).map(|c| &c.ch);
    before.is_none_or(|c| space(c)) && after.is_none_or(|c| space(c))
}

/// Where the caret is relative to the `occurrence`-th `needle` of the message box; `None` when it cannot be done
/// safely: the text is not there, or the caret cannot be found.
pub fn plan_removal(rows: &[MessageRow], needle: &str, occurrence: usize) -> Option<Plan> {
    if needle.is_empty() {
        return None;
    }
    let mut found = Vec::new();
    for (row, line) in rows.iter().enumerate() {
        for i in 0..line.cells.len() {
            if let Some((end, width)) = match_at(rows, needle, (row, i)) {
                if stands_alone(rows, needle, (row, i), end) {
                    found.push(((row, i), end, width));
                }
            }
        }
    }
    let (start, end, mut width) = *found.get(occurrence)?;
    let cursor = rows
        .iter()
        .enumerate()
        .find_map(|(row, r)| r.cursor_x.map(|x| (row, x)));
    let caret = match cursor {
        Some((row, x)) => {
            let cells = &rows[row].cells;
            (
                row,
                cells.iter().position(|c| c.x >= x).unwrap_or(cells.len()),
            )
        }
        // some agents hide the cursor and draw the caret as an inverse cell
        None => rows.iter().enumerate().find_map(|(row, r)| {
            r.cells
                .iter()
                .enumerate()
                .find(|(i, c)| c.inverse && ((row, *i) < start || (row, *i) >= end))
                .map(|(i, _)| (row, i))
        })?,
    };
    // the space after a path is text of the message when something follows it, and goes with it
    let cells = &rows[end.0].cells;
    let mut target = end;
    if needle.starts_with('@')
        && cells.get(end.1).is_some_and(|c| space(&c.ch))
        && (!blank(cells, end.1 + 1) || (caret.0 == end.0 && caret.1 > end.1))
    {
        target = (end.0, end.1 + 1);
        width += 1;
    }
    let linear = |p: Pos| {
        let above: usize = rows[..p.0].iter().map(|r| content_end(&r.cells)).sum();
        (above + p.1) as i64
    };
    let moves = if caret.0 == target.0 {
        target.1 as i64 - caret.1 as i64
    } else {
        // only an estimate that says which way to go: the screen is looked at again after every key
        match linear(target) - linear(caret) {
            0 if caret.0 > target.0 => -1,
            0 => 1,
            n => n,
        }
    };
    Some(Plan { moves, width })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| s.to_string()).collect()
    }

    fn file(reference: &str, image: bool) -> Tracked {
        Tracked {
            id: 1,
            reference: reference.into(),
            image,
            ..Tracked::default()
        }
    }

    #[test]
    fn a_reference_stays_while_it_is_in_the_message_box() {
        let mut id = 1;
        let screen = lines(&["old @gone", "│ > look at @src/a.rs   │"]);
        let list = [file("@src/a.rs", false)];
        let kept = reconcile(&screen, &list, AgentId::ClaudeCode, 10_000, &mut id);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].seen);
        let empty = lines(&["│ > "]);
        assert!(reconcile(&empty, &kept, AgentId::ClaudeCode, 10_000, &mut id).is_empty());
        // not drawn yet
        assert_eq!(
            reconcile(&empty, &list, AgentId::ClaudeCode, 100, &mut id).len(),
            1
        );
        // no prompt showing: unchanged
        let asking = lines(&["Allow this?"]);
        assert_eq!(
            reconcile(&asking, &kept, AgentId::ClaudeCode, 10_000, &mut id),
            kept
        );
    }

    #[test]
    fn an_image_takes_the_new_placeholder_and_a_pasted_one_is_added() {
        let mut id = 1;
        let screen = lines(&["> [Image #1] [Image #2]"]);
        let mut shot = file("@shot.png", true);
        shot.tokens_before = vec!["[Image #1]".into()];
        let out = reconcile(&screen, &[shot], AgentId::ClaudeCode, 5, &mut id);
        assert_eq!(number_of(&out[0]), Some(2));
        assert_eq!(out[1].token.as_deref(), Some("[Image #1]"));
        assert_eq!(out[1].id, 2);
    }

    #[test]
    fn antigravity_counts_the_banner_above_the_prompt() {
        let screen = lines(&[
            "▾ 📎 2 Media(s) attached",
            "  1. a.png",
            "  2. b.png",
            "────",
            "> ",
        ]);
        assert_eq!(
            placeholders_in(&screen, AgentId::Antigravity),
            ["[Media #1]", "[Media #2]"]
        );
        assert!(placeholders_in(&screen, AgentId::ClaudeCode).is_empty());
    }

    fn row(text: &str, cursor_x: Option<usize>) -> MessageRow {
        MessageRow {
            cells: text
                .chars()
                .enumerate()
                .map(|(x, c)| Cell {
                    x,
                    ch: c.to_string(),
                    inverse: false,
                })
                .collect(),
            cursor_x,
        }
    }

    #[test]
    fn the_plan_moves_the_caret_behind_the_text_and_takes_its_space() {
        let plan = plan_removal(&[row("> @a.ts @b.ts ", Some(14))], "@a.ts", 0);
        assert_eq!(
            plan,
            Some(Plan {
                moves: -6,
                width: 6
            })
        );
        let plan = plan_removal(&[row("> x [Image #1]", Some(2))], "[Image #1]", 0);
        assert_eq!(
            plan,
            Some(Plan {
                moves: 12,
                width: 10
            })
        );
        // `@a.ts` is not the start of `@a.tsx`, and without a caret nothing is done
        assert_eq!(plan_removal(&[row("> @a.tsx", Some(8))], "@a.ts", 0), None);
        assert_eq!(plan_removal(&[row("> @a.ts", None)], "@a.ts", 0), None);
    }

    #[test]
    fn a_wrapped_path_is_found_across_rows() {
        let rows = [row("> @src/long/", None), row("  name.rs   ", Some(9))];
        let plan = plan_removal(&rows, "@src/long/name.rs", 0);
        assert_eq!(plan.map(|p| p.width), Some(17));
        assert_eq!(plan.map(|p| p.moves), Some(0));
    }
}
