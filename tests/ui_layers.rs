//! Layout-level regression tests for the flicker reports: the real views are
//! laid out with iced's `UserInterface` on the CPU renderer (no window) and
//! probed with a cursor. A modal layer must hide the cursor from every layer
//! below it, otherwise hover highlights and pointer shapes of the hidden chat
//! list change under the dim backdrop as the mouse moves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrogram::app::{App, Done, Message, Ui};
use ferrogram::config::Config;
use ferrogram::mock::{self, FakeOptions, FakeTelegram};
use ferrogram::net::ApiHandle;
use iced::advanced::clipboard;
use iced::advanced::mouse;
use iced::{Pixels, Point, Size};
use iced_runtime::user_interface::{Cache, State, UserInterface};

const WINDOW: Size = Size::new(1180.0, 760.0);

fn signed_in_app() -> App {
    let mut cfg = Config::from_env(&["ferrogram".into(), "--mock".into()]);
    cfg.notifications = false;
    let mut app = App::boot(cfg).0;
    let fake = FakeTelegram::new(FakeOptions {
        logged_in: true,
        live_simulation: false,
        ..Default::default()
    });
    let _ = app.update(Message::Done(Done::ApiReady(Ok(ApiHandle(fake)))));
    let _ = app.update(Message::Done(Done::Restored(Ok(Some(mock::me())))));
    let _ = app.update(Message::Done(Done::Dialogs(Ok(mock::mock_chats()))));
    app
}

fn renderer() -> iced::Renderer {
    iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(
        iced::Font::DEFAULT,
        Pixels(16.0),
    ))
}

/// The pointer shape the real view asks for with the cursor at `at`.
fn interaction_at(app: &App, at: Point) -> mouse::Interaction {
    let mut renderer = renderer();
    let mut ui = UserInterface::build(
        ferrogram::ui::view(app),
        WINDOW,
        Cache::default(),
        &mut renderer,
    );
    let cursor = mouse::Cursor::Available(at);
    let mut messages: Vec<Message> = Vec::new();
    let (state, _) = ui.update(
        &[iced::Event::Mouse(mouse::Event::CursorMoved {
            position: at,
        })],
        cursor,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    match state {
        State::Updated {
            mouse_interaction, ..
        } => mouse_interaction,
        State::Outdated => mouse::Interaction::None,
    }
}

/// Middle of the first chat row (a button: pointer when nothing covers it).
const ROW: Point = Point::new(150.0, 100.0);

#[test]
fn chat_row_shows_pointer_without_a_modal() {
    let app = signed_in_app();
    assert_eq!(interaction_at(&app, ROW), mouse::Interaction::Pointer);
}

#[test]
fn settings_backdrop_hides_the_cursor_from_the_chat_list() {
    let mut app = signed_in_app();
    let _ = app.update(Message::Ui(Ui::OpenSettings));
    assert!(app.settings_open);
    assert_ne!(
        interaction_at(&app, ROW),
        mouse::Interaction::Pointer,
        "rows below the dim backdrop must not react to the pointer"
    );
}

#[test]
fn view_builds_the_same_icon_handles_every_frame() {
    use ferrogram::ui::icons::Icon;
    let a = Icon::Search.handle();
    let b = Icon::Search.handle();
    assert_eq!(a.id(), b.id());
    assert_eq!(
        ferrogram::ui::icons::tail_handle(true).id(),
        ferrogram::ui::icons::tail_handle(true).id()
    );
    assert_ne!(Icon::Search.handle().id(), Icon::Menu.handle().id());
}

fn open_chat(app: &mut App, chat: i64) {
    let _ = app.update(Message::Ui(Ui::SelectChat(chat)));
}

/// Lay the whole view out (no cursor): proves it builds without panicking.
fn lays_out(app: &App) {
    let mut renderer = renderer();
    let _ = UserInterface::build(
        ferrogram::ui::view(app),
        WINDOW,
        Cache::default(),
        &mut renderer,
    );
}

#[test]
fn header_menu_backdrop_hides_the_cursor_from_the_chat_list() {
    let mut app = signed_in_app();
    open_chat(&mut app, mock::ALICE);
    assert_eq!(interaction_at(&app, ROW), mouse::Interaction::Pointer);
    let _ = app.update(Message::Ui(Ui::ToggleHeaderMenu));
    assert!(app.header_menu.is_some());
    assert_ne!(
        interaction_at(&app, ROW),
        mouse::Interaction::Pointer,
        "the menu's backdrop must swallow hover from the rows below"
    );
    // Entries of the menu itself are buttons: pointer inside the card.
    // (card is at the top right of the chat pane, under the header)
    let inside = Point::new(WINDOW.width - 120.0, 90.0);
    assert_eq!(interaction_at(&app, inside), mouse::Interaction::Pointer);
}

#[test]
fn header_widgets_lay_out_for_every_state() {
    use ferrogram::app::chatmenu::HeaderMenu;
    let mut app = signed_in_app();
    open_chat(&mut app, mock::RUST_GROUP);
    for page in [HeaderMenu::Main, HeaderMenu::Mute, HeaderMenu::Folders] {
        let _ = app.update(Message::Ui(Ui::CloseHeaderMenu));
        let _ = app.update(Message::Ui(Ui::ToggleHeaderMenu));
        let _ = app.update(Message::Ui(Ui::HeaderMenuPage(page)));
        lays_out(&app);
    }
    let _ = app.update(Message::Ui(Ui::CloseHeaderMenu));
    // Search with a member filter and the open picker.
    let _ = app.update(Message::Ui(Ui::OpenChatSearch));
    let _ = app.update(Message::Ui(Ui::ChatSearchInput("rust".into())));
    let _ = app.update(Message::Ui(Ui::ChatSearchFromPicker));
    lays_out(&app);
    let _ = app.update(Message::Ui(Ui::ToggleChatSearch));
    // Selection bar, and each confirmation dialog.
    let _ = app.update(Message::Ui(Ui::StartSelect));
    lays_out(&app);
    let _ = app.update(Message::Ui(Ui::CancelSelect));
    for ask in [Ui::AskClearHistory, Ui::AskDeleteChat, Ui::AskLeave] {
        let _ = app.update(Message::Ui(ask));
        assert!(app.confirm.is_some());
        lays_out(&app);
        let _ = app.update(Message::Ui(Ui::ConfirmCancel));
    }
}

#[test]
fn confirm_dialog_backdrop_hides_the_cursor() {
    let mut app = signed_in_app();
    open_chat(&mut app, mock::ALICE);
    let _ = app.update(Message::Ui(Ui::AskClearHistory));
    assert!(app.confirm.is_some());
    assert_ne!(interaction_at(&app, ROW), mouse::Interaction::Pointer);
}

/// Remembers what the widgets copied.
#[derive(Default)]
struct RecordingClipboard(Option<String>);

impl clipboard::Clipboard for RecordingClipboard {
    fn read(&self, _kind: clipboard::Kind) -> Option<String> {
        self.0.clone()
    }

    fn write(&mut self, _kind: clipboard::Kind, contents: String) {
        self.0 = Some(contents);
    }
}

/// The leftmost point of the lowest message line that shows the text
/// cursor (selectable message text), scanning the history column with one
/// laid-out view.
fn last_text_line(app: &App) -> Point {
    let mut renderer = renderer();
    let mut ui = UserInterface::build(
        ferrogram::ui::view(app),
        WINDOW,
        Cache::default(),
        &mut renderer,
    );
    let mut messages: Vec<Message> = Vec::new();
    let mut y = WINDOW.height - 70.0;
    while y > 100.0 {
        let mut x = 350.0;
        while x < 900.0 {
            let at = Point::new(x, y);
            let (state, _) = ui.update(
                &[iced::Event::Mouse(mouse::Event::CursorMoved {
                    position: at,
                })],
                mouse::Cursor::Available(at),
                &mut renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            if let State::Updated {
                mouse_interaction: mouse::Interaction::Text,
                ..
            } = state
            {
                return at;
            }
            x += 3.0;
        }
        y -= 5.0;
    }
    panic!("no selectable message text on screen");
}

#[test]
fn dragging_over_a_message_selects_text_that_ctrl_c_copies() {
    use iced::keyboard::{self, Key, Modifiers, key};
    let mut app = signed_in_app();
    open_chat(&mut app, mock::ALICE);
    let _ = app.update(Message::Done(Done::NetHistory {
        chat: mock::ALICE,
        before: None,
        result: Ok(mock::mock_history(mock::ALICE)),
    }));
    let start = last_text_line(&app);
    let end = Point::new(start.x + 600.0, start.y);

    let mut renderer = renderer();
    let mut ui = UserInterface::build(
        ferrogram::ui::view(&app),
        WINDOW,
        Cache::default(),
        &mut renderer,
    );
    let mut clip = RecordingClipboard::default();
    let mut messages: Vec<Message> = Vec::new();
    let steps = [
        (
            start,
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ),
        (
            end,
            iced::Event::Mouse(mouse::Event::CursorMoved { position: end }),
        ),
        (
            end,
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ),
        (
            end,
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Character("c".into()),
                modified_key: Key::Character("c".into()),
                physical_key: key::Physical::Code(key::Code::KeyC),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::CTRL,
                text: None,
                repeat: false,
            }),
        ),
    ];
    for (at, event) in steps {
        let _ = ui.update(
            &[event],
            mouse::Cursor::Available(at),
            &mut renderer,
            &mut clip,
            &mut messages,
        );
    }
    let copied = clip.0.expect("Ctrl+C copied nothing");
    assert!(!copied.is_empty());
    assert!(
        mock::mock_history(mock::ALICE)
            .last()
            .is_some_and(|m| m.text.starts_with(&copied)),
        "copied text is not the start of the last message: {copied:?}"
    );
}
