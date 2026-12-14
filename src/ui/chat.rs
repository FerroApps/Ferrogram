//! Right pane: header, history with bubbles, reply/edit bar, composer.

use iced::widget::{
    Column, Space, button, column, container, image, mouse_area, opaque, responsive, row,
    scrollable, stack, svg, text, text_input, tooltip,
};
use iced::{Alignment, Color, ContentFit, Element, Length, Padding};

use super::format;
use super::icons::{Icon, tail_handle};
use super::motion::{self, Origin};
use super::theme::{self, FONT_SEMIBOLD, NAME_COLORS};
use super::widgets::{
    EMOJI_FONT, avatar_photo, emoji_plain, emoji_selectable, emoji_text, emoji_title, icon,
};
use crate::app::state::ComposeMode;
use crate::app::{App, COMPOSER_ID, HISTORY_ID, Message, Ui};
use crate::i18n::{tr, trf};
use crate::model::{Chat, ChatKind, Media, Message as ChatMessage, SendState, avatar_color_index};

pub const QUICK_REACTIONS: [&str; 8] = ["👍", "❤️", "🔥", "😂", "😮", "😢", "🎉", "🙏"];
pub const EMOJI_PANEL: [&str; 32] = [
    "😀", "😂", "🥲", "😊", "😍", "😘", "😎", "🤔", "😴", "😭", "😡", "🥳", "👍", "👎", "👏", "🙏",
    "💪", "🤝", "❤️", "🔥", "✨", "🎉", "💯", "✅", "☕", "🍕", "🍺", "🏔️", "🚀", "💻", "📎", "👀",
];

pub fn view(app: &App) -> Element<'_, Message> {
    let p = app.theme.palette;
    let (Some(chat_id), Some(conv)) = (app.selected, &app.conversation) else {
        return container(
            container(
                text(tr("Select a chat to start messaging"))
                    .size(app.theme.metrics.font_s)
                    .color(Color::WHITE),
            )
            .padding([4, 12])
            .style(theme::pill(p.service_bg, 12.0)),
        )
        .center(Length::Fill)
        .style(theme::fill(p.bg_panel))
        .into();
    };
    let chat = app.chats.get(chat_id);

    let mut col = Column::new().width(Length::Fill).push(header(app, chat));

    // A chat that was just opened fades in over the chat background.
    let history = motion::fade(
        history(app, chat, conv.messages(), conv.loading_older),
        p.bg_panel,
        chat_id as u64,
    );
    let mut layers = stack![history].width(Length::Fill).height(Length::Fill);
    if !app.at_bottom || conv.detached {
        layers = layers.push(
            container(
                button(icon(Icon::ArrowDown, 22.0, p.text_secondary))
                    .padding(11)
                    .on_press(Message::Ui(Ui::ScrollToBottom))
                    .style(move |_, _| button::Style {
                        background: Some(p.bg_sidebar.into()),
                        border: iced::border::rounded(22.0),
                        ..button::Style::default()
                    }),
            )
            .align_right(Length::Fill)
            .align_bottom(Length::Fill)
            .padding(16),
        );
    }
    if let Some(s) = &app.chat_search
        && let Some(picker) = super::chatmenu::from_picker(app, s)
    {
        layers = layers.push(picker);
    }
    if app.emoji_open {
        layers = layers.push(emoji_panel(app));
    }
    if let Some(menu) = super::poll::attach_menu(app) {
        layers = layers.push(menu);
    }
    col = col.push(layers);
    if app.compose_mode != ComposeMode::Normal {
        col = col.push(compose_bar(app));
    }
    if !app.pending_files.is_empty() {
        col = col.push(pending_files_bar(app));
    }
    col = col.push(match super::chatmenu::select_bar(app) {
        Some(bar) => bar,
        None => composer(app),
    });

    container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::fill(p.bg_panel))
        .into()
}

fn header<'a>(app: &'a App, chat: Option<&'a Chat>) -> Element<'a, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let title = chat.map_or("", |c| c.title.as_str());
    let typing = chat.and_then(|c| app.typing_status(c.id));
    let (mut status, mut live) = match chat.map(|c| c.kind) {
        Some(ChatKind::Bot) => (tr("bot").to_owned(), false),
        Some(ChatKind::Group) => (tr("group").to_owned(), false),
        Some(ChatKind::Channel) => (tr("channel").to_owned(), false),
        Some(ChatKind::SavedMessages) => (String::new(), false),
        Some(_) => format::presence_text(
            chat.map_or(crate::model::Presence::Unknown, |c| c.presence),
            app.now,
            app.tz_offset,
        ),
        None => (String::new(), false),
    };
    if let Some(t) = typing {
        status = t;
        live = true;
    }
    let ib = |i: Icon, msg: Option<Message>| {
        button(icon(i, 21.0, p.text_secondary))
            .padding(8)
            .on_press_maybe(msg)
            .style(theme::icon_button(p, true))
    };
    if let Some(s) = &app.chat_search {
        return container(super::chatmenu::search_row(app, s))
            .padding([0, 14])
            .width(Length::Fill)
            .height(m.header_height)
            .align_y(Alignment::Center)
            .style(theme::fill(p.bg_sidebar))
            .into();
    }
    // Only private chats with a person can be called (no group calls yet,
    // and bots / Saved Messages cannot be called): elsewhere the button is
    // left out instead of sitting there disabled but looking clickable.
    let call = chat
        .filter(|c| c.kind == ChatKind::User && app.me.as_ref().is_none_or(|me| me.id != c.id))
        .map(|c| ib(Icon::Phone, Some(Message::Ui(Ui::CallStart(c.id)))));
    container(
        row![
            mouse_area(
                row![
                    avatar_photo(
                        chat.and_then(|c| app.avatar(c.id)),
                        chat.map_or(0, |c| c.id),
                        title,
                        chat.map(|c| c.kind),
                        m.avatar_header
                    ),
                    column![
                        emoji_title(title.to_string(), m.font_l - 0.5, p.text_primary),
                        text(status).size(m.font_s).color(if live {
                            p.link
                        } else {
                            p.text_secondary
                        }),
                    ]
                    .spacing(2),
                ]
                .spacing(10)
                .align_y(Alignment::Center)
            )
            .on_press(Message::Ui(Ui::ToggleInfo))
            .interaction(iced::mouse::Interaction::Pointer),
            Space::new().width(Length::Fill),
            ib(Icon::Search, Some(Message::Ui(Ui::ToggleChatSearch))),
        ]
        .push(call)
        .push(ib(Icon::More, Some(Message::Ui(Ui::ToggleHeaderMenu))))
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([0, 14])
    .width(Length::Fill)
    .height(m.header_height)
    .align_y(Alignment::Center)
    .style(theme::fill(p.bg_sidebar))
    .into()
}

/// Whether `next` continues the same visual group as `m` (same sender, same
/// day, within 5 minutes): no tail and no avatar on `m` then.
fn same_group(m: &ChatMessage, next: Option<&ChatMessage>, offset: i32) -> bool {
    next.is_some_and(|n| {
        !n.service
            && n.outgoing == m.outgoing
            && n.sender_id == m.sender_id
            && n.date - m.date < 300
            && format::day_key(n.date, offset) == format::day_key(m.date, offset)
    })
}

fn history<'a>(
    app: &'a App,
    chat: Option<&'a Chat>,
    msgs: &'a [ChatMessage],
    loading: bool,
) -> Element<'a, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let mut col = Column::new().spacing(2).padding(Padding {
        top: 10.0,
        right: 16.0,
        bottom: 10.0,
        left: 16.0,
    });
    if loading {
        col = col.push(
            container(pill(app, tr("Loading…").into()))
                .width(Length::Fill)
                .align_x(Alignment::Center),
        );
    }
    let is_group = chat.is_some_and(|c| c.kind == ChatKind::Group);
    let mut last_day = None;
    for (i, msg) in msgs.iter().enumerate() {
        let day = format::day_key(msg.date, app.tz_offset);
        if last_day != Some(day) {
            last_day = Some(day);
            col = col.push(
                container(pill(
                    app,
                    format::day_separator(msg.date, app.now, app.tz_offset),
                ))
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .padding([8, 0]),
            );
        }
        if msg.service {
            col = col.push(
                container(pill(app, crate::i18n::tr_text(&msg.text)))
                    .width(Length::Fill)
                    .align_x(Alignment::Center)
                    .padding([4, 0]),
            );
            continue;
        }
        let tail = !same_group(msg, msgs.get(i + 1), app.tz_offset);
        let first = i == 0 || !same_group(&msgs[i - 1], Some(msg), app.tz_offset);
        let row_el = message_row(app, chat, msg, tail, first && is_group);
        col = col.push(match &app.selection {
            Some(sel) => selectable(app, msg.id, sel.contains(msg.id), row_el),
            None => row_el,
        });
        if tail {
            col = col.push(Space::new().height(6));
        }
        if app.menu_for == Some(msg.id) {
            col = col.push(message_menu(app, msg));
        }
    }
    let _ = m;
    scrollable(col)
        .id(HISTORY_ID)
        .anchor_bottom()
        .on_scroll(|v| Message::Ui(Ui::HistoryScrolled(v)))
        .height(Length::Fill)
        .width(Length::Fill)
        .style(theme::scroll(p))
        .into()
}

/// A message row in "Select messages" mode: a check mark on the left, a
/// tint when ticked, and a transparent layer that takes the click (so
/// photos and links inside the bubble do not react).
fn selectable<'a>(
    app: &'a App,
    id: i32,
    checked: bool,
    el: Element<'a, Message>,
) -> Element<'a, Message> {
    let p = app.theme.palette;
    let mark: Element<'a, Message> = container(if checked {
        icon(Icon::Check, 14.0, Color::WHITE)
    } else {
        Space::new().into()
    })
    .width(22)
    .height(22)
    .center(22)
    .style(theme::pill(
        if checked { p.accent } else { p.bg_input },
        11.0,
    ))
    .into();
    let body = container(row![container(mark).padding([0, 8]), el].align_y(Alignment::Center))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: checked.then(|| {
                Color {
                    a: 0.18,
                    ..p.accent
                }
                .into()
            }),
            ..container::Style::default()
        });
    stack![
        body,
        mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(Message::Ui(Ui::ToggleSelect(id)))
    ]
    .width(Length::Fill)
    .into()
}

fn pill<'a>(app: &'a App, label: String) -> Element<'a, Message> {
    let t = &app.theme;
    container(
        text(label)
            .size(t.metrics.font_s)
            .font(FONT_SEMIBOLD)
            .color(Color::WHITE),
    )
    .padding([3, 10])
    .style(theme::pill(t.palette.service_bg, 12.0))
    .into()
}

fn sender_color(id: Option<i64>) -> Color {
    NAME_COLORS[avatar_color_index(id.unwrap_or(0))]
}

fn message_row<'a>(
    app: &'a App,
    chat: Option<&'a Chat>,
    msg: &'a ChatMessage,
    tail: bool,
    show_name: bool,
) -> Element<'a, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let out = msg.outgoing;
    let is_group = chat.is_some_and(|c| c.kind == ChatKind::Group) && !out;

    // Photos set the bubble's width (Telegram style): a caption wraps to
    // the photo instead of the bubble growing to its maximum width, and a
    // photo alone carries its time on a pill over its bottom-right corner.
    let photo_width = match &msg.media {
        Some(Media::Photo { width, height, .. }) => Some(theme::photo_box(*width, *height).0),
        _ => None,
    };
    let photo_only = photo_width.is_some() && msg.text.is_empty();
    let meta_on_photo = photo_only && msg.reactions.is_empty();

    let mut body = Column::new().spacing(4);
    if show_name
        && !out
        && let Some(name) = &msg.sender_name
    {
        let name = emoji_title(name.clone(), m.font_s, sender_color(msg.sender_id));
        // A photo-only bubble has a thin frame: give the name the room
        // the text bubbles have.
        body = body.push(if photo_only {
            container(name).padding(theme::PHOTO_NAME_PADDING).into()
        } else {
            name
        });
    }
    if let Some(reply_id) = msg.reply_to {
        body = body.push(reply_quote(app, chat, reply_id, out));
    }
    let time_col = if meta_on_photo {
        theme::PHOTO_META_TEXT
    } else if out {
        p.time_out
    } else {
        p.time_in
    };
    let check_col = if meta_on_photo {
        theme::PHOTO_META_TEXT
    } else {
        p.check_out
    };
    let mut meta = row![].spacing(3).align_y(Alignment::Center);
    if msg.edited {
        meta = meta.push(text(tr("edited")).size(m.font_xs).color(time_col));
    }
    meta = meta.push(
        text(format::clock(msg.date, app.tz_offset))
            .size(m.font_xs)
            .color(time_col),
    );
    if out {
        let read = msg.id > 0 && chat.is_some_and(|c| msg.id <= c.read_outbox_max_id);
        let el: Element<'a, Message> = match msg.state {
            SendState::Sending => icon(
                Icon::Check,
                14.0,
                Color {
                    a: 0.4,
                    ..check_col
                },
            ),
            SendState::Failed => text("!").size(m.font_s).color(p.danger).into(),
            SendState::Sent if read => icon(Icon::CheckCheck, 15.0, check_col),
            SendState::Sent => icon(Icon::Check, 15.0, check_col),
        };
        meta = meta.push(el);
    }

    let mut meta = Some(meta);
    if let Some(media) = &msg.media {
        let el = media_view(app, msg, media);
        let el = match meta.take_if(|_| meta_on_photo) {
            Some(mt) => stack![
                el,
                container(
                    container(mt)
                        .padding([2, 6])
                        .style(theme::pill(theme::PHOTO_META_BG, theme::PHOTO_META_RADIUS))
                )
                .padding(theme::PHOTO_META_INSET)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_right(Length::Fill)
                .align_bottom(Length::Fill)
            ]
            .into(),
            None => el,
        };
        body = body.push(el);
    }
    let short = !msg.text.contains('\n')
        && msg.text.chars().count() < 34
        && msg.reactions.is_empty()
        && !msg.text.is_empty();
    if !msg.text.is_empty() {
        let txt = emoji_selectable(
            msg.text.clone(),
            m.font_m,
            p.text_primary,
            theme::message_link(p, out),
            theme::bubble_selection(p, out),
            app.selection.is_none(),
        );
        if let (true, Some(mt)) = (short, meta.take_if(|_| short)) {
            body = body.push(row![txt, Space::new().width(10), mt].align_y(Alignment::End));
        } else {
            body = body.push(txt);
        }
    }
    if !short && !meta_on_photo {
        let mut bottom = row![].spacing(4).align_y(Alignment::Center);
        for r in &msg.reactions {
            bottom = bottom.push(
                button(
                    row![
                        text(r.emoji.clone()).size(m.font_s).font(EMOJI_FONT),
                        text(r.count.to_string())
                            .size(m.font_xs)
                            .font(FONT_SEMIBOLD),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([2, 8])
                .on_press(Message::Ui(Ui::React(msg.id, r.emoji.clone())))
                .style(theme::reaction_chip(p, out, r.chosen)),
            );
        }
        bottom = bottom.push(Space::new().width(Length::Fill));
        if let Some(mt) = meta.take() {
            bottom = bottom.push(mt);
        }
        body = body.push(bottom);
    }

    let pad = if photo_only {
        Padding::new(4.0)
    } else {
        Padding {
            top: 6.0,
            right: 10.0,
            bottom: 6.0,
            left: 11.0,
        }
    };
    let bubble = container(body)
        .padding(pad)
        .max_width(match photo_width {
            Some(w) => (w + pad.left + pad.right).min(m.bubble_max_width),
            None => m.bubble_max_width,
        })
        .style(theme::bubble(p, m, out, tail));
    // Messages still being sent (temporary negative ids) get no actions.
    let bubble = if msg.id > 0 {
        mouse_area(bubble)
            .on_right_press(Message::Ui(Ui::MessageMenu(Some(msg.id))))
            .on_double_click(Message::Ui(Ui::Reply(msg.id)))
    } else {
        mouse_area(bubble)
    };

    let tail_el: Element<'a, Message> = if tail {
        svg(tail_handle(out))
            .width(9)
            .height(17)
            .style(theme::tint(if out { p.bubble_out } else { p.bubble_in }))
            .into()
    } else {
        Space::new().width(9).into()
    };

    let highlighted = app.highlight == Some(msg.id);
    let mut r = row![].align_y(Alignment::End);
    if out {
        r = r
            .push(Space::new().width(Length::Fill))
            .push(bubble)
            .push(tail_el);
    } else {
        if is_group {
            let av: Element<'a, Message> = if tail {
                avatar_photo(
                    msg.sender_id.and_then(|id| app.avatar(id)),
                    msg.sender_id.unwrap_or(0),
                    msg.sender_name.as_deref().unwrap_or("?"),
                    None,
                    m.avatar_msg,
                )
            } else {
                Space::new().width(m.avatar_msg).into()
            };
            r = r.push(av).push(Space::new().width(6));
        }
        r = r
            .push(tail_el)
            .push(bubble)
            .push(Space::new().width(Length::Fill));
    }
    let el = container(r).width(Length::Fill);
    if highlighted {
        el.style(theme::fill(Color {
            a: 0.18,
            ..p.accent
        }))
        .into()
    } else {
        el.into()
    }
}

fn reply_quote<'a>(
    app: &'a App,
    chat: Option<&'a Chat>,
    reply_id: i32,
    out: bool,
) -> Element<'a, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let target = app.conversation.as_ref().and_then(|c| c.get(reply_id));
    let (name, color) = match target {
        Some(r) if r.outgoing => (
            app.me
                .as_ref()
                .map_or(tr("You").to_owned(), |u| u.name.clone()),
            if out { Color::WHITE } else { p.link },
        ),
        Some(r) => (
            r.sender_name
                .clone()
                .or_else(|| chat.map(|c| c.title.clone()))
                .unwrap_or_default(),
            if out {
                Color::WHITE
            } else {
                sender_color(r.sender_id)
            },
        ),
        None => (tr("Message").into(), p.link),
    };
    let preview = target.map_or_else(|| tr("Deleted message").to_owned(), |r| r.preview());
    let bar = if out { Color::WHITE } else { color };
    container(
        row![
            container(Space::new().width(3).height(34)).style(theme::pill(bar, 2.0)),
            column![
                emoji_title(name.to_string(), m.font_s, color),
                emoji_text(format::ellipsize(&preview, 40), m.font_s, p.text_primary),
            ]
            .spacing(1),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .padding(Padding {
        top: 2.0,
        right: 8.0,
        bottom: 2.0,
        left: 0.0,
    })
    .style(theme::pill(Color { a: 0.12, ..bar }, 4.0))
    .into()
}

fn media_view<'a>(app: &'a App, msg: &'a ChatMessage, media: &'a Media) -> Element<'a, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let out = msg.outgoing;
    match media {
        Media::Photo { width, height, .. } => {
            let (w, h) = theme::photo_box(*width, *height);
            let inner: Element<'a, Message> = match app.photos.peek(&(msg.chat_id, msg.id)) {
                Some(handle) => image(handle.clone())
                    .width(w)
                    .height(h)
                    .content_fit(ContentFit::Contain)
                    .border_radius(m.bubble_radius - 3.0)
                    .into(),
                None => container(icon(Icon::Image, 40.0, p.text_muted))
                    .width(w)
                    .height(h)
                    .center(Length::Fixed(w))
                    .style(theme::pill(p.bg_hover, m.bubble_radius - 3.0))
                    .into(),
            };
            // A photo still being sent has nothing to open yet.
            if msg.id > 0 {
                mouse_area(inner)
                    .on_press(Message::Ui(Ui::OpenMedia(msg.chat_id, msg.id)))
                    .into()
            } else {
                inner
            }
        }
        Media::File { name, size, .. } => {
            let circle = container(icon(Icon::File, 22.0, Color::WHITE))
                .width(46)
                .height(46)
                .center(46)
                .style(theme::pill(if out { p.time_out } else { p.accent }, 23.0));
            let circle = button(circle)
                .padding(0)
                .on_press_maybe(
                    (msg.id > 0).then_some(Message::Ui(Ui::OpenFile(msg.chat_id, msg.id))),
                )
                .style(theme::link_button(p));
            row![
                circle,
                column![
                    emoji_title(format::ellipsize(name, 32), m.font_m, p.text_primary),
                    text(format::file_size(*size)).size(m.font_s).color(if out {
                        p.time_out
                    } else {
                        p.text_secondary
                    }),
                ]
                .spacing(3),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .padding([2, 0])
            .into()
        }
        Media::Sticker { emoji } => text(emoji.clone()).size(72).font(EMOJI_FONT).into(),
        Media::Poll(poll) => super::poll::bubble(app, msg, poll),
        Media::Other { label } => text(crate::i18n::tr_text(label))
            .size(m.font_m)
            .color(if out { p.time_out } else { p.link })
            .into(),
    }
}

fn message_menu<'a>(app: &'a App, msg: &'a ChatMessage) -> Element<'a, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    // Fixed square slots, so the strip's width is known up front and the
    // card is sized to hold all of them (`theme::message_menu_width`).
    let mut reactions = row![].spacing(theme::REACTION_SPACING);
    for e in QUICK_REACTIONS {
        reactions = reactions.push(
            button(
                container(emoji_plain(
                    e.to_owned(),
                    theme::REACTION_EMOJI,
                    p.text_primary,
                ))
                .center(Length::Fill),
            )
            .width(theme::REACTION_SLOT)
            .height(theme::REACTION_SLOT)
            .padding(0)
            .on_press(Message::Ui(Ui::React(msg.id, e.to_owned())))
            .style(theme::icon_button(p, true)),
        );
    }
    // If the chat pane is ever narrower than the card, the strip scrolls
    // sideways inside it instead of spilling over the border.
    let strip = scrollable(reactions)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(0),
        ))
        .width(Length::Fill);
    let divider = container(Space::new().width(Length::Fill).height(theme::POPUP_BORDER))
        .width(Length::Fill)
        .style(theme::popup_divider(p));
    let item = |i: Icon, label: &'static str, msg: Message, danger: bool| {
        button(
            row![
                icon(i, 17.0, if danger { p.danger } else { p.text_secondary }),
                text(label).size(m.font_m),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([8, 12])
        .on_press(msg)
        .style(theme::menu_item(p, danger))
    };
    let mut items = column![
        strip,
        container(divider).padding([theme::MENU_PADDING, 0.0]),
        item(
            Icon::Reply,
            tr("Reply"),
            Message::Ui(Ui::Reply(msg.id)),
            false
        ),
    ]
    .spacing(0);
    if msg.outgoing && msg.media.is_none() {
        items = items.push(item(
            Icon::Pencil,
            tr("Edit"),
            Message::Ui(Ui::Edit(msg.id)),
            false,
        ));
    }
    if !msg.text.is_empty() {
        items = items.push(item(
            Icon::Copy,
            tr("Copy Text"),
            Message::Ui(Ui::Copy(msg.id)),
            false,
        ));
    }
    if matches!(msg.media, Some(Media::Photo { .. })) {
        items = items.push(item(
            Icon::Copy,
            tr("Copy Image"),
            Message::Ui(Ui::CopyImage(msg.chat_id, msg.id)),
            false,
        ));
    }
    if matches!(msg.media, Some(Media::File { .. } | Media::Photo { .. })) {
        items = items.push(item(
            Icon::Download,
            tr("Save As…"),
            Message::Ui(Ui::SaveMedia(msg.chat_id, msg.id)),
            false,
        ));
    }
    if let Some(Media::Poll(poll)) = &msg.media
        && poll.voted()
        && !poll.closed
        && msg.id > 0
    {
        items = items.push(item(
            Icon::X,
            tr("Retract Vote"),
            Message::Ui(Ui::PollRetract(msg.chat_id, msg.id)),
            false,
        ));
    }
    items = items.push(item(
        Icon::Trash,
        tr("Delete"),
        Message::Ui(Ui::Delete(msg.id)),
        true,
    ));
    let card = container(items)
        .width(theme::message_menu_width(QUICK_REACTIONS.len()))
        .padding(theme::MENU_PADDING)
        .style(theme::popup(p));
    let origin = if msg.outgoing {
        Origin::TOP_RIGHT
    } else {
        Origin::TOP_LEFT
    };
    let card = motion::popup(card, origin, p);
    let r = if msg.outgoing {
        row![
            Space::new().width(Length::Fill),
            card,
            Space::new().width(9)
        ]
    } else {
        row![
            Space::new().width(9),
            card,
            Space::new().width(Length::Fill)
        ]
    };
    container(r).padding([4, 0]).into()
}

fn emoji_panel(app: &App) -> Element<'_, Message> {
    let p = app.theme.palette;
    let mut grid = Column::new().spacing(2);
    for chunk in EMOJI_PANEL.chunks(8) {
        let mut r = row![].spacing(2);
        for e in chunk {
            r = r.push(
                button(text(*e).size(22).font(EMOJI_FONT))
                    .padding([4, 6])
                    .on_press(Message::Ui(Ui::InsertEmoji(e)))
                    .style(theme::icon_button(p, false)),
            );
        }
        grid = grid.push(r);
    }
    container(opaque(motion::popup(
        container(grid).padding(8).style(theme::popup(p)),
        Origin::BOTTOM_RIGHT,
        p,
    )))
    .align_right(Length::Fill)
    .align_bottom(Length::Fill)
    .padding(10)
    .into()
}

fn compose_bar(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let conv = app.conversation.as_ref();
    let (ic, title, preview) = match app.compose_mode {
        ComposeMode::Reply(id) => {
            let target = conv.and_then(|c| c.get(id));
            let who = match target {
                Some(r) if r.outgoing => tr("yourself").to_owned(),
                Some(r) => r
                    .sender_name
                    .clone()
                    .or_else(|| {
                        app.selected
                            .and_then(|c| app.chats.get(c))
                            .map(|c| c.title.clone())
                    })
                    .unwrap_or_default(),
                None => String::new(),
            };
            (
                Icon::Reply,
                trf(tr("Reply to {who}"), &[("who", &who)]),
                target.map(|r| r.preview()).unwrap_or_default(),
            )
        }
        ComposeMode::Edit(id) => (
            Icon::Pencil,
            tr("Edit message").to_owned(),
            conv.and_then(|c| c.get(id))
                .map(|r| r.preview())
                .unwrap_or_default(),
        ),
        ComposeMode::Normal => (Icon::Reply, String::new(), String::new()),
    };
    container(
        row![
            icon(ic, 22.0, p.link),
            container(Space::new().width(2).height(34)).style(theme::pill(p.link, 1.0)),
            column![
                emoji_title(title.to_string(), m.font_s, p.link),
                emoji_text(format::ellipsize(&preview, 70), m.font_s, p.text_primary),
            ]
            .spacing(1)
            .width(Length::Fill),
            button(icon(Icon::X, 20.0, p.text_secondary))
                .padding(6)
                .on_press(Message::Ui(Ui::CancelCompose))
                .style(theme::icon_button(p, true)),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([6, 16])
    .width(Length::Fill)
    .style(theme::fill(p.bg_sidebar))
    .into()
}

/// Icon and "Send as …" label of one pending file.
fn pending_kind(kind: crate::net::UploadKind) -> (&'static str, Icon) {
    use crate::net::UploadKind as K;
    match kind {
        K::Photo { .. } => (tr("Send as photo"), Icon::Image),
        K::Video(_) => (tr("Send as video"), Icon::Film),
        K::Animation => (tr("Send as GIF"), Icon::ImagePlay),
        K::Audio(_) => (tr("Send as audio"), Icon::Music),
        K::Document => (tr("Send as file"), Icon::File),
    }
}

/// The files waiting for "Send": one row for a single file, else a
/// scrollable list (each with its own remove button) under a summary row.
fn pending_files_bar(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let files = &app.pending_files;
    // Media can go as plain files instead, and back (one switch for all).
    let any_media = files.iter().any(|f| f.kind.is_media());
    let switch: Option<Element<'_, Message>> =
        files.iter().any(|f| f.detected.is_media()).then(|| {
            let label = if any_media {
                tr("Send as file instead")
            } else {
                tr("Send as media")
            };
            button(text(label).size(m.font_s).color(p.link))
                .padding([6, 8])
                .on_press(Message::Ui(Ui::TogglePendingAsFile))
                .style(theme::link_button(p))
                .into()
        });
    let file_info = |f: &'_ crate::app::PendingFile| {
        let (kind, glyph) = pending_kind(f.kind);
        row![
            icon(glyph, 22.0, p.link),
            column![
                text(trf(
                    tr("{kind} · {size}"),
                    &[("kind", &kind), ("size", &format::file_size(f.size))],
                ))
                .size(m.font_s)
                .font(FONT_SEMIBOLD)
                .color(p.link),
                emoji_plain(format::ellipsize(&f.name, 70), m.font_s, p.text_primary),
            ]
            .spacing(1)
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
    };
    let actions = |head: Element<'static, Message>| {
        row![head]
            .push(switch)
            .push(
                button(text(tr("Send")).size(m.font_s).font(FONT_SEMIBOLD))
                    .padding([6, 14])
                    .on_press(Message::Ui(Ui::SendPendingFile))
                    .style(theme::primary_button(p)),
            )
            .push(
                button(icon(Icon::X, 20.0, p.text_secondary))
                    .padding(6)
                    .on_press(Message::Ui(Ui::CancelPendingFile))
                    .style(theme::icon_button(p, true)),
            )
            .spacing(12)
            .align_y(Alignment::Center)
    };
    let content: Element<'_, Message> = match files.as_slice() {
        [f] => actions(file_info(f).width(Length::Fill).into()).into(),
        _ => {
            let total: u64 = files.iter().map(|f| f.size).sum();
            let summary = text(trf(
                tr("{count} files · {size}"),
                &[("count", &files.len()), ("size", &format::file_size(total))],
            ))
            .size(m.font_s)
            .font(FONT_SEMIBOLD)
            .color(p.text_primary)
            .width(Length::Fill);
            let list = Column::with_children(files.iter().enumerate().map(|(i, f)| {
                file_info(f)
                    .push(
                        button(icon(Icon::X, 16.0, p.text_secondary))
                            .padding(4)
                            .on_press(Message::Ui(Ui::RemovePendingFile(i)))
                            .style(theme::icon_button(p, true)),
                    )
                    .into()
            }))
            .spacing(6);
            column![
                actions(summary.into()),
                container(
                    scrollable(list)
                        .height(Length::Shrink)
                        .style(theme::scroll(p)),
                )
                .max_height(theme::PENDING_FILES_MAX_HEIGHT),
            ]
            .spacing(6)
            .into()
        }
    };
    container(content)
        .padding([6, 16])
        .width(Length::Fill)
        .style(theme::fill(p.bg_sidebar))
        .into()
}

fn composer(app: &App) -> Element<'_, Message> {
    let t = &app.theme;
    let (p, m) = (t.palette, t.metrics);
    let has_text = !app.composer.trim().is_empty();
    let ib = |i: Icon, color: Color, msg: Message| {
        button(icon(i, 24.0, color))
            .padding(10)
            .on_press(msg)
            .style(theme::icon_button(p, true))
    };
    container(
        row![
            ib(
                Icon::Paperclip,
                p.text_muted,
                Message::Ui(Ui::ToggleAttachMenu)
            ),
            text_input(tr("Write a message…"), &app.composer)
                .id(COMPOSER_ID)
                .on_input(|s| Message::Ui(Ui::ComposerChanged(s)))
                .on_paste(|s| Message::Ui(Ui::TextPasted(s)))
                .on_submit(Message::Ui(Ui::Send))
                .padding([10, 2])
                .size(m.font_m)
                .style(theme::input(p, p.bg_sidebar, 0.0, false)),
            ib(
                Icon::Smile,
                if app.emoji_open { p.link } else { p.text_muted },
                Message::Ui(Ui::ToggleEmoji)
            ),
            ib(
                Icon::Send,
                if has_text { p.link } else { p.text_muted },
                Message::Ui(Ui::Send)
            ),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding([2, 6])
    .width(Length::Fill)
    .height(m.composer_height)
    .align_y(Alignment::Center)
    .style(theme::fill(p.bg_sidebar))
    .into()
}

/// Full-window photo viewer overlay.
pub fn media_viewer(app: &App) -> Option<Element<'_, Message>> {
    let key = app.viewer?;
    let p = app.theme.palette;
    let content: Element<'_, Message> = match app.photos.peek(&key) {
        Some(h) => image(h.clone())
            .content_fit(ContentFit::Contain)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None => icon(Icon::Image, 64.0, p.text_muted),
    };
    let (chat, id) = key;
    let tool = |i: Icon, label: &'static str, msg: Message| {
        tooltip(
            button(icon(i, 24.0, Color::WHITE))
                .padding(10)
                .on_press(msg)
                .style(theme::icon_button(p, true)),
            container(text(label).size(app.theme.metrics.font_s))
                .padding([4, 8])
                .style(theme::popup(p)),
            tooltip::Position::Bottom,
        )
    };
    let tools = row![
        tool(
            Icon::Copy,
            tr("Copy Image"),
            Message::Ui(Ui::CopyImage(chat, id))
        ),
        tool(
            Icon::Download,
            tr("Save As…"),
            Message::Ui(Ui::SaveMedia(chat, id))
        ),
        tool(Icon::X, tr("Close"), Message::Ui(Ui::CloseMedia)),
    ]
    .spacing(4);
    // The toolbar and the photo take clicks of their own (a click on the
    // photo must not close the viewer, a right-click opens the menu).
    let photo = mouse_area(content)
        .on_press(Message::Ui(Ui::ViewerMenu(false)))
        .on_right_press(Message::Ui(Ui::ViewerMenu(true)));
    let base = mouse_area(motion::scrim(
        container(column![
            container(opaque(tools))
                .align_right(Length::Fill)
                .padding(10),
            // The photo grows in while the backdrop fades in.
            container(motion::pop(photo, Origin::CENTER, Color::TRANSPARENT, 0.0))
                .padding([10, 80])
                .center(Length::Fill),
        ])
        .width(Length::Fill)
        .height(Length::Fill),
        theme::VIEWER_SCRIM,
    ))
    .on_press(Message::Ui(Ui::CloseMedia))
    .on_right_press(Message::Ui(Ui::ViewerMenu(true)))
    .on_move(|at| Message::Ui(Ui::ViewerCursor(at)));
    let Some(at) = app.viewer_menu else {
        return Some(base.into());
    };
    Some(
        stack![
            base,
            responsive(move |size| {
                // Open at the click, kept inside the viewer.
                let (w, h) = (theme::VIEWER_MENU_WIDTH, theme::VIEWER_MENU_HEIGHT);
                let x = at.x.min(size.width - w - 4.0).max(0.0);
                let y = at.y.min(size.height - h - 4.0).max(0.0);
                container(opaque(motion::popup(
                    viewer_menu(app, chat, id),
                    Origin::TOP_LEFT,
                    app.theme.palette,
                )))
                .padding(Padding {
                    top: y,
                    left: x,
                    right: 0.0,
                    bottom: 0.0,
                })
                .into()
            })
        ]
        .into(),
    )
}

/// The viewer's right-click menu: copy or save the photo.
fn viewer_menu<'a>(app: &App, chat: i64, id: i32) -> Element<'a, Message> {
    let (p, m) = (app.theme.palette, app.theme.metrics);
    let item = |i: Icon, label: &'static str, msg: Message| {
        button(
            row![icon(i, 17.0, p.text_secondary), text(label).size(m.font_m)]
                .spacing(14)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([8, 12])
        .on_press(msg)
        .style(theme::menu_item(p, false))
    };
    container(column![
        item(
            Icon::Copy,
            tr("Copy Image"),
            Message::Ui(Ui::CopyImage(chat, id))
        ),
        item(
            Icon::Download,
            tr("Save As…"),
            Message::Ui(Ui::SaveMedia(chat, id))
        ),
    ])
    .width(theme::VIEWER_MENU_WIDTH)
    .padding(theme::MENU_PADDING)
    .style(theme::popup(p))
    .into()
}
