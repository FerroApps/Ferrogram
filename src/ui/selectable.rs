//! Message text the mouse can select, like Telegram Desktop: press and drag
//! over a bubble's text, Ctrl+C copies the selection, a click anywhere else
//! or Escape clears it. iced's `text` / `rich_text` have no selection, so
//! this widget lays its spans out like `rich_text` and reads the laid-out
//! cosmic-text buffer for hit tests and highlight rectangles.
//!
//! Spans may carry a link (a URL): a click on it that selects nothing
//! publishes `on_link(url)`, and the pointer becomes a hand over it.
//!
//! A press is never captured, so the bubble's double click (reply) and right
//! click (message menu) keep working over the text. The selection lives in
//! the widget's tree state and is dropped when the text changes, so a list
//! that shifts under it never copies another message.

use iced::advanced::clipboard::{self, Clipboard};
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::graphics::text::cosmic_text::{Buffer, Cursor};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::text::{self as core_text, Paragraph as _, Span};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Renderer as _, Shell};
use iced::alignment;
use iced::widget::text::{LineHeight, Shaping, Wrapping};
use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Theme, keyboard, mouse,
};

/// A text position: hard line (split at `\n`) and byte index in that line.
pub type Pos = (usize, usize);

/// Rich text whose content can be selected and copied.
pub struct SelectableText<'a, Message> {
    spans: Vec<Span<'a, String, Font>>,
    size: f32,
    font: Option<Font>,
    wrapping: Wrapping,
    selection: Color,
    enabled: bool,
    on_link: Option<Box<dyn Fn(String) -> Message + 'a>>,
}

impl<'a, Message> SelectableText<'a, Message> {
    pub fn new(spans: Vec<Span<'a, String, Font>>, size: f32, selection: Color) -> Self {
        Self {
            spans,
            size,
            font: None,
            // Word wrap, breaking a word that is wider than the line (long
            // links) at glyph level instead of letting it overflow the bubble.
            wrapping: Wrapping::WordOrGlyph,
            selection,
            enabled: true,
            on_link: None,
        }
    }

    /// The message to publish when a link span is clicked.
    pub fn on_link(mut self, f: impl Fn(String) -> Message + 'a) -> Self {
        self.on_link = Some(Box::new(f));
        self
    }

    pub fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    pub fn wrapping(mut self, wrapping: Wrapping) -> Self {
        self.wrapping = wrapping;
        self
    }

    /// A disabled text ignores the mouse (e.g. in "Select messages" mode).
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

#[derive(Default)]
struct State {
    spans: Vec<Span<'static, String, Font>>,
    paragraph: Paragraph,
    anchor: Option<Pos>,
    head: Option<Pos>,
    dragging: bool,
}

impl State {
    fn clear(&mut self) -> bool {
        let had = self.range().is_some();
        self.anchor = None;
        self.head = None;
        self.dragging = false;
        had
    }

    /// The selected range, start first; `None` when nothing is selected.
    fn range(&self) -> Option<(Pos, Pos)> {
        let (a, h) = (self.anchor?, self.head?);
        (a != h).then(|| ordered(a, h))
    }
}

/// `a` and `b` with the earlier position first.
pub fn ordered(a: Pos, b: Pos) -> (Pos, Pos) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The text between `start` and `end` of `lines` (hard lines, joined with
/// `\n`). Indices past a line's end or inside a UTF-8 sequence are moved to
/// the nearest valid boundary at or before them.
pub fn selected_text(lines: &[&str], start: Pos, end: Pos) -> String {
    let (start, end) = ordered(start, end);
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i < start.0 || i > end.0 {
            continue;
        }
        let from = if i == start.0 {
            floor_boundary(line, start.1)
        } else {
            0
        };
        let to = if i == end.0 {
            floor_boundary(line, end.1)
        } else {
            line.len()
        };
        if i > start.0 {
            out.push('\n');
        }
        if from < to {
            out.push_str(&line[from..to]);
        }
    }
    out
}

fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn lines(buffer: &Buffer) -> Vec<&str> {
    buffer.lines.iter().map(|l| l.text()).collect()
}

/// The text position under `p` (relative to the text's top-left corner);
/// points above the text map to its start, below it to its end.
fn hit(buffer: &Buffer, p: Point, height: f32) -> Option<Pos> {
    if p.y < 0.0 {
        return Some((0, 0));
    }
    if p.y >= height {
        let last = buffer.lines.len().checked_sub(1)?;
        return Some((last, buffer.lines[last].text().len()));
    }
    buffer.hit(p.x, p.y).map(|c| (c.line, c.index))
}

fn spans_text<'s>(
    t: core_text::Text<(), Font>,
    spans: &'s [Span<'s, String, Font>],
) -> core_text::Text<&'s [Span<'s, String, Font>], Font> {
    core_text::Text {
        content: spans,
        bounds: t.bounds,
        size: t.size,
        line_height: t.line_height,
        font: t.font,
        align_x: t.align_x,
        align_y: t.align_y,
        shaping: t.shaping,
        wrapping: t.wrapping,
    }
}

fn is_copy(
    key: &keyboard::Key,
    physical: &keyboard::key::Physical,
    m: keyboard::Modifiers,
) -> bool {
    use keyboard::key::{Code, Physical};
    m.command()
        && !m.alt()
        && (matches!(physical, Physical::Code(Code::KeyC))
            || matches!(key.as_ref(), keyboard::Key::Character("c")))
}

/// The URL of the link span under `p` (relative to the text's top-left).
fn link_at<'s>(
    paragraph: &Paragraph,
    spans: &'s [Span<'_, String, Font>],
    p: Point,
) -> Option<&'s str> {
    let i = paragraph.hit_span(p)?;
    // `hit_span` maps a point past a wrapped line's end to the next glyph:
    // only a point on the span's own glyphs counts.
    if !paragraph.span_bounds(i).iter().any(|r| r.contains(p)) {
        return None;
    }
    spans.get(i)?.link.as_deref()
}

impl<Message> Widget<Message, Theme, iced::Renderer> for SelectableText<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let (spans, size, font, wrapping) = (&self.spans, self.size, self.font, self.wrapping);
        layout::sized(limits, Length::Shrink, Length::Shrink, |limits| {
            let bounds = limits.max();
            let size = Pixels(size);
            let font =
                font.unwrap_or_else(|| iced::advanced::text::Renderer::default_font(renderer));
            let shape = core_text::Text {
                content: (),
                bounds,
                size,
                line_height: LineHeight::default(),
                font,
                align_x: core_text::Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: Shaping::Advanced,
                wrapping,
            };
            if state.spans != *spans {
                state.paragraph = Paragraph::with_spans(spans_text(shape, spans));
                state.spans = spans.iter().cloned().map(Span::to_static).collect();
                state.clear();
            } else {
                match state.paragraph.compare(shape) {
                    core_text::Difference::None => {}
                    core_text::Difference::Bounds => state.paragraph.resize(bounds),
                    core_text::Difference::Shape => {
                        state.paragraph = Paragraph::with_spans(spans_text(shape, spans));
                    }
                }
            }
            state.paragraph.min_bounds()
        })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<State>();
        if let Some((start, end)) = state.range() {
            let (start, end) = (Cursor::new(start.0, start.1), Cursor::new(end.0, end.1));
            for run in state.paragraph.buffer().layout_runs() {
                if run.line_i < start.line || run.line_i > end.line {
                    continue;
                }
                let Some((x, w)) = run.highlight(start, end) else {
                    continue;
                };
                if w <= 0.0 {
                    continue;
                }
                renderer.fill_quad(
                    Quad {
                        bounds: Rectangle::new(
                            Point::new(bounds.x + x, bounds.y + run.line_top),
                            Size::new(w, run.line_height),
                        ),
                        ..Quad::default()
                    },
                    self.selection,
                );
            }
        }
        iced::advanced::widget::text::draw(
            renderer,
            defaults,
            bounds,
            &state.paragraph,
            iced::advanced::widget::text::Style::default(),
            viewport,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                match cursor.position_over(bounds).filter(|_| self.enabled) {
                    Some(p) => {
                        let rel = Point::new(p.x - bounds.x, p.y - bounds.y);
                        let pos = hit(state.paragraph.buffer(), rel, bounds.height);
                        let had = state.range().is_some();
                        state.anchor = pos;
                        state.head = pos;
                        state.dragging = pos.is_some();
                        if had {
                            shell.request_redraw();
                        }
                    }
                    None => {
                        if state.clear() {
                            shell.request_redraw();
                        }
                    }
                }
            }
            // The cursor, not the event's position: inside a scrollable
            // only the cursor is translated to the content's coordinates.
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                let Some(position) = cursor.position() else {
                    return;
                };
                let rel = Point::new(position.x - bounds.x, position.y - bounds.y);
                let pos = hit(state.paragraph.buffer(), rel, bounds.height);
                if pos.is_some() && pos != state.head {
                    state.head = pos;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                // A click (nothing selected) on a link opens it.
                if state.range().is_none()
                    && let Some(on_link) = &self.on_link
                    && let Some(p) = cursor.position_over(bounds)
                {
                    let rel = Point::new(p.x - bounds.x, p.y - bounds.y);
                    if let Some(url) = link_at(&state.paragraph, &state.spans, rel) {
                        shell.publish(on_link(url.to_string()));
                    }
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) => {
                if matches!(key, keyboard::Key::Named(keyboard::key::Named::Escape)) {
                    if state.clear() {
                        shell.request_redraw();
                    }
                } else if is_copy(key, physical_key, *modifiers)
                    && let Some((start, end)) = state.range()
                {
                    let text = selected_text(&lines(state.paragraph.buffer()), start, end);
                    clipboard.write(clipboard::Kind::Standard, text);
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let over_link = !state.dragging
            && self.on_link.is_some()
            && cursor.position_over(bounds).is_some_and(|p| {
                let rel = Point::new(p.x - bounds.x, p.y - bounds.y);
                link_at(&state.paragraph, &state.spans, rel).is_some()
            });
        if self.enabled && over_link {
            mouse::Interaction::Pointer
        } else if self.enabled && (state.dragging || cursor.is_over(bounds)) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

impl<'a, Message: 'a> From<SelectableText<'a, Message>> for Element<'a, Message> {
    fn from(t: SelectableText<'a, Message>) -> Self {
        Element::new(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_inside_one_line_in_either_direction() {
        let l = ["hello world"];
        assert_eq!(selected_text(&l, (0, 6), (0, 11)), "world");
        assert_eq!(selected_text(&l, (0, 11), (0, 6)), "world");
    }

    #[test]
    fn joins_hard_lines_with_newlines() {
        let l = ["first", "", "third line"];
        assert_eq!(selected_text(&l, (0, 2), (2, 5)), "rst\n\nthird");
        assert_eq!(selected_text(&l, (0, 0), (2, 99)), "first\n\nthird line");
    }

    #[test]
    fn never_cuts_a_utf8_sequence() {
        let l = ["añb 👍 c"];
        // Byte 2 is inside "ñ", byte 6 inside the emoji: both move back.
        assert_eq!(selected_text(&l, (0, 2), (0, 6)), "ñb ");
    }

    #[test]
    fn breaks_a_long_link_to_fit_the_line() {
        let url = format!("https://example.com/reset/?token={}", "a1B2c3D4".repeat(20));
        let wrapping = SelectableText::<()>::new(Vec::new(), 14.0, Color::BLACK).wrapping;
        let bounds = Size::new(200.0, f32::INFINITY);
        let text = core_text::Text {
            content: url.as_str(),
            bounds,
            size: Pixels(14.0),
            line_height: LineHeight::default(),
            font: Font::default(),
            align_x: core_text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::Advanced,
            wrapping,
        };
        let one_line = Paragraph::with_text(core_text::Text {
            wrapping: Wrapping::None,
            ..text
        });
        let wrapped = Paragraph::with_text(text);
        assert!(one_line.min_bounds().width > bounds.width);
        assert!(wrapped.min_bounds().width <= bounds.width);
        assert!(wrapped.min_bounds().height > one_line.min_bounds().height);
    }

    /// Clicks or drags over "go https://example.com/x now" laid out alone.
    fn published(events: &[(f32, bool)]) -> Vec<String> {
        use iced::advanced::clipboard;
        use iced_runtime::user_interface::{Cache, UserInterface};
        let spans = vec![
            iced::widget::span("go "),
            iced::widget::span("https://example.com/x").link("https://example.com/x".to_string()),
            iced::widget::span(" now"),
        ];
        let el: Element<'_, String> = SelectableText::new(spans, 14.0, Color::BLACK)
            .on_link(|u| u)
            .into();
        let mut renderer =
            iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(14.0)));
        let mut ui =
            UserInterface::build(el, Size::new(600.0, 100.0), Cache::default(), &mut renderer);
        let mut out = Vec::new();
        for &(x, down) in events {
            let at = Point::new(x, 8.0);
            let button = if down {
                mouse::Event::ButtonPressed(mouse::Button::Left)
            } else {
                mouse::Event::ButtonReleased(mouse::Button::Left)
            };
            let _ = ui.update(
                &[
                    Event::Mouse(mouse::Event::CursorMoved { position: at }),
                    Event::Mouse(button),
                ],
                mouse::Cursor::Available(at),
                &mut renderer,
                &mut clipboard::Null,
                &mut out,
            );
        }
        out
    }

    #[test]
    fn a_click_on_a_link_opens_it_but_a_drag_or_plain_text_does_not() {
        // "go " is ~20 px wide at 14 px: x = 60 is inside the link.
        assert_eq!(
            published(&[(60.0, true), (60.0, false)]),
            ["https://example.com/x"]
        );
        assert!(published(&[(60.0, true), (100.0, false)]).is_empty());
        assert!(published(&[(5.0, true), (5.0, false)]).is_empty());
        assert!(published(&[(590.0, true), (590.0, false)]).is_empty());
    }
}
