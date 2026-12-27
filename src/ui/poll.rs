//! Polls: the poll inside a bubble (answers to pick, then the results),
//! the paperclip's menu and the "New poll" dialog. State is in `app::poll`.

use iced::widget::{
    Column, Space, button, column, container, mouse_area, opaque, row, scrollable, text,
    text_input, toggler,
};
use iced::{Alignment, Color, Element, Length, Padding};

use super::icons::Icon;
use super::motion::{self, Origin};
use super::theme::{self, FONT_SEMIBOLD};
use super::widgets::{emoji_text, emoji_title, icon, modal};
use crate::app::poll::{MAX_ANSWERS, PollDraft};
use crate::app::{App, Message, POLL_QUESTION_ID, Ui};
use crate::i18n::{tr, trf};
use crate::model::{Message as ChatMessage, Poll};

/// The poll in a message bubble.
pub fn bubble<'a>(app: &'a App, msg: &'a ChatMessage, poll: &'a Poll) -> Element<'a, Message> {
    let (p, m) = (app.theme.palette, app.theme.metrics);
    let out = msg.outgoing;
    let accent = if out { Color::WHITE } else { p.link };
    let muted = if out { p.time_out } else { p.time_in };
    let kind = match (poll.closed, poll.quiz, poll.public_voters) {
        (true, _, _) => tr("Final results"),
        (false, true, false) => tr("Anonymous quiz"),
        (false, true, true) => tr("Quiz"),
        (false, false, false) => tr("Anonymous poll"),
        (false, false, true) => tr("Public poll"),
    };
    let mut col = Column::new()
        .spacing(6)
        .width(theme::POLL_WIDTH)
        .push(emoji_title(poll.question.clone(), m.font_m, p.text_primary))
        .push(text(kind).size(m.font_s).color(muted));
    let key = (msg.chat_id, msg.id);
    let live = msg.id > 0;
    if poll.shows_results() {
        for (i, a) in poll.answers.iter().enumerate() {
            let pct = poll.percent(i);
            let mark: Element<'a, Message> = if poll.quiz && a.correct {
                icon(Icon::Check, 14.0, p.success)
            } else if poll.quiz && a.chosen {
                icon(Icon::X, 14.0, p.danger)
            } else if a.chosen {
                icon(Icon::Check, 14.0, accent)
            } else {
                Space::new().width(14).into()
            };
            let bar_color = if poll.quiz && a.chosen && !a.correct {
                p.danger
            } else {
                accent
            };
            col = col.push(
                column![
                    row![
                        text(format!("{pct}%"))
                            .size(m.font_s)
                            .font(FONT_SEMIBOLD)
                            .color(p.text_primary)
                            .width(theme::POLL_PERCENT_WIDTH),
                        container(emoji_text(a.text.clone(), m.font_m, p.text_primary))
                            .width(Length::Fill),
                        mark,
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    result_bar(pct, bar_color),
                ]
                .spacing(4),
            );
        }
    } else {
        let picked = app.poll_picks.get(key);
        for (i, a) in poll.answers.iter().enumerate() {
            let on = picked.is_some_and(|s| s.contains(&i));
            col = col.push(
                button(
                    row![
                        choice_mark(poll.multiple, on, accent),
                        emoji_text(a.text.clone(), m.font_m, p.text_primary),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([5, 4])
                .on_press_maybe(live.then_some(Message::Ui(Ui::PollPick(key.0, key.1, i))))
                .style(theme::menu_item(p, false)),
            );
        }
    }
    let footer: Element<'a, Message> = if poll.multiple && !poll.shows_results() {
        let any = app.poll_picks.get(key).is_some_and(|s| !s.is_empty());
        button(
            text(tr("Vote"))
                .size(m.font_m)
                .font(FONT_SEMIBOLD)
                .color(accent),
        )
        .padding([4, 12])
        .on_press_maybe((any && live).then_some(Message::Ui(Ui::PollSubmit(key.0, key.1))))
        .style(theme::link_button(p))
        .into()
    } else {
        text(votes_label(poll.total_voters.unwrap_or(0)))
            .size(m.font_s)
            .color(muted)
            .into()
    };
    col.push(container(footer).center_x(Length::Fill)).into()
}

pub fn votes_label(n: u32) -> String {
    match n {
        0 => tr("No votes yet").to_owned(),
        1 => tr("1 vote").to_owned(),
        n => trf(tr("{count} votes"), &[("count", &n)]),
    }
}

/// A round (single answer) or square (multiple answers) tick box.
fn choice_mark<'a>(square: bool, on: bool, color: Color) -> Element<'a, Message> {
    let side = theme::POLL_MARK;
    let radius = if square { 4.0 } else { side / 2.0 };
    container(if on {
        icon(Icon::Check, side - 6.0, Color::WHITE)
    } else {
        Space::new().into()
    })
    .width(side)
    .height(side)
    .center(side)
    .style(move |_| container::Style {
        background: on.then_some(color.into()),
        border: iced::Border {
            radius: radius.into(),
            width: 2.0,
            color,
        },
        ..container::Style::default()
    })
    .into()
}

/// The share of an answer as a bar (a sliver for 0 %).
fn result_bar<'a>(pct: u32, color: Color) -> Element<'a, Message> {
    let fill = container(Space::new().height(theme::POLL_BAR).width(Length::Fill))
        .style(theme::pill(color, theme::POLL_BAR / 2.0));
    let pct = pct.min(100) as u16;
    if pct == 0 {
        return container(Space::new().height(theme::POLL_BAR).width(theme::POLL_BAR))
            .style(theme::pill(color, theme::POLL_BAR / 2.0))
            .into();
    }
    row![fill.width(Length::FillPortion(pct))]
        .push((pct < 100).then(|| Space::new().width(Length::FillPortion(100 - pct))))
        .width(Length::Fill)
        .into()
}

/// The paperclip's menu, above the composer's left end.
pub fn attach_menu(app: &App) -> Option<Element<'_, Message>> {
    if !app.attach_menu {
        return None;
    }
    let (p, m) = (app.theme.palette, app.theme.metrics);
    let item = |i: Icon, label: &'static str, msg: Ui| {
        button(
            row![icon(i, 18.0, p.text_secondary), text(label).size(m.font_m)]
                .spacing(14)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([8, 12])
        .on_press(Message::Ui(msg))
        .style(theme::menu_item(p, false))
    };
    let mut items = column![
        item(Icon::Image, tr("Photo or video"), Ui::AttachMedia),
        item(Icon::File, tr("File"), Ui::Attach),
    ];
    if app.can_send_poll() {
        items = items.push(item(Icon::Poll, tr("Poll"), Ui::NewPoll));
    }
    let card = container(items)
        .width(theme::ATTACH_MENU_WIDTH)
        .padding(theme::MENU_PADDING)
        .style(theme::popup(p));
    // A transparent layer over the chat closes the menu on an outside click.
    Some(opaque(
        mouse_area(
            container(opaque(motion::popup(card, Origin::BOTTOM_LEFT, p)))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_bottom(Length::Fill)
                .padding(Padding {
                    left: 8.0,
                    bottom: 6.0,
                    ..Padding::ZERO
                }),
        )
        .on_press(Message::Ui(Ui::ToggleAttachMenu)),
    ))
}

/// The "New poll" dialog.
pub fn dialog(app: &App) -> Option<Element<'_, Message>> {
    let d = app.poll_draft.as_ref()?;
    let (p, m) = (app.theme.palette, app.theme.metrics);
    let section =
        |label: &'static str| text(label).size(m.font_s).font(FONT_SEMIBOLD).color(p.link);
    let mut answers = Column::new().spacing(6);
    for (i, a) in d.answers.iter().enumerate() {
        answers = answers.push(answer_row(app, d, i, a));
    }
    let filled = d.answers.iter().filter(|a| !a.trim().is_empty()).count();
    let left = MAX_ANSWERS.saturating_sub(filled);
    let hint = if d.quiz {
        tr("Tick the correct answer.").to_owned()
    } else if left == 0 {
        tr("You have added the maximum number of answers.").to_owned()
    } else {
        trf(tr("You can add {count} more answers."), &[("count", &left)])
    };
    let switch = |label: &'static str, on: bool, msg: fn(bool) -> Ui| {
        row![
            text(label)
                .size(m.font_m)
                .color(p.text_primary)
                .width(Length::Fill),
            toggler(on)
                .on_toggle(move |v| Message::Ui(msg(v)))
                .size(20)
                .style(theme::switch(p)),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
    };
    let mut settings = Column::new().spacing(10);
    if d.can_be_public {
        settings = settings.push(switch(
            tr("Anonymous voting"),
            d.anonymous,
            Ui::PollAnonymous,
        ));
    }
    if !d.quiz {
        settings = settings.push(switch(tr("Multiple answers"), d.multiple, Ui::PollMultiple));
    }
    settings = settings.push(switch(tr("Quiz mode"), d.quiz, Ui::PollQuiz));

    let ready = d.build();
    let body = column![
        text(tr("New poll"))
            .size(m.font_l)
            .font(FONT_SEMIBOLD)
            .color(p.text_primary),
        section(tr("Question")),
        text_input(tr("Ask a question"), &d.question)
            .id(POLL_QUESTION_ID)
            .on_input(|s| Message::Ui(Ui::PollQuestion(s)))
            .padding([8, 10])
            .size(m.font_m)
            .style(theme::input(p, p.bg_input, 8.0, true)),
        section(tr("Answers")),
        answers,
        text(hint).size(m.font_s).color(p.text_secondary),
        section(tr("Settings")),
        settings,
    ]
    .spacing(10);
    let buttons = row![
        Space::new().width(Length::Fill),
        button(text(tr("Cancel")).size(m.font_m))
            .padding([8, 16])
            .on_press(Message::Ui(Ui::PollCancel))
            .style(theme::menu_item(p, false)),
        button(text(tr("Create")).size(m.font_m).font(FONT_SEMIBOLD))
            .padding([8, 16])
            .on_press_maybe(ready.is_ok().then_some(Message::Ui(Ui::PollCreate)))
            .style(theme::primary_button(p)),
    ]
    .spacing(8);
    let card = container(
        column![
            scrollable(container(body).padding(Padding {
                right: 12.0,
                ..Padding::ZERO
            }))
            .height(Length::Shrink)
            .style(theme::scroll(p)),
            buttons,
        ]
        .spacing(14),
    )
    .padding(20)
    .width(theme::POLL_DIALOG_WIDTH)
    .max_height(theme::POLL_DIALOG_MAX_HEIGHT)
    .style(theme::popup(p));
    Some(modal(card, p.bg_elevated, Message::Ui(Ui::PollCancel)))
}

fn answer_row<'a>(app: &App, d: &PollDraft, i: usize, a: &str) -> Element<'a, Message> {
    let (p, m) = (app.theme.palette, app.theme.metrics);
    let trailing = i + 1 == d.answers.len() && a.is_empty();
    let mut r = row![].spacing(8).align_y(Alignment::Center);
    if d.quiz {
        let on = d.correct == Some(i);
        r = r.push(
            button(choice_mark(false, on, p.success))
                .padding(2)
                .on_press(Message::Ui(Ui::PollCorrect(i)))
                .style(theme::icon_button(p, true)),
        );
    }
    r = r.push(
        text_input(
            if trailing {
                tr("Add an answer")
            } else {
                tr("Answer")
            },
            a,
        )
        .on_input(move |s| Message::Ui(Ui::PollAnswer(i, s)))
        .padding([7, 10])
        .size(m.font_m)
        .style(theme::input(p, p.bg_input, 8.0, true)),
    );
    let removable = !trailing && d.answers.len() > crate::app::poll::MIN_ANSWERS;
    // A blank slot of the same size keeps the inputs aligned (an SVG drawn
    // in a transparent colour still shows up black under tiny-skia).
    let remove: Element<'a, Message> = if removable {
        button(icon(Icon::X, theme::POLL_REMOVE_ICON, p.text_secondary))
            .padding(theme::POLL_REMOVE_PADDING)
            .on_press(Message::Ui(Ui::PollRemoveAnswer(i)))
            .style(theme::icon_button(p, true))
            .into()
    } else {
        Space::new()
            .width(theme::POLL_REMOVE_ICON + 2.0 * theme::POLL_REMOVE_PADDING)
            .into()
    };
    r = r.push(remove);
    r.into()
}
