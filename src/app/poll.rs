//! Polls: the "New poll" dialog (a pure draft with Telegram's limits) and
//! the choices picked on a multiple-answer poll before "Vote". Talking to
//! Telegram is in `app/mod.rs` (`send_poll`, `vote`).

use std::collections::{BTreeSet, HashMap};

use crate::model::{ChatId, MessageId, Poll, PollAnswer, PollResults};
use crate::net::NewPoll;

/// Telegram's limits (`poll_answers_max`, question / answer length).
pub const MAX_ANSWERS: usize = 10;
pub const MIN_ANSWERS: usize = 2;
pub const MAX_QUESTION: usize = 255;
pub const MAX_ANSWER: usize = 100;

/// The "New poll" dialog.
#[derive(Clone, PartialEq)]
pub struct PollDraft {
    pub chat: ChatId,
    pub question: String,
    /// Always ends with one empty row to type the next answer into (until
    /// the limit), like the official dialog.
    pub answers: Vec<String>,
    /// Channels only allow anonymous polls.
    pub can_be_public: bool,
    pub anonymous: bool,
    pub multiple: bool,
    pub quiz: bool,
    /// Quiz: index (into `answers`) of the right one.
    pub correct: Option<usize>,
}

impl std::fmt::Debug for PollDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PollDraft")
            .field("chat", &self.chat)
            .field("answers", &self.answers.len())
            .field("quiz", &self.quiz)
            .finish_non_exhaustive()
    }
}

/// Why "Create" is not available yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftError {
    NoQuestion,
    TooFewAnswers,
    NoCorrectAnswer,
}

impl DraftError {
    pub fn message(self) -> &'static str {
        match self {
            Self::NoQuestion => crate::i18n::tr("Type a question."),
            Self::TooFewAnswers => crate::i18n::tr("Add at least two answers."),
            Self::NoCorrectAnswer => crate::i18n::tr("Choose the correct answer."),
        }
    }
}

impl PollDraft {
    pub fn new(chat: ChatId, can_be_public: bool) -> Self {
        Self {
            chat,
            question: String::new(),
            answers: vec![String::new(), String::new()],
            can_be_public,
            anonymous: true,
            multiple: false,
            quiz: false,
            correct: None,
        }
    }

    pub fn set_question(&mut self, text: &str) {
        self.question = text.chars().take(MAX_QUESTION).collect();
    }

    /// Type into answer `i`; a trailing empty row appears while there is
    /// room for another answer.
    pub fn set_answer(&mut self, i: usize, text: &str) {
        let Some(a) = self.answers.get_mut(i) else {
            return;
        };
        *a = text.chars().take(MAX_ANSWER).collect();
        if self.answers.len() < MAX_ANSWERS && self.answers.last().is_some_and(|a| !a.is_empty()) {
            self.answers.push(String::new());
        }
    }

    pub fn remove_answer(&mut self, i: usize) {
        if i >= self.answers.len() || self.answers.len() <= MIN_ANSWERS {
            return;
        }
        self.answers.remove(i);
        self.correct = match self.correct {
            Some(c) if c == i => None,
            Some(c) if c > i => Some(c - 1),
            c => c,
        };
        if self.answers.last().is_some_and(|a| !a.is_empty()) && self.answers.len() < MAX_ANSWERS {
            self.answers.push(String::new());
        }
    }

    pub fn set_quiz(&mut self, on: bool) {
        self.quiz = on;
        if on {
            // A quiz has exactly one right answer.
            self.multiple = false;
        } else {
            self.correct = None;
        }
    }

    pub fn set_multiple(&mut self, on: bool) {
        self.multiple = on && !self.quiz;
    }

    pub fn set_correct(&mut self, i: usize) {
        if self.quiz && self.answers.get(i).is_some_and(|a| !a.trim().is_empty()) {
            self.correct = Some(i);
        }
    }

    /// The poll to send, or why it cannot be sent yet.
    pub fn build(&self) -> Result<NewPoll, DraftError> {
        let question = self.question.trim();
        if question.is_empty() {
            return Err(DraftError::NoQuestion);
        }
        let filled: Vec<(usize, String)> = self
            .answers
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.trim().is_empty())
            .map(|(i, a)| (i, a.trim().to_owned()))
            .collect();
        if filled.len() < MIN_ANSWERS {
            return Err(DraftError::TooFewAnswers);
        }
        let correct = if self.quiz {
            let c = self.correct.ok_or(DraftError::NoCorrectAnswer)?;
            Some(
                filled
                    .iter()
                    .position(|(i, _)| *i == c)
                    .ok_or(DraftError::NoCorrectAnswer)?,
            )
        } else {
            None
        };
        Ok(NewPoll {
            question: question.to_owned(),
            answers: filled.into_iter().map(|(_, a)| a).collect(),
            public_voters: self.can_be_public && !self.anonymous,
            multiple: self.multiple && !self.quiz,
            correct,
        })
    }
}

/// How the poll looks in the chat right after "Create", before Telegram
/// answers (the same option ids we send).
pub fn pending_poll(p: &NewPoll) -> Poll {
    Poll {
        id: 0,
        question: p.question.clone(),
        answers: p
            .answers
            .iter()
            .enumerate()
            .map(|(i, a)| PollAnswer {
                text: a.clone(),
                option: crate::net::types::poll_option(i),
                voters: Some(0),
                chosen: false,
                correct: false,
            })
            .collect(),
        closed: false,
        quiz: p.correct.is_some(),
        multiple: p.multiple,
        public_voters: p.public_voters,
        total_voters: Some(0),
    }
}

/// Answers ticked on multiple-answer polls, before "Vote".
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Picks(HashMap<(ChatId, MessageId), BTreeSet<usize>>);

impl Picks {
    pub fn toggle(&mut self, key: (ChatId, MessageId), i: usize) {
        let set = self.0.entry(key).or_default();
        if !set.remove(&i) {
            set.insert(i);
        }
        if set.is_empty() {
            self.0.remove(&key);
        }
    }

    pub fn get(&self, key: (ChatId, MessageId)) -> Option<&BTreeSet<usize>> {
        self.0.get(&key)
    }

    pub fn take(&mut self, key: (ChatId, MessageId)) -> BTreeSet<usize> {
        self.0.remove(&key).unwrap_or_default()
    }
}

/// The options to send for these answer indexes.
pub fn options_of(poll: &Poll, picked: impl IntoIterator<Item = usize>) -> Vec<Vec<u8>> {
    picked
        .into_iter()
        .filter_map(|i| poll.answers.get(i).map(|a| a.option.clone()))
        .collect()
}

/// Mark our vote locally while it travels (results arrive with the answer).
pub fn vote_locally(poll: &mut Poll, options: &[Vec<u8>]) {
    let had = poll.voted();
    for a in &mut poll.answers {
        let now = options.contains(&a.option);
        if now != a.chosen {
            let v = a.voters.unwrap_or(0);
            a.voters = Some(if now { v + 1 } else { v.saturating_sub(1) });
        }
        a.chosen = now;
    }
    let total = poll.total_voters.unwrap_or(0);
    poll.total_voters = Some(match (had, options.is_empty()) {
        (false, false) => total + 1,
        (true, true) => total.saturating_sub(1),
        _ => total,
    });
}

/// Apply fresh results to every copy of poll `poll_id` in `messages`;
/// returns the ids of the messages that changed.
pub fn apply_update(
    messages: &mut [crate::model::Message],
    poll_id: i64,
    poll: Option<&Poll>,
    results: &PollResults,
) -> Vec<MessageId> {
    let mut changed = Vec::new();
    for m in messages {
        if let Some(crate::model::Media::Poll(p)) = &mut m.media
            && p.id == poll_id
        {
            let before = p.as_ref().clone();
            p.apply(poll.cloned(), results);
            if **p != before {
                changed.push(m.id);
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> PollDraft {
        let mut d = PollDraft::new(-5, true);
        d.set_question("  Lunch?  ");
        d.set_answer(0, "Pizza");
        d.set_answer(1, "Sushi");
        d
    }

    #[test]
    fn a_new_row_appears_while_typing_up_to_the_limit() {
        let mut d = draft();
        assert_eq!(d.answers, ["Pizza", "Sushi", ""]);
        for i in 2..20 {
            d.set_answer(i, &format!("a{i}"));
        }
        assert_eq!(d.answers.len(), MAX_ANSWERS);
        assert!(d.answers.iter().all(|a| !a.is_empty()));
    }

    #[test]
    fn build_trims_skips_empty_rows_and_limits_lengths() {
        let mut d = draft();
        d.set_answer(2, "   ");
        let p = d.build().unwrap();
        assert_eq!(p.question, "Lunch?");
        assert_eq!(p.answers, ["Pizza", "Sushi"]);
        assert!(!p.public_voters && !p.multiple && p.correct.is_none());

        d.set_question(&"q".repeat(400));
        assert_eq!(d.question.chars().count(), MAX_QUESTION);
        d.set_answer(0, &"é".repeat(300));
        assert_eq!(d.answers[0].chars().count(), MAX_ANSWER);
    }

    #[test]
    fn build_says_what_is_missing() {
        let mut d = PollDraft::new(-5, true);
        assert_eq!(d.build(), Err(DraftError::NoQuestion));
        d.set_question("Q");
        d.set_answer(0, "one");
        assert_eq!(d.build(), Err(DraftError::TooFewAnswers));
        d.set_answer(1, "two");
        d.set_quiz(true);
        assert_eq!(d.build(), Err(DraftError::NoCorrectAnswer));
        d.set_correct(1);
        assert_eq!(d.build().unwrap().correct, Some(1));
    }

    #[test]
    fn quiz_excludes_multiple_and_the_correct_index_follows_the_rows() {
        let mut d = draft();
        d.set_multiple(true);
        d.set_quiz(true);
        assert!(!d.multiple);
        d.set_multiple(true);
        assert!(!d.multiple);
        // An empty first row is skipped: index 2 of the rows is answer 1.
        d.set_answer(2, "Tacos");
        d.set_answer(0, "");
        d.set_correct(2);
        let p = d.build().unwrap();
        assert_eq!(p.answers, ["Sushi", "Tacos"]);
        assert_eq!(p.correct, Some(1));
        // Removing rows shifts or clears the choice.
        d.remove_answer(0);
        assert_eq!(d.correct, Some(1));
        d.remove_answer(1);
        assert_eq!(d.correct, None);
        // Never fewer than two rows; an empty row cannot be the right one.
        d.remove_answer(0);
        d.remove_answer(0);
        assert!(d.answers.len() >= MIN_ANSWERS);
        d.set_correct(d.answers.len() - 1);
        assert_eq!(d.correct, None);
        d.set_quiz(false);
        assert_eq!(d.correct, None);
    }

    #[test]
    fn channels_only_send_anonymous_polls() {
        let mut d = draft();
        d.can_be_public = false;
        d.anonymous = false;
        assert!(!d.build().unwrap().public_voters);
        d.can_be_public = true;
        assert!(d.build().unwrap().public_voters);
    }

    fn poll() -> Poll {
        let mut p = pending_poll(&draft().build().unwrap());
        p.id = 42;
        p.answers[0].voters = Some(3);
        p.answers[1].voters = Some(1);
        p.total_voters = Some(4);
        p
    }

    #[test]
    fn local_vote_counts_and_retracts() {
        let mut p = poll();
        assert!(!p.shows_results());
        let o = options_of(&p, [1]);
        vote_locally(&mut p, &o);
        assert!(p.voted() && p.answers[1].chosen);
        assert_eq!((p.answers[1].voters, p.total_voters), (Some(2), Some(5)));
        assert_eq!((p.percent(0), p.percent(1)), (60, 40));
        // Changing the vote keeps the voter count.
        let o = options_of(&p, [0]);
        vote_locally(&mut p, &o);
        assert_eq!(
            (p.answers[0].voters, p.answers[1].voters),
            (Some(4), Some(1))
        );
        assert_eq!(p.total_voters, Some(5));
        vote_locally(&mut p, &[]);
        assert!(!p.voted());
        assert_eq!(p.total_voters, Some(4));
    }

    #[test]
    fn updates_patch_every_copy_and_min_results_keep_our_choice() {
        let mut p = poll();
        let o = options_of(&p, [0]);
        vote_locally(&mut p, &o);
        let mut msgs = vec![
            crate::model::Message::text(-5, 1, false, 0, ""),
            crate::model::Message::text(-5, 2, false, 0, ""),
        ];
        msgs[0].media = Some(crate::model::Media::Poll(Box::new(p.clone())));
        let results = PollResults {
            min: true,
            total_voters: Some(10),
            answers: vec![
                (p.answers[0].option.clone(), Some(7), false, false),
                (p.answers[1].option.clone(), Some(3), false, false),
            ],
        };
        assert_eq!(apply_update(&mut msgs, 42, None, &results), vec![1]);
        let Some(crate::model::Media::Poll(after)) = &msgs[0].media else {
            panic!()
        };
        assert!(after.answers[0].chosen, "min results keep our vote");
        assert_eq!(after.percent(0), 70);
        assert!(apply_update(&mut msgs, 99, None, &results).is_empty());
        // A closed poll (the poll itself in the update) keeps the results.
        let mut closed = p.clone();
        closed.closed = true;
        closed.answers.iter_mut().for_each(|a| a.voters = None);
        apply_update(&mut msgs, 42, Some(&closed), &PollResults::default());
        let Some(crate::model::Media::Poll(after)) = &msgs[0].media else {
            panic!()
        };
        assert!(after.closed && after.answers[0].chosen);
        assert_eq!(after.answers[0].voters, Some(7));
    }

    #[test]
    fn picks_toggle_and_are_taken_once() {
        let mut picks = Picks::default();
        picks.toggle((1, 2), 0);
        picks.toggle((1, 2), 2);
        picks.toggle((1, 2), 0);
        assert_eq!(picks.take((1, 2)), BTreeSet::from([2]));
        assert!(picks.get((1, 2)).is_none());
    }
}
