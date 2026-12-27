//! The attach menu and polls: the "New poll" dialog, sending it, voting and
//! fresh results. Pure state is in `poll.rs`.

use iced::Task;
use iced::widget::{Id, operation};

use super::poll::{self, PollDraft};
use super::{App, Done, HISTORY_ID, Message, Ui};
use crate::i18n::tr;
use crate::model::{ChatId, ChatKind, Media, Message as ChatMessage, MessageId, PollResults};

/// Picture and video extensions offered by "Photo or video".
const MEDIA_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "mp4", "mov", "m4v", "mkv", "webm",
];

/// The poll id given to a poll still being sent (no results arrive for it).
const PENDING_POLL: i64 = 0;

impl App {
    /// Polls can be sent to groups and channels (the official apps do not
    /// offer them in private chats).
    pub fn can_send_poll(&self) -> bool {
        self.selected
            .and_then(|id| self.chats.get(id))
            .is_some_and(|c| matches!(c.kind, ChatKind::Group | ChatKind::Channel))
    }

    pub(super) fn poll_ui(&mut self, ui: Ui) -> Task<Message> {
        match ui {
            Ui::ToggleAttachMenu => {
                self.attach_menu = !self.attach_menu;
                Task::none()
            }
            Ui::AttachMedia => {
                self.attach_menu = false;
                Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title(tr("Send photo or video"))
                            .add_filter(tr("Photos and videos"), MEDIA_EXTENSIONS)
                            .pick_files()
                            .await
                            .unwrap_or_default()
                            .iter()
                            .map(|f| f.path().to_path_buf())
                            .collect()
                    },
                    |p| Message::Ui(Ui::FilesPicked(p)),
                )
            }
            Ui::NewPoll => {
                self.attach_menu = false;
                let Some(chat) = self.selected.and_then(|id| self.chats.get(id)) else {
                    return Task::none();
                };
                if !self.can_send_poll() {
                    return Task::none();
                }
                // Broadcast channels only take anonymous polls.
                self.poll_draft = Some(PollDraft::new(chat.id, chat.kind != ChatKind::Channel));
                iced::widget::operation::focus(Id::new(super::POLL_QUESTION_ID))
            }
            Ui::PollQuestion(s) => {
                if let Some(d) = &mut self.poll_draft {
                    d.set_question(&s);
                }
                Task::none()
            }
            Ui::PollAnswer(i, s) => {
                if let Some(d) = &mut self.poll_draft {
                    d.set_answer(i, &s);
                }
                Task::none()
            }
            Ui::PollRemoveAnswer(i) => {
                if let Some(d) = &mut self.poll_draft {
                    d.remove_answer(i);
                }
                Task::none()
            }
            Ui::PollAnonymous(on) => {
                if let Some(d) = &mut self.poll_draft {
                    d.anonymous = on || !d.can_be_public;
                }
                Task::none()
            }
            Ui::PollMultiple(on) => {
                if let Some(d) = &mut self.poll_draft {
                    d.set_multiple(on);
                }
                Task::none()
            }
            Ui::PollQuiz(on) => {
                if let Some(d) = &mut self.poll_draft {
                    d.set_quiz(on);
                }
                Task::none()
            }
            Ui::PollCorrect(i) => {
                if let Some(d) = &mut self.poll_draft {
                    d.set_correct(i);
                }
                Task::none()
            }
            Ui::PollCancel => {
                self.poll_draft = None;
                Task::none()
            }
            Ui::PollCreate => self.send_poll(),
            Ui::PollPick(chat, id, i) => {
                let Some(poll) = self.poll_of(chat, id) else {
                    return Task::none();
                };
                if poll.shows_results() {
                    return Task::none();
                }
                if poll.multiple {
                    self.poll_picks.toggle((chat, id), i);
                    Task::none()
                } else {
                    let options = poll::options_of(poll, [i]);
                    self.vote(chat, id, options)
                }
            }
            Ui::PollSubmit(chat, id) => {
                let picked = self.poll_picks.take((chat, id));
                let Some(poll) = self.poll_of(chat, id) else {
                    return Task::none();
                };
                if picked.is_empty() {
                    return Task::none();
                }
                let options = poll::options_of(poll, picked);
                self.vote(chat, id, options)
            }
            Ui::PollRetract(chat, id) => {
                self.menu_for = None;
                self.vote(chat, id, Vec::new())
            }
            _ => Task::none(),
        }
    }

    fn poll_of(&self, chat: ChatId, id: MessageId) -> Option<&crate::model::Poll> {
        let conv = self.conversation.as_ref().filter(|c| c.chat_id == chat)?;
        match &conv.get(id)?.media {
            Some(Media::Poll(p)) if id > 0 => Some(p),
            _ => None,
        }
    }

    /// Optimistic: our choice shows at once; a failure puts the old poll back.
    fn vote(&mut self, chat: ChatId, id: MessageId, options: Vec<Vec<u8>>) -> Task<Message> {
        let Some(conv) = self.conversation.as_mut().filter(|c| c.chat_id == chat) else {
            return Task::none();
        };
        let Some(msg) = conv.get_mut(id) else {
            return Task::none();
        };
        let old = msg.clone();
        let Some(Media::Poll(p)) = &mut msg.media else {
            return Task::none();
        };
        if p.closed {
            return Task::none();
        }
        poll::vote_locally(p, &options);
        let Some(api) = self.api.clone() else {
            return Task::none();
        };
        Task::perform(
            async move { api.vote(chat, id, options).await },
            move |r| match r {
                Ok(results) => Message::Done(Done::Voted { chat, id, results }),
                Err(error) => Message::Done(Done::Rollback { old, error }),
            },
        )
    }

    pub(super) fn on_voted(
        &mut self,
        chat: ChatId,
        id: MessageId,
        results: Option<PollResults>,
    ) -> Task<Message> {
        let Some(conv) = self.conversation.as_mut().filter(|c| c.chat_id == chat) else {
            return Task::none();
        };
        let Some(msg) = conv.get_mut(id) else {
            return Task::none();
        };
        if let (Some(r), Some(Media::Poll(p))) = (results, &mut msg.media) {
            p.apply(None, &r);
        }
        let m = msg.clone();
        self.store_bg(move |s| s.upsert_messages(&[m]))
    }

    /// `updateMessagePoll`: patch the open chat's copies and cache them.
    pub(super) fn on_poll_update(
        &mut self,
        poll_id: i64,
        poll: Option<&crate::model::Poll>,
        results: &PollResults,
    ) -> Task<Message> {
        if poll_id == PENDING_POLL {
            return Task::none();
        }
        let Some(conv) = self.conversation.as_mut() else {
            return Task::none();
        };
        let changed = poll::apply_update(conv.messages_mut(), poll_id, poll, results);
        let msgs: Vec<ChatMessage> = changed
            .iter()
            .filter_map(|id| conv.get(*id).cloned())
            .collect();
        if msgs.is_empty() {
            return Task::none();
        }
        self.store_bg(move |s| s.upsert_messages(&msgs))
    }

    fn send_poll(&mut self) -> Task<Message> {
        let Some(draft) = &self.poll_draft else {
            return Task::none();
        };
        let new = match draft.build() {
            Ok(p) => p,
            Err(e) => return self.toast(e.message().into()),
        };
        let chat = draft.chat;
        self.poll_draft = None;
        let mut pending = ChatMessage::text(chat, 0, true, self.now_ts(), "");
        pending.media = Some(Media::Poll(Box::new(poll::pending_poll(&new))));
        let temp = match self.conversation.as_mut().filter(|c| c.chat_id == chat) {
            Some(conv) => conv.push_pending(pending),
            None => return Task::none(),
        };
        let Some(api) = self.api.clone() else {
            return Task::done(Message::Done(Done::Sent {
                chat,
                temp,
                result: Err(crate::error::Error::Net("not connected".into())),
            }));
        };
        Task::batch([
            Task::perform(
                async move { api.send_poll(chat, new).await },
                move |result| Message::Done(Done::Sent { chat, temp, result }),
            ),
            operation::snap_to(Id::new(HISTORY_ID), operation::RelativeOffset::START),
        ])
    }
}
