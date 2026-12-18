//! dedupe → resolve policy → (classify) → persist → broadcast.

use crate::classifier::Classifier;
use crate::model::*;
use crate::store::Store;
use std::sync::Arc;
use tokio::sync::broadcast;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Duplicate,
    Blocked,
    Stored(StoredMessage),
}

impl Outcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Outcome::Duplicate => "duplicate",
            Outcome::Blocked => "blocked",
            Outcome::Stored(_) => "stored",
        }
    }
}

pub struct Pipeline {
    store: Store,
    classifier: Arc<dyn Classifier>,
    tx: broadcast::Sender<StoredMessage>,
}

impl Pipeline {
    pub fn new(store: Store, classifier: Arc<dyn Classifier>) -> Self {
        let (tx, _) = broadcast::channel(256);
        Self { store, classifier, tx }
    }

    /// Live feed of newly *shown* messages.
    pub fn subscribe(&self) -> broadcast::Receiver<StoredMessage> {
        self.tx.subscribe()
    }

    pub async fn process(&self, m: IncomingMessage) -> anyhow::Result<Outcome> {
        if self.store.seen(&m.network, &m.external_id)? {
            return Ok(Outcome::Duplicate);
        }
        let settings = self.store.settings()?;
        let policy = crate::policy::resolve(
            self.store.rule_policy(Scope::Sender, &m.network, &m.sender_id)?,
            self.store.rule_policy(Scope::Chat, &m.network, &m.chat_id)?,
            settings.default_policy,
        );

        let (verdict, ai_status, reason) = match policy {
            Policy::Block => {
                self.store.touch_sender(&m, true)?;
                return Ok(Outcome::Blocked);
            }
            Policy::Allow => (Verdict::Shown, AiStatus::None, None),
            Policy::Ai => match self.classifier.classify(&m, &settings.ai_instructions).await {
                Ok(d) => (if d.show { Verdict::Shown } else { Verdict::Hidden }, AiStatus::Ok, Some(d.reason)),
                Err(e) => {
                    // Fail open: never lose a message because the AI is unavailable.
                    tracing::warn!(error = %e, network = %m.network, "AI classify failed; showing message");
                    (Verdict::Shown, AiStatus::Unavailable, None)
                }
            },
        };

        self.store.touch_sender(&m, false)?;
        let stored = self.store.insert_message(&m, verdict, policy, ai_status, reason.as_deref())?;
        if stored.verdict == Verdict::Shown {
            // No subscribers is fine.
            let _ = self.tx.send(stored.clone());
        }
        Ok(Outcome::Stored(stored))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classifier::{ClassifyError, Decision, Fixed};
    use crate::store::msg;

    fn setup(default: Policy, result: Result<Decision, ClassifyError>) -> (Store, Arc<Fixed>, Pipeline) {
        let store = Store::open_memory().unwrap();
        store.put_settings(&Settings { default_policy: default, ai_instructions: "only urgent".into() }).unwrap();
        let fixed = Arc::new(Fixed::new(result));
        let p = Pipeline::new(store.clone(), fixed.clone());
        (store, fixed, p)
    }

    fn hide() -> Result<Decision, ClassifyError> {
        Ok(Decision { show: false, reason: "newsletter".into() })
    }

    #[tokio::test]
    async fn allow_shows_without_ai() {
        let (store, ai, p) = setup(Policy::Allow, hide());
        let mut rx = p.subscribe();
        let out = p.process(msg("whatsapp", "e1", "c", "alice", "hi")).await.unwrap();
        let Outcome::Stored(m) = out else { panic!("expected stored, got {out:?}") };
        assert_eq!((m.verdict, m.policy, m.ai_status), (Verdict::Shown, Policy::Allow, AiStatus::None));
        assert_eq!(ai.calls(), 0);
        assert_eq!(rx.try_recv().unwrap().id, m.id);
        assert_eq!(store.list_senders().unwrap()[0].message_count, 1);
    }

    #[tokio::test]
    async fn block_stores_nothing() {
        let (store, ai, p) = setup(Policy::Block, hide());
        let mut rx = p.subscribe();
        assert_eq!(p.process(msg("telegram", "e1", "c", "spam", "buy")).await.unwrap(), Outcome::Blocked);
        assert!(store.list_messages(Verdict::Shown, None, 50).unwrap().is_empty());
        assert!(store.list_messages(Verdict::Hidden, None, 50).unwrap().is_empty());
        assert_eq!(store.list_senders().unwrap()[0].blocked_count, 1);
        assert_eq!(ai.calls(), 0);
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn ai_hide() {
        let (store, ai, p) = setup(Policy::Ai, hide());
        let mut rx = p.subscribe();
        let Outcome::Stored(m) = p.process(msg("whatsapp", "e1", "c", "shop", "SALE")).await.unwrap() else {
            panic!()
        };
        assert_eq!((m.verdict, m.ai_status), (Verdict::Hidden, AiStatus::Ok));
        assert_eq!(m.ai_reason.as_deref(), Some("newsletter"));
        assert_eq!(ai.calls(), 1);
        assert!(rx.try_recv().is_err(), "hidden messages are not pushed live");
        assert_eq!(store.list_messages(Verdict::Hidden, None, 50).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn ai_show() {
        let (_, _, p) = setup(Policy::Ai, Ok(Decision { show: true, reason: "asks a question".into() }));
        let Outcome::Stored(m) = p.process(msg("whatsapp", "e1", "c", "boss", "call me")).await.unwrap() else {
            panic!()
        };
        assert_eq!((m.verdict, m.ai_status), (Verdict::Shown, AiStatus::Ok));
    }

    #[tokio::test]
    async fn ai_error_fails_open() {
        let (_, _, p) = setup(Policy::Ai, Err(ClassifyError::Http("timeout".into())));
        let mut rx = p.subscribe();
        let Outcome::Stored(m) = p.process(msg("whatsapp", "e1", "c", "mom", "call me")).await.unwrap() else {
            panic!()
        };
        assert_eq!((m.verdict, m.ai_status), (Verdict::Shown, AiStatus::Unavailable));
        assert_eq!(rx.try_recv().unwrap().id, m.id);
    }

    #[tokio::test]
    async fn duplicate_ignored() {
        let (store, ai, p) = setup(Policy::Ai, hide());
        p.process(msg("whatsapp", "e1", "c", "a", "x")).await.unwrap();
        assert_eq!(p.process(msg("whatsapp", "e1", "c", "a", "x")).await.unwrap(), Outcome::Duplicate);
        assert_eq!(store.list_messages(Verdict::Hidden, None, 50).unwrap().len(), 1);
        assert_eq!(ai.calls(), 1, "duplicates must not cost an AI call");
        assert_eq!(store.list_senders().unwrap()[0].message_count, 1);
    }

    #[tokio::test]
    async fn sender_rule_overrides_chat_block() {
        let (store, _, p) = setup(Policy::Ai, hide());
        let r = |scope, key: &str, policy| Rule { scope, network: "whatsapp".into(), key: key.into(), policy, label: None };
        store.upsert_rule(&r(Scope::Chat, "family", Policy::Block)).unwrap();
        store.upsert_rule(&r(Scope::Sender, "mom", Policy::Allow)).unwrap();
        let Outcome::Stored(m) = p.process(msg("whatsapp", "e1", "family", "mom", "dinner?")).await.unwrap() else {
            panic!()
        };
        assert_eq!((m.verdict, m.policy), (Verdict::Shown, Policy::Allow));
        assert_eq!(p.process(msg("whatsapp", "e2", "family", "uncle", "meme")).await.unwrap(), Outcome::Blocked);
    }
}
