//! `src/shared/completion/tokenize.ts`. Positions are UTF-16 units, as the window counts them.

use crate::types::ShellKind;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Token {
    /// UTF-16 range in the original line, including any quote characters.
    pub start: usize,
    pub end: usize,
    /// Text as typed.
    pub raw: String,
    /// Text with quotes and escapes resolved.
    pub value: String,
    pub quote: Option<char>,
    /// The closing quote has not been typed yet.
    pub open: bool,
}

#[derive(Debug, Clone)]
pub struct TokenizedLine {
    pub tokens: Vec<Token>,
    /// Token under the cursor; an empty token is synthesised when the cursor sits between words.
    pub current: Token,
    /// Index of `current` in `tokens` (== tokens.len() when synthesised).
    pub index: usize,
    /// Index of the first word of the simple command that contains the cursor.
    pub command_index: usize,
    /// Resolved words of the current simple command, up to and including `current`.
    pub words: Vec<String>,
    pub is_command_position: bool,
}

/// Splits a line the way the given shell would, tolerating unfinished quotes (the user is still typing).
pub fn tokenize(line: &str, cursor: usize, shell: ShellKind) -> TokenizedLine {
    let ps = shell.is_powershell();
    let escape = if ps { '`' } else { '\\' };
    let mut head: Vec<char> = Vec::new();
    let mut at: Vec<usize> = Vec::new(); // UTF-16 offset of each char, and of the end
    let mut units = 0;
    for c in line.chars() {
        if units >= cursor {
            break;
        }
        head.push(c);
        at.push(units);
        units += c.len_utf16();
    }
    at.push(units);
    let n = head.len();
    let separator = |c: char| matches!(c, ';' | '|' | '&');
    let mut tokens: Vec<Token> = Vec::new();
    let mut cmd_starts = vec![0usize];
    let mut i = 0;

    while i < n {
        let ch = head[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if separator(ch) {
            let mut j = i + 1;
            while j < n && (head[j] == '|' || head[j] == '&') {
                j += 1;
            }
            cmd_starts.push(tokens.len());
            i = j;
            continue;
        }
        let start = i;
        let mut value = String::new();
        let mut quote: Option<char> = None;
        while i < n {
            let c = head[i];
            if let Some(q) = quote {
                if c == q {
                    if ps && head.get(i + 1) == Some(&q) {
                        value.push(q); // '' inside single quotes is a literal quote
                        i += 2;
                        continue;
                    }
                    quote = None;
                    i += 1;
                    continue;
                }
                if c == escape && q == '"' && i + 1 < n {
                    value.push(head[i + 1]);
                    i += 2;
                    continue;
                }
                value.push(c);
                i += 1;
                continue;
            }
            if c.is_whitespace() || separator(c) || c == '<' || c == '>' {
                break;
            }
            if c == '\'' || c == '"' {
                quote = Some(c);
                i += 1;
                continue;
            }
            if c == escape && i + 1 < n {
                value.push(head[i + 1]);
                i += 2;
                continue;
            }
            value.push(c);
            i += 1;
        }
        if i == start {
            i += 1; // a lone redirection character
            continue;
        }
        let open = quote.is_some();
        // The quote kind decides how a completion is inserted into this token.
        let first = head[start];
        let quote_kind = if open {
            quote
        } else {
            (first == '\'' || first == '"').then_some(first)
        };
        tokens.push(Token {
            start: at[start],
            end: at[i],
            raw: head[start..i].iter().collect(),
            value,
            quote: quote_kind,
            open,
        });
    }

    let at_word_end = tokens.last().is_some_and(|last| {
        last.end == cursor && !(head.last().is_some_and(|c| c.is_whitespace()) && !last.open)
    });
    let (current, index) = if at_word_end {
        (tokens[tokens.len() - 1].clone(), tokens.len() - 1)
    } else {
        let trimmed: String = head.iter().collect();
        // a separator right before the cursor starts a new command
        if trimmed.trim_end().ends_with([';', '|', '&']) {
            cmd_starts.push(tokens.len());
        }
        let empty = Token {
            start: cursor,
            end: cursor,
            ..Token::default()
        };
        (empty, tokens.len())
    };
    let command_index = cmd_starts
        .iter()
        .rev()
        .find(|&&s| s <= index)
        .copied()
        .unwrap_or(0);
    let mut words: Vec<String> = tokens[command_index..index]
        .iter()
        .map(|t| t.value.clone())
        .collect();
    words.push(current.value.clone());
    TokenizedLine {
        tokens,
        current,
        index,
        command_index,
        words,
        is_command_position: index == command_index,
    }
}

/// Quotes a path or name for insertion into a command line of the given shell.
pub fn quote_for_shell(
    value: &str,
    shell: ShellKind,
    open_quote: Option<char>,
    close_quote: bool,
) -> String {
    let ps = shell.is_powershell();
    if let Some(q) = open_quote {
        let mut out = if ps {
            value.replace(q, &format!("{q}{q}"))
        } else {
            value.to_string()
        };
        if close_quote {
            out.push(q);
        }
        return out;
    }
    if ps {
        let needs = value
            .chars()
            .any(|c| c.is_whitespace() || "'\"`$(){}[];,&|<>@#".contains(c));
        return if needs {
            format!("'{}'", value.replace('\'', "''"))
        } else {
            value.to_string()
        };
    }
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c.is_whitespace() || "'\"\\$`()<>|&;*?#~!{}[]".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
