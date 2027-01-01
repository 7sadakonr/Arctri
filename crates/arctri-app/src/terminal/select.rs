//! Selection and links in the output of a command block, which is drawn cell by cell like the grid.
use super::blocks::StyledLine;
use super::paint::Row;

/// A cell of a block's wrapped output: (row, column).
pub type Cell = (usize, usize);

#[derive(Clone, Copy, Debug)]
pub struct BlockSelection {
    pub block: u64,
    pub anchor: Cell,
    /// The column is the one after the last selected cell when it lies behind the anchor.
    pub head: Cell,
}

impl BlockSelection {
    pub fn ordered(&self) -> (Cell, Cell) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The columns of `row` that are selected, in a grid of `cols`.
    pub fn columns(&self, row: usize, cols: usize) -> Option<(usize, usize)> {
        let (from, to) = self.ordered();
        if self.is_empty() || row < from.0 || row > to.0 {
            return None;
        }
        let start = if row == from.0 { from.1 } else { 0 };
        let end = if row == to.0 { to.1 } else { cols };
        (end > start).then_some((start, end))
    }
}

/// The characters of a row by column, gaps as spaces; the second half of a wide character adds nothing.
pub fn row_cells(row: &Row, cols: usize) -> Vec<String> {
    let mut cells = vec![" ".to_string(); cols];
    for piece in &row.pieces {
        if piece.ascii {
            for (i, c) in piece.text.chars().enumerate() {
                if let Some(cell) = cells.get_mut(piece.col + i) {
                    *cell = c.to_string();
                }
            }
        } else {
            for i in 0..piece.cells {
                if let Some(cell) = cells.get_mut(piece.col + i) {
                    *cell = if i == 0 {
                        piece.text.clone()
                    } else {
                        String::new()
                    };
                }
            }
        }
    }
    cells
}

/// The selected text. Rows that a long line wrapped into come back as one line.
pub fn text(lines: &[StyledLine], cols: usize, selection: &BlockSelection) -> Option<String> {
    let (from, to) = selection.ordered();
    let mut out = String::new();
    let mut at = 0;
    let mut any = false;
    for line in lines {
        let rows = line.wrap(cols);
        for (i, row) in rows.iter().enumerate() {
            if let Some((start, end)) = selection.columns(at, cols) {
                if any && i == 0 {
                    out.push('\n');
                }
                any = true;
                let cells = row_cells(row, cols);
                let part = cells[start.min(cols)..end.min(cols)].concat();
                // blanks after the text of a line are the grid's, not the program's
                if i + 1 == rows.len() && (at < to.0 || end >= cols) {
                    out.push_str(part.trim_end());
                } else {
                    out.push_str(&part);
                }
            } else if any && i == 0 && at > from.0 && at <= to.0 {
                out.push('\n');
            }
            at += 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The first and last (exclusive) column of the word at `col`, for a double click.
pub fn word_at(row: &Row, cols: usize, col: usize) -> (usize, usize) {
    let cells = row_cells(row, cols);
    let col = col.min(cols.saturating_sub(1));
    let word = |i: usize| {
        cells[i].is_empty()
            || cells[i]
                .chars()
                .next()
                .is_some_and(|c| !c.is_whitespace() && !"\"'`,|()[]{}<>".contains(c))
    };
    if cols == 0 || !word(col) {
        return (col, col + 1);
    }
    let start = (0..col).rev().find(|i| !word(*i)).map_or(0, |i| i + 1);
    let end = (col..cols).find(|i| !word(*i)).unwrap_or(cols);
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::paint::Style;

    fn line(text: &str) -> StyledLine {
        StyledLine {
            runs: vec![(text.to_string(), Style::default())],
        }
    }

    fn select(anchor: Cell, head: Cell) -> BlockSelection {
        BlockSelection {
            block: 1,
            anchor,
            head,
        }
    }

    #[test]
    fn wrapped_rows_copy_as_one_line() {
        let lines = [line("abcdefgh"), line(""), line("สวัสดี ok")];
        let all = select((0, 0), (9, 4));
        assert_eq!(
            text(&lines, 4, &all).as_deref(),
            Some("abcdefgh\n\nสวัสดี ok")
        );
        // dragged backwards
        assert_eq!(
            text(&lines, 4, &select((1, 2), (0, 2))).as_deref(),
            Some("cdef")
        );
    }

    #[test]
    fn a_double_click_takes_the_word() {
        let rows = line("cat (a/b.rs) x").wrap(20);
        assert_eq!(word_at(&rows[0], 20, 7), (5, 11));
    }
}
