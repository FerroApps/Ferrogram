//! Short UI motion: popups and dialogs that pop in, a dim backdrop that fades
//! in, a chat that fades in when it is opened, and hover highlights that fade.
//!
//! Every effect is a self-contained wrapper widget: it keeps its clock in its
//! own widget-tree state, starts on the first `RedrawRequested` it sees and
//! asks for the next frame only while it is still moving, so nothing ticks the
//! app (no subscription, no messages) and a settled screen costs nothing.
//! Layout never changes: effects only transform or tint what is drawn, so the
//! content is clickable from the first frame and nothing below reflows.
//!
//! The renderer has no layer opacity, so a "fade" draws a veil of the surface
//! colour over the content and lifts it. Durations stay well under 200 ms:
//! the UI must feel fluid, never slower.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::theme::{POPUP_RADIUS, Palette};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{self, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay};
use iced::{
    Border, Color, Element, Event, Length, Point, Rectangle, Size, Transformation, Vector, window,
};

/// Popups and menus.
pub const POP: Duration = Duration::from_millis(140);
/// Dialogs and their backdrop.
pub const DIALOG: Duration = Duration::from_millis(170);
/// A chat that was just opened.
pub const SWITCH: Duration = Duration::from_millis(160);
/// Hover highlight, in and out.
pub const HOVER: Duration = Duration::from_millis(110);

/// How far a popup grows from: 94 % of its size.
const POP_SCALE: f32 = 0.94;
/// Veil over a chat on its first frame (popups start fully veiled).
const SWITCH_VEIL: f32 = 0.6;
/// How far a chat slides up while it fades in.
const SWITCH_SHIFT: f32 = 6.0;

/// Ease-out cubic: fast start, soft landing.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Linear progress `0..=1` of an effect that started at `start`.
pub fn progress(start: Option<Instant>, now: Instant, duration: Duration) -> f32 {
    match start {
        // Not started yet: the first frame shows the starting pose.
        None => 0.0,
        Some(_) if duration.is_zero() => 1.0,
        Some(s) => {
            (now.saturating_duration_since(s).as_secs_f32() / duration.as_secs_f32()).min(1.0)
        }
    }
}

/// Where a popup grows from, as a fraction of its own size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Origin(pub f32, pub f32);

impl Origin {
    pub const CENTER: Origin = Origin(0.5, 0.5);
    pub const TOP: Origin = Origin(0.5, 0.0);
    pub const TOP_LEFT: Origin = Origin(0.0, 0.0);
    pub const TOP_RIGHT: Origin = Origin(1.0, 0.0);
    pub const BOTTOM: Origin = Origin(0.5, 1.0);
    pub const BOTTOM_LEFT: Origin = Origin(0.0, 1.0);
    pub const BOTTOM_RIGHT: Origin = Origin(1.0, 1.0);
}

#[derive(Debug, Clone, Copy)]
enum Effect {
    /// Grow from `Origin` while a veil of `Color` (rounded by `f32`) lifts.
    Pop(Origin, Color, f32),
    /// Draw a backdrop of `Color` whose alpha rises from 0.
    Scrim(Color),
    /// Slide up a little while a veil of `Color` lifts.
    Fade(Color),
    /// A highlight of `Color` (rounded by `f32`) behind the content that fades
    /// in while the cursor is over it and out when it leaves.
    Hover(Color, f32),
}

/// See the module docs.
pub struct Motion<'a, Message, Theme, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    effect: Effect,
    duration: Duration,
    key: u64,
}

#[derive(Debug)]
struct State {
    key: u64,
    start: Cell<Option<Instant>>,
    now: Cell<Instant>,
    /// Hover only: the hover state and the highlight level when it changed.
    hovered: bool,
    from: f32,
}

impl State {
    fn new(key: u64) -> Self {
        Self {
            key,
            start: Cell::new(None),
            now: Cell::new(Instant::now()),
            hovered: false,
            from: 0.0,
        }
    }
}

/// A popup or menu card: grows from `origin` while its content fades in over
/// its own surface (`surface`, corners `radius`).
pub fn pop<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    origin: Origin,
    surface: Color,
    radius: f32,
) -> Motion<'a, Message, Theme, Renderer> {
    Motion::new(content, Effect::Pop(origin, surface, radius), POP)
}

/// A `theme::popup` card (menus, pickers, toasts) that pops from `origin`.
pub fn popup<'a, Message, Theme, Renderer>(
    card: impl Into<Element<'a, Message, Theme, Renderer>>,
    origin: Origin,
    p: Palette,
) -> Motion<'a, Message, Theme, Renderer> {
    pop(card, origin, p.bg_elevated, POPUP_RADIUS)
}

/// A dim backdrop of `color` behind `content` that fades in.
pub fn scrim<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    color: Color,
) -> Motion<'a, Message, Theme, Renderer> {
    Motion::new(content, Effect::Scrim(color), DIALOG)
}

/// Fades `content` in over `surface` (its background) each time `key`
/// changes, e.g. the open chat.
pub fn fade<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    surface: Color,
    key: u64,
) -> Motion<'a, Message, Theme, Renderer> {
    Motion::new(content, Effect::Fade(surface), SWITCH).key(key)
}

/// A hover highlight of `color` that fades in and out behind `content`,
/// whose own style must not paint one.
pub fn hover<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    color: Color,
    radius: f32,
) -> Motion<'a, Message, Theme, Renderer> {
    Motion::new(content, Effect::Hover(color, radius), HOVER)
}

impl<'a, Message, Theme, Renderer> Motion<'a, Message, Theme, Renderer> {
    fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        effect: Effect,
        duration: Duration,
    ) -> Self {
        Self {
            content: content.into(),
            effect,
            duration,
            key: 0,
        }
    }

    /// Restarts the effect whenever this value changes between views.
    pub fn key(mut self, key: u64) -> Self {
        self.key = key;
        self
    }

    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// Eased progress for drawing.
    fn eased(&self, state: &State) -> f32 {
        ease_out(progress(state.start.get(), state.now.get(), self.duration))
    }

    /// Hover highlight level `0..=1` at the state's current time.
    fn hover_level(&self, state: &State) -> f32 {
        let t = match state.start.get() {
            // Never hovered.
            None => return if state.hovered { 1.0 } else { 0.0 },
            Some(_) => self.eased(state),
        };
        let to = if state.hovered { 1.0 } else { 0.0 };
        state.from + (to - state.from) * t
    }

    /// The transformation that draws the content in its current pose.
    fn transformation(&self, bounds: Rectangle, t: f32) -> Option<Transformation> {
        match self.effect {
            Effect::Pop(Origin(ox, oy), _, _) if t < 1.0 => {
                let s = POP_SCALE + (1.0 - POP_SCALE) * t;
                let o = Point::new(bounds.x + bounds.width * ox, bounds.y + bounds.height * oy);
                Some(
                    Transformation::translate(o.x, o.y)
                        * Transformation::scale(s)
                        * Transformation::translate(-o.x, -o.y),
                )
            }
            Effect::Fade(_) if t < 1.0 => {
                Some(Transformation::translate(0.0, SWITCH_SHIFT * (1.0 - t)))
            }
            _ => None,
        }
    }
}

/// Veil alpha: lifts faster than the motion, so content shows early.
fn veil_alpha(t: f32) -> f32 {
    let v = 1.0 - t;
    v * v
}

fn quad(bounds: Rectangle, radius: f32) -> Quad {
    Quad {
        bounds,
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..Quad::default()
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for Motion<'_, Message, Theme, Renderer>
where
    Renderer: renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(self.key))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.key != self.key {
            *state = State::new(self.key);
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        {
            let state = tree.state.downcast_mut::<State>();
            match (self.effect, event) {
                (
                    Effect::Hover(..),
                    Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_)),
                ) => {
                    let now = match event {
                        Event::Window(window::Event::RedrawRequested(now)) => *now,
                        _ => Instant::now(),
                    };
                    let over = cursor.is_over(layout.bounds());
                    if over != state.hovered {
                        state.now.set(now);
                        let level = self.hover_level(state);
                        state.from = level;
                        state.hovered = over;
                        state.start.set(Some(now));
                        shell.request_redraw();
                    } else if let Event::Window(window::Event::RedrawRequested(now)) = event {
                        state.now.set(*now);
                        if state.start.get().is_some()
                            && progress(state.start.get(), *now, self.duration) < 1.0
                        {
                            shell.request_redraw();
                        }
                    }
                }
                (_, Event::Window(window::Event::RedrawRequested(now))) => {
                    if state.start.get().is_none() {
                        state.start.set(Some(*now));
                    }
                    state.now.set(*now);
                    if progress(state.start.get(), *now, self.duration) < 1.0 {
                        shell.request_redraw();
                    }
                }
                _ => {}
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let content = &tree.children[0];

        if let Effect::Hover(color, radius) = self.effect {
            let level = self.hover_level(state);
            if level > 0.0 {
                renderer.fill_quad(
                    quad(bounds, radius),
                    Color {
                        a: color.a * level,
                        ..color
                    },
                );
            }
            self.content
                .as_widget()
                .draw(content, renderer, theme, style, layout, cursor, viewport);
            return;
        }

        let t = self.eased(state);
        if let Effect::Scrim(color) = self.effect {
            renderer.fill_quad(
                quad(bounds, 0.0),
                Color {
                    a: color.a * t,
                    ..color
                },
            );
        }
        let draw_content = |renderer: &mut Renderer| {
            self.content
                .as_widget()
                .draw(content, renderer, theme, style, layout, cursor, viewport);
            let veil = match self.effect {
                Effect::Pop(_, c, r) => Some((c, r, 1.0)),
                // The chat stays readable from the first frame: switching
                // must never look like a blank wait.
                Effect::Fade(c) => Some((c, 0.0, SWITCH_VEIL)),
                _ => None,
            };
            if let Some((color, radius, max)) = veil {
                let a = max * veil_alpha(t);
                if a > 0.0 {
                    // A layer of its own: within one layer quads are drawn
                    // below text and images.
                    renderer.with_layer(bounds, |renderer| {
                        renderer.fill_quad(
                            quad(bounds, radius),
                            Color {
                                a: a * color.a,
                                ..color
                            },
                        );
                    });
                }
            }
        };
        match self.transformation(bounds, t) {
            // Clipped to the content's own box: the pose never spills over
            // its neighbours (a child layer draws above the parent's later
            // primitives).
            Some(tr) => renderer.with_layer(
                bounds.intersection(viewport).unwrap_or(bounds),
                |renderer| {
                    renderer.with_transformation(tr, draw_content);
                },
            ),
            None => draw_content(renderer),
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<Motion<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: renderer::Renderer + 'a,
{
    fn from(m: Motion<'a, Message, Theme, Renderer>) -> Self {
        Element::new(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_lands_and_stays_in_range() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert_eq!(ease_out(2.0), 1.0);
        // Ease-out: ahead of linear in the middle.
        assert!(ease_out(0.5) > 0.5);
    }

    #[test]
    fn progress_runs_from_start_to_end() {
        let s = Instant::now();
        assert_eq!(progress(None, s, POP), 0.0);
        assert_eq!(progress(Some(s), s, POP), 0.0);
        assert!(progress(Some(s), s + POP / 2, POP) > 0.0);
        assert_eq!(progress(Some(s), s + POP * 3, POP), 1.0);
    }

    #[test]
    fn veil_lifts_before_the_motion_ends() {
        assert_eq!(veil_alpha(0.0), 1.0);
        assert_eq!(veil_alpha(1.0), 0.0);
        assert!(veil_alpha(0.5) < 0.5);
    }

    #[test]
    fn effects_stay_short() {
        for d in [POP, DIALOG, SWITCH, HOVER] {
            assert!(d <= Duration::from_millis(200), "{d:?} feels slow");
        }
    }
}
