use rune::{El, ScrollSpec, col, icon, row, spacer, text};
use rune_kit::{Markdown, MarkdownStyle, glyphs};

use super::super::{State, chrome::Cut, dock, frame::BAR_H};
use super::store::{Outcome, Turn};
use super::{Line, Menu, line, place, view};
use crate::theme::{radius, text as ty};

pub(crate) const DEFAULT_WIDTH: f32 = 440.0;
const MIN_WIDTH: f32 = 320.0;
const MAX_WIDTH: f32 = 760.0;

pub(crate) fn shown(s: &State) -> bool {
    s.agent_bar.docked && s.agent_bar.open && s.ui.panels && matches!(line::of(s), Line::Ask | Line::Working | Line::Review | Line::NoAgent)
}

pub(crate) fn resize(s: &mut State, width: f32) {
    s.agent_bar.chat_width = width.clamp(MIN_WIDTH, MAX_WIDTH);
}

pub(crate) fn reserve(s: &State, width: f32, mut layout: dock::Resolved) -> dock::Resolved {
    if shown(s) {
        let wanted = match s.agent_bar.chat_width { 0.0 => DEFAULT_WIDTH, w => w };
        layout.inspector = wanted.min((width - dock::MIN_CANVAS_W).max(MIN_WIDTH)).min(width);
        if width - layout.inspector - layout.sidebar < dock::MIN_CANVAS_W {
            layout.sidebar = 0.0;
        }
    }
    layout
}

pub(crate) fn set(s: &mut State, docked: bool) {
    dock::keeping_still(s, |s| {
        if docked { s.ui.panels = true; }
        s.agent_bar.menu = None;
        s.agent_bar.docked = docked;
    });
}

pub(super) fn open_button(s: &State) -> El {
    let c = &s.theme.c;
    view::soft(c, "agent-chat-open", "Open chat sidebar").w(view::SEG_H).justify_center()
        .help("Open chat sidebar").child(icon(&super::glyph::CHAT, 17.0).color(c.ink_muted))
        .on_press(|s: &mut State| set(s, true))
}

fn header(s: &State) -> El {
    let c = &s.theme.c;
    row().items_center().px(12.0).h(44.0).gap(4.0).border_sides([0.0,0.0,1.0,0.0], c.rule)
        .child(icon(&super::glyph::CHAT, 17.0).color(c.ink_muted))
        .child(text("Chat").font(ty::BODY_STRONG).color(c.ink))
        .child(spacer())
        .child(view::soft(c, "chat-latest", "Scroll to latest response").px(8.0)
            .child(text("Latest ↓").font(ty::LABEL_STRONG).color(c.ink_muted))
            .on_press_tx(|_: &mut State, tx| tx.scroll_to_bottom_instant("chat-thread")))
        .child(view::soft(c, "chat-float", "Return to floating bar").px(8.0)
            .child(text("Quick bar").font(ty::LABEL_STRONG).color(c.ink))
            .on_press(|s: &mut State| set(s, false)))
        .child(view::soft(c, "chat-close", "Close chat").w(view::SEG_H).justify_center()
            .child(icon(&glyphs::CLOSE, 15.0).color(c.ink_muted)).on_press(super::close))
}

fn entry(s: &State, index: usize, turn: &Turn, style: &MarkdownStyle) -> El {
    let c = &s.theme.c;
    let open = s.agent_bar.expanded_steps.contains(&index);
    let count = turn.steps.len();
    let mut body = col().key(format!("chat-turn-{index}")).gap(10.0).min_w(0.0)
        .child(col().ml(20.0).padding(12.0).gap(4.0).radius(radius::PANEL).fill(c.well)
            .child(text("You").font(ty::LABEL_STRONG).color(c.ink_muted))
            .child(text(turn.prompt.clone()).font(ty::BODY_MEDIUM).color(c.ink).wrap_anywhere().selectable(true)))
        .child(row().items_center().gap(6.0)
            .child(text(turn.agent.clone()).font(ty::BODY_STRONG).color(c.ink))
            .children((count > 0).then(|| {
                let label = format!("{count} tool step{}", if count == 1 { "" } else { "s" });
                view::soft(c, format!("chat-steps-{index}"), format!("{} {label}", if open { "Collapse" } else { "Expand" }))
                    .h(24.0).px(6.0).gap(4.0)
                    .child(text(if open { "▾" } else { "▸" }).font(ty::LABEL).color(c.ink_muted))
                    .child(text(label).font(ty::LABEL).color(c.ink_muted))
                    .on_press(move |s: &mut State| {
                        let expanded = &mut s.agent_bar.expanded_steps;
                        if !expanded.remove(&index) { expanded.insert(index); }
                    })
            })));
    if open {
        body = body.child(col().gap(6.0).pl(10.0).border_sides([0.0,0.0,0.0,2.0], c.rule)
            .children(turn.steps.iter().enumerate().map(|(i, step)| {
                text(format!("{}. {step}", i+1)).key(format!("chat-step-{index}-{i}")).font(ty::MONO).color(c.ink_muted).wrap_anywhere().selectable(true)
            })));
    }
    if !turn.reply.is_empty() {
        body = body.child(Markdown::new(turn.reply.clone()).selectable(true).tasks_read_only().scroll_wide(true)
            .render(style).key(format!("chat-reply-{index}")).min_w(0.0));
    }
    let status = match &turn.outcome {
        Outcome::Failed(reason) => Some((reason.as_str(), c.error)),
        Outcome::Stopped => Some(("Stopped", c.ink_muted)),
        Outcome::Running if turn.reply.is_empty() => Some(("Working…", c.ink_muted)),
        _ => None,
    };
    if let Some((message, color)) = status {
        body = body.child(text(message.to_owned()).font(ty::BODY).color(color).wrap_anywhere().selectable(true));
    }
    if let Some(stats) = &turn.timing {
        body = body.child(text(stats.label()).key(format!("chat-timing-{index}")).font(ty::FIGURE).color(c.ink_muted).wrap()
            .help("Other includes startup, waiting and unclassified time. Overlapping calls count once."));
    }
    if index + 1 == s.agent_bar.conversation.turns.len() && matches!(turn.outcome, Outcome::Failed(_) | Outcome::Stopped) {
        body = body.child(view::soft(c, "agent-retry", "Try again").child(text("Try again").font(ty::LABEL_STRONG).color(c.ink)).on_press(super::retry));
    }
    body.children(super::save::view(s, index, turn))
}

fn composer(s: &State, line: Line, width: f32) -> El {
    let c = &s.theme.c;
    if line != Line::Ask {
        return col().padding(8.0).children(view::line_view(s, line, width - 16.0));
    }
    let choice = s.agent_bar.choice();
    let model = choice.title(Menu::Model);
    let effort = choice.title(Menu::Effort);
    let options = view::soft(c, "chat-choice", format!("Model and effort. {model}, {effort}")).min_w(0.0).shrink()
        .child(Cut::Tail.text(format!("{model} · {effort}")).font(ty::LABEL).color(c.ink_muted).max_lines(1).shrink())
        .on_press(|s: &mut State| super::toggle_menu(s, Menu::Provider));
    col().key("agent-bar").mx(12.0).mt(10.0).mb(12.0).padding(8.0).gap(6.0).fill(c.well).radius(radius::PANEL)
        .child(row().px(4.0).child(view::input(s)))
        .child(row().items_center().gap(2.0).child(view::mark_button(s)).child(options).child(spacer())
            .child(view::mode_button(s, true)).child(view::send_button(s)))
}

pub(crate) fn panel(s: &State, width: f32, height: f32) -> El {
    let c = &s.theme.c;
    let line = line::of(s);
    let style = MarkdownStyle::from_kit(&s.theme.kit).text(c.ink).muted(c.ink_muted).body_font(ty::BODY)
        .heading_font(1, ty::HEADING).heading_font(2, ty::HEADING).heading_font(3, ty::BODY_STRONG);
    let turns = &s.agent_bar.conversation.turns;
    let thread = col().key("chat-thread").grow(1.0).min_h(0.0).min_w(0.0).padding(16.0).gap(24.0)
        .scroll(ScrollSpec { stick_bottom: true }).focusable(true).role("region").label("Conversation history")
        .children(turns.is_empty().then(|| text("Ask about the open design.").font(ty::BODY).color(c.ink_muted)))
        .children(turns.iter().enumerate().map(|(i, t)| entry(s, i, t, &style)));
    col().key("agent-chat").pin(None, Some(BAR_H), Some(0.0), Some(0.0)).w(width).fill(c.panel)
        .border_sides([0.0,0.0,0.0,1.0], c.rule).clip_rounded(0.0)
        .child(header(s)).child(thread)
        .children(super::answer::problem(s, width - 24.0).map(|p| p.mx(12.0)))
        .children(place::popover(s, line, width - 24.0, (height - 210.0).max(100.0)).map(|p| p.px(12.0).pb(6.0)))
        .child(composer(s, line, width))
}
