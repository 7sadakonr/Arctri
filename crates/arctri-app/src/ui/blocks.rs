//! One command block: its header, and its output drawn cell by cell like the grid it came from.
use super::components::{chip, icon};
use super::theme::{self, palette, sz};
use crate::i18n::{format_duration, t, tf};
use crate::terminal::blocks::Status;
use crate::terminal::paint::{Painter, Row};
use crate::terminal::select::Cell;
use crate::terminal::theme::TermTheme;
use crate::terminal::view::{follows_links, paint_cursor, TerminalView};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::CursorShape;
use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, AnyElement, App, Bounds, ClipboardItem,
    CursorStyle, DispatchPhase, Entity, Hitbox, HitboxBehavior, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Size, Window,
};
use std::rc::Rc;

/// The cursor of a running command: (row from the top of its output, column, shape).
#[derive(Clone, Copy)]
struct LiveCursor {
    row: usize,
    col: usize,
    shape: CursorShape,
}

fn leaf(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|l| !l.is_empty())
        .unwrap_or(path)
}

/// A small square button of a block's header.
fn action(
    id: (&'static str, u64),
    name: &str,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let p = palette(cx);
    let (kind, block) = id;
    div()
        .id(id)
        .debug_selector(move || format!("{kind}-{block}"))
        .size(sz(22.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(sz(theme::RADIUS_XS))
        .bg(p.hover.opacity(0.6))
        .cursor_pointer()
        .hover(|s| s.bg(p.border_strong))
        .child(icon(name, 12.0, p.muted))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
}

/// The cell under `at`, and the boundary between cells nearest to it, which is where a selection starts or ends.
fn cell_under(
    at: Point<Pixels>,
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    rows: usize,
    cols: usize,
) -> (Cell, Cell) {
    let x = (f32::from(at.x - bounds.left()) / f32::from(cell.width)).max(0.0);
    let y = (f32::from(at.y - bounds.top()) / f32::from(cell.height)).floor();
    let row = (y.max(0.0) as usize).min(rows.saturating_sub(1));
    let inside = (row, (x as usize).min(cols.saturating_sub(1)));
    // above or below the output the selection runs to the start or the end of it
    let edge = if y < 0.0 {
        0
    } else if y as usize >= rows {
        cols
    } else {
        (x.round() as usize).min(cols)
    };
    ((row, edge), inside)
}

fn output(
    block: u64,
    rows: Rc<Vec<Row>>,
    cursor: Option<LiveCursor>,
    view: &Entity<TerminalView>,
    cx: &App,
) -> impl IntoElement {
    let terminal = view.read(cx);
    let metrics = terminal.metrics;
    let (blink_on, focus) = (terminal.blink_on, terminal.focus_handle.clone());
    let marked: SharedString = terminal.composing().to_string().into();
    let cell = metrics.cell;
    let height = rows.len().max(cursor.map_or(0, |c| c.row + 1));
    let cols = terminal.session.size.cols as usize;
    let selection = terminal.block_selection.filter(|s| s.block == block);
    let view = view.clone();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds: Bounds<Pixels>, hitbox, window, cx| {
            window.set_cursor_style(CursorStyle::IBeam, &hitbox);
            listen(&view, block, &rows, bounds, hitbox, cell, cols, window);
            let p = palette(cx);
            let theme = TermTheme::new(p.dark, p.panel);
            let colors: Colors = *view.read(cx).session.emulator().term.colors();
            let painter = Painter {
                theme,
                colors: &colors,
                cell,
                font_size: metrics.font_size,
            };
            let at = |row: usize, col: usize| {
                bounds.origin + point(cell.width * col as f32, cell.height * row as f32)
            };
            // a long output is drawn only where it can be seen
            let shown = window.content_mask().bounds;
            let above = f32::from(shown.top() - bounds.top()) / f32::from(cell.height);
            let below = f32::from(shown.bottom() - bounds.top()) / f32::from(cell.height);
            let first = above.max(0.0) as usize;
            let last = (below.ceil().max(0.0) as usize).min(rows.len());
            for (row, line) in rows.iter().enumerate().take(last).skip(first) {
                match selection.and_then(|s| s.columns(row, cols)) {
                    Some((from, to)) => {
                        let area = gpui::size(cell.width * (to - from) as f32, cell.height);
                        window.paint_quad(fill(
                            Bounds::new(at(row, from), area),
                            rgb(theme.selection),
                        ));
                        painter.row(line, at(row, 0), window, cx);
                    }
                    None => painter.row(line, at(row, 0), window, cx),
                }
            }
            if let Some(cursor) = cursor {
                let focused = focus.is_focused(window) && window.is_window_active();
                let start = at(cursor.row, cursor.col);
                paint_cursor(
                    &painter,
                    at(cursor.row, 0),
                    cursor.col,
                    rows.get(cursor.row),
                    cursor.shape,
                    focused,
                    blink_on,
                    window,
                    cx,
                );
                if !marked.is_empty() {
                    painter.text(&marked, Flags::UNDERLINE, theme.fg, start, None, window, cx);
                }
            }
        },
    )
    .w_full()
    .h(cell.height * height as f32)
}

#[allow(clippy::too_many_arguments)]
fn listen(
    view: &Entity<TerminalView>,
    block: u64,
    rows: &Rc<Vec<Row>>,
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    cell: Size<Pixels>,
    cols: usize,
    window: &mut Window,
) {
    let count = rows.len();
    if count == 0 {
        return;
    }
    let (target, rows) = (view.clone(), rows.clone());
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || e.button != MouseButton::Left
            || !hitbox.is_hovered(window)
        {
            return;
        }
        let (edge, inside) = cell_under(e.position, bounds, cell, count, cols);
        if let Some(row) = rows.get(inside.0) {
            let follow = follows_links(&e.modifiers);
            target.update(cx, |view, cx| {
                view.block_mouse_down(block, edge, inside, row, e.click_count, follow, cx);
            });
        }
    });
    let target = view.clone();
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && e.pressed_button == Some(MouseButton::Left) {
            let (edge, _) = cell_under(e.position, bounds, cell, count, cols);
            target.update(cx, |view, cx| view.block_mouse_drag(block, edge, cx));
        }
    });
    let target = view.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble {
            target.update(cx, |view, _| view.block_mouse_up());
        }
    });
}

pub fn card(view: &Entity<TerminalView>, ix: usize, _: &mut Window, cx: &mut App) -> AnyElement {
    let rows = view.update(cx, |view, _| view.output_rows(ix));
    let p = palette(cx);
    let terminal = view.read(cx);
    let Some(block) = terminal.blocks().get(ix).cloned() else {
        return div().into_any_element();
    };
    let id = block.id;
    let running = block.status == Status::Running;
    let failed = block.status == Status::Failed;
    let has_output = !block.output.is_empty() || (running && !rows.is_empty());
    let open = running || (has_output && !block.collapsed);
    let selected = terminal.selected == Some(id);
    let revealed = selected || terminal.hovered == Some(id);
    let cursor = running.then(|| {
        let emulator = terminal.session.emulator();
        let grid = emulator.term.grid();
        let at = grid.cursor.point;
        let style = emulator.term.cursor_style();
        // the live rows end at the cursor's line: count from their end
        let shown = emulator.term.mode().contains(TermMode::SHOW_CURSOR);
        shown.then_some(LiveCursor {
            row: rows.len().saturating_sub(usize::from(at.column.0 > 0)),
            col: at.column.0,
            shape: style.shape,
        })
    });
    let cursor = cursor.flatten();
    let line_count = block.output.lines.len();

    let border = if failed {
        p.danger.opacity(0.4)
    } else if selected {
        p.border_strong
    } else {
        p.border
    };
    let fill: Hsla = if failed {
        p.danger.opacity(0.08)
    } else {
        p.surface.opacity(0.6)
    };
    let meta = |text: SharedString, color: Hsla| {
        div()
            .flex_none()
            .text_size(sz(11.0))
            .text_color(color)
            .child(text)
    };

    let mut buttons = div().flex().flex_none().gap(sz(4.0));
    // Stop does not wait for the pointer
    if running && !revealed {
        let target = view.clone();
        buttons = buttons.child(action(("stop", id), "square", cx, move |_, cx| {
            target.update(cx, |view, cx| view.interrupt(cx));
        }));
    }
    if revealed {
        let command = block.command.clone();
        buttons = buttons.child(action(("copy-command", id), "copy", cx, move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
        }));
        if has_output && !running {
            let text = block.output.text();
            buttons = buttons.child(action(
                ("copy-output", id),
                "clipboard",
                cx,
                move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                },
            ));
        }
        let target = view.clone();
        if running {
            buttons = buttons.child(action(("stop", id), "square", cx, move |_, cx| {
                target.update(cx, |view, cx| view.interrupt(cx));
            }));
        } else {
            let command = block.command.clone();
            buttons = buttons.child(action(
                ("rerun", id),
                "rotate-ccw",
                cx,
                move |window, cx| {
                    target.update(cx, |view, cx| view.rerun(command.clone(), window, cx));
                },
            ));
        }
    }

    let header = div()
        .id(("block-header", id))
        .w_full()
        .flex()
        .items_start()
        .gap(sz(8.0))
        .when(has_output && !running, |s| s.cursor_pointer())
        .child(
            // the column is kept for blocks without output too, so the commands line up
            div()
                .w(sz(14.0))
                .h(sz(20.0))
                .flex()
                .flex_none()
                .items_center()
                .children(has_output.then(|| {
                    let name = if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    };
                    icon(name, 13.0, p.muted)
                })),
        )
        .children(block.cwd.as_deref().map(|cwd| {
            div()
                .flex_none()
                .font_family(theme::FONT_MONO)
                .text_size(sz(12.5))
                .line_height(sz(20.0))
                .text_color(p.muted)
                .child(SharedString::from(leaf(cwd).to_string()))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(theme::FONT_MONO_MEDIUM)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_size(sz(13.0))
                .line_height(sz(20.0))
                .child(SharedString::from(block.command.clone())),
        )
        .child(
            div()
                .h(sz(20.0))
                .flex()
                .flex_none()
                .items_center()
                .gap(sz(10.0))
                .when(running, |s| {
                    s.child(icon("loader-circle", 13.0, p.warn))
                        .child(meta(t(cx, "block.running"), p.warn))
                })
                .children(block.exit_code.filter(|c| *c != 0).map(|code| {
                    chip(tf(cx, "block.exit", &[("code", &code.to_string())]), cx)
                        .bg(p.danger.opacity(0.16))
                        .text_color(p.danger)
                }))
                .when(has_output && !open, |s| {
                    s.child(meta(
                        if line_count == 1 {
                            t(cx, "block.line")
                        } else {
                            tf(cx, "block.lines", &[("n", &line_count.to_string())])
                        },
                        p.subtle,
                    ))
                })
                .children(block.ended_at.map(|end| {
                    meta(
                        format_duration((end - block.started_at).max(0) as u64).into(),
                        p.muted,
                    )
                }))
                .when(block.used_alt_screen, |s| {
                    s.child(meta(t(cx, "block.interactive"), p.subtle))
                })
                .when(revealed || running, |s| s.child(buttons)),
        )
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.selected = Some(id);
                    if has_output && !running {
                        view.toggle_block(id, cx);
                    }
                    cx.notify();
                });
            }
        });

    let body = open.then(|| {
        div()
            .w_full()
            .pt(sz(6.0))
            .children(block.output.truncated.then(|| {
                div()
                    .text_size(sz(11.0))
                    .text_color(p.warn)
                    .child(t(cx, "block.truncated"))
            }))
            .child(output(id, rows.clone(), cursor, view, cx))
    });

    // list padding 10 + border 1 + card padding 12 = BLOCK_INSET
    div()
        .w_full()
        .px(sz(10.0))
        .pt(sz(8.0))
        .when(ix + 1 == terminal.blocks().len(), |s| s.pb(sz(8.0)))
        .child(
            div()
                .id(("block", id))
                .w_full()
                .px(sz(12.0))
                .py(sz(8.0))
                .rounded(sz(theme::RADIUS_MD))
                .border_1()
                .border_color(border)
                .bg(fill)
                .on_hover({
                    let view = view.clone();
                    move |over, _, cx| {
                        let over = *over;
                        view.update(cx, |view, cx| {
                            if over {
                                view.hovered = Some(id);
                            } else if view.hovered == Some(id) {
                                view.hovered = None;
                            }
                            cx.notify();
                        });
                    }
                })
                .child(header)
                .children(body),
        )
        .text_color(p.fg)
        .line_height(px(20.0))
        .into_any_element()
}
