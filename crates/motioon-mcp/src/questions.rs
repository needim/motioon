//! Questions an agent asks the person in the editor (`ask_user`): which of a few choices,
//! or an answer of their own. The tool waits for the answer; the editor shows the open
//! questions in its chat and answers them. Without an editor attached (the server run on its
//! own) there is no one to ask, and the tool says so at once.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// How long a question waits for the person's answer.
pub const ANSWER_WAIT: Duration = Duration::from_secs(600);

/// How a wait for an answer ([`Questions::wait`]) ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Waited {
    Answer(Answer),
    /// No answer within [`ANSWER_WAIT`].
    TimedOut,
    /// The request that asked was cancelled.
    Cancelled,
}

/// One of the choices of a question.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    /// A line under the label (what the choice means).
    pub detail: Option<String>,
}

/// A question waiting for its answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub id: u64,
    pub text: String,
    pub choices: Vec<Choice>,
    /// The person may answer in their own words instead.
    pub other: bool,
}

/// How a question was answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Chose(String),
    Wrote(String),
    /// Closed without an answer.
    Skipped,
}

/// Answers a question as soon as it is asked ([`Questions::answer_with`]).
type Responder = Box<dyn Fn(&Question) -> Answer + Send + Sync>;

#[derive(Default)]
struct Inner {
    attended: AtomicBool,
    next: AtomicU64,
    open: Mutex<Vec<(Question, oneshot::Sender<Answer>)>>,
    responder: Mutex<Option<Responder>>,
}

/// The questions shared by the server and the editor that shows them.
#[derive(Clone, Default)]
pub struct Questions(Arc<Inner>);

impl Questions {
    /// The editor says it shows questions (until then `ask` answers that no one is there).
    pub fn attend(&self) {
        self.0.attended.store(true, Ordering::Relaxed);
    }

    pub fn attended(&self) -> bool {
        self.0.attended.load(Ordering::Relaxed)
    }

    fn open(&self) -> std::sync::MutexGuard<'_, Vec<(Question, oneshot::Sender<Answer>)>> {
        self.0
            .open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Someone who is not shown the questions answers each one as it is asked (a run that
    /// plays the person): from now on questions are answered by `respond` and never wait.
    pub fn answer_with(&self, respond: impl Fn(&Question) -> Answer + Send + Sync + 'static) {
        *self
            .0
            .responder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(respond));
        self.attend();
    }

    /// Puts a question up; the receiver gets its answer.
    pub fn ask(
        &self,
        text: String,
        choices: Vec<Choice>,
        other: bool,
    ) -> (u64, oneshot::Receiver<Answer>) {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        let question = Question {
            id,
            text,
            choices,
            other,
        };
        if let Some(respond) = &*self
            .0
            .responder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            let _ = tx.send(respond(&question));
            return (id, rx);
        }
        self.open().push((question, tx));
        (id, rx)
    }

    /// The questions waiting for an answer, oldest first.
    pub fn waiting(&self) -> Vec<Question> {
        self.open().iter().map(|(q, _)| q.clone()).collect()
    }

    /// Answers a question (it is taken down); `false` if it is not open any more.
    pub fn answer(&self, id: u64, answer: Answer) -> bool {
        let mut open = self.open();
        let Some(i) = open.iter().position(|(q, _)| q.id == id) else {
            return false;
        };
        let (_, tx) = open.remove(i);
        tx.send(answer).is_ok()
    }

    /// Answers a question with what the person typed: one of its choices when it is that
    /// choice's label, otherwise their own words. `false` if it is not open any more.
    pub fn answer_text(&self, id: u64, text: &str) -> bool {
        let chosen = self
            .waiting()
            .into_iter()
            .find(|q| q.id == id)
            .and_then(|q| q.choices.into_iter().find(|c| c.label == text))
            .map(|c| Answer::Chose(c.label))
            .unwrap_or_else(|| Answer::Wrote(text.to_string()));
        self.answer(id, chosen)
    }

    /// Clear questions when their agent turn is no longer running. Public for the production
    /// chat (motioon-production), which ends and cancels turns without an editor to do it.
    pub fn dismiss_all(&self) {
        self.open().clear();
    }

    /// Waits for the answer to question `id` (`answer`, from [`Questions::ask`]) at most
    /// [`ANSWER_WAIT`], or until `cancel` is cancelled. A question closed without an answer
    /// (dismissed, or its asker gone) is [`Answer::Skipped`]. However the wait ends, even with
    /// the waiting request dropped, the question is taken down.
    pub async fn wait(
        &self,
        id: u64,
        answer: oneshot::Receiver<Answer>,
        cancel: Option<&CancellationToken>,
    ) -> Waited {
        let _withdraw = self.withdraw_on_drop(id);
        let answered = async {
            match tokio::time::timeout(ANSWER_WAIT, answer).await {
                Ok(Ok(answer)) => Waited::Answer(answer),
                Ok(Err(_)) => Waited::Answer(Answer::Skipped),
                Err(_) => Waited::TimedOut,
            }
        };
        match cancel {
            Some(cancel) => tokio::select! {
                biased;
                _ = cancel.cancelled() => Waited::Cancelled,
                waited = answered => waited,
            },
            None => answered.await,
        }
    }

    /// Dropping a cancelled tool request must take its card down as well.
    fn withdraw_on_drop(&self, id: u64) -> impl Drop {
        struct Withdraw(Questions, u64);
        impl Drop for Withdraw {
            fn drop(&mut self) {
                self.0.withdraw(self.1);
            }
        }
        Withdraw(self.clone(), id)
    }

    /// Takes a question down without an answer (the asker stopped waiting).
    pub fn withdraw(&self, id: u64) {
        self.open().retain(|(q, _)| q.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_words_answer_with_the_choice_they_name_or_as_they_are() {
        let questions = Questions::default();
        let choice = |label: &str| Choice {
            label: label.into(),
            detail: None,
        };
        let (a, mut first) =
            questions.ask("Which?".into(), vec![choice("Blue"), choice("Red")], true);
        let (b, mut second) =
            questions.ask("Which?".into(), vec![choice("Blue"), choice("Red")], true);
        assert!(questions.answer_text(a, "Red"));
        assert!(questions.answer_text(b, "red, but darker"));
        assert_eq!(first.try_recv(), Ok(Answer::Chose("Red".into())));
        assert_eq!(
            second.try_recv(),
            Ok(Answer::Wrote("red, but darker".into()))
        );
        assert!(!questions.answer_text(a, "Blue"), "answered already");
    }

    #[test]
    fn a_responder_answers_each_question_as_it_is_asked() {
        let questions = Questions::default();
        questions.answer_with(|q| Answer::Wrote(format!("yes to {}", q.text)));
        assert!(questions.attended());
        let (_, mut answer) = questions.ask("Go?".into(), Vec::new(), true);
        assert_eq!(answer.try_recv(), Ok(Answer::Wrote("yes to Go?".into())));
        assert!(questions.waiting().is_empty(), "nothing waits for a person");
    }

    #[test]
    fn cancelling_a_request_removes_its_pending_card() {
        let questions = Questions::default();
        let (id, _answer) = questions.ask("Which?".into(), Vec::new(), true);
        let waiting = questions.withdraw_on_drop(id);
        assert_eq!(questions.waiting().len(), 1);
        drop(waiting);
        assert!(questions.waiting().is_empty());
        assert!(!questions.answer(id, Answer::Wrote("Too late".into())));
    }

    #[tokio::test]
    async fn a_wait_ends_with_the_answer_or_the_cancel_and_takes_the_question_down() {
        let q = Questions::default();
        let (id, rx) = q.ask("Which?".into(), Vec::new(), true);
        assert!(q.answer_text(id, "Mine"));
        assert_eq!(
            q.wait(id, rx, None).await,
            Waited::Answer(Answer::Wrote("Mine".into()))
        );
        let (id, rx) = q.ask("Which?".into(), Vec::new(), true);
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert_eq!(q.wait(id, rx, Some(&cancel)).await, Waited::Cancelled);
        assert!(
            q.waiting().is_empty(),
            "the cancelled question was taken down"
        );
        let (id, rx) = q.ask("Which?".into(), Vec::new(), true);
        q.dismiss_all();
        assert_eq!(q.wait(id, rx, None).await, Waited::Answer(Answer::Skipped));
    }

    #[tokio::test]
    async fn a_question_is_answered_once_and_taken_down() {
        let q = Questions::default();
        let (id, rx) = q.ask(
            "Which?".into(),
            vec![Choice {
                label: "A".into(),
                detail: None,
            }],
            false,
        );
        assert_eq!(q.waiting().len(), 1);
        assert!(q.answer(id, Answer::Chose("A".into())));
        assert_eq!(rx.await.unwrap(), Answer::Chose("A".into()));
        assert!(q.waiting().is_empty());
        assert!(!q.answer(id, Answer::Skipped), "answered twice");
    }
}
