//! dedupe → resolve policy → (classify) → persist → broadcast.

use crate::classifier::Classifier;
use crate::model::*;
use crate::store::Store;
use std::sync::Arc;
use tokio::sync::broadcast;

pub use crate::model::Outcome;

/// Shared by all accounts; each call names the account's [`Store`].
pub struct Pipeline {
    classifier: Arc<dyn Classifier>,
    tx: broadcast::Sender<(i64, StoredMessage)>,
}

impl Pipeline {
    pub fn new(classifier: Arc<dyn Classifier>) -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self { classifier, tx }
    }

    /// Live feed of newly *shown* messages of every account, tagged with the account id.
    /// Consumers must filter by account.
    pub fn subscribe(&self) -> broadcast::Receiver<(i64, StoredMessage)> {
        self.tx.subscribe()
    }

    /// The account overrides the AI: show a hidden message and push it to live clients.
    /// Pushes a message to the account's live streams (e.g. a reply it just sent).
    pub fn publish(&self, account: i64, m: &StoredMessage) {
        let _ = self.tx.send((account, m.clone()));
    }

    pub fn show(&self, store: &Store, id: i64) -> anyhow::Result<Option<StoredMessage>> {
        let m = store.show_message(id)?;
        if let Some(m) = &m {
            let _ = self.tx.send((store.account_id(), m.clone()));
        }
        Ok(m)
    }

    /// The account's prompt, then this chat's, then this sender's (most specific last).
    fn instructions(&self, store: &Store, m: &IncomingMessage, settings: &Settings) -> anyhow::Result<String> {
        let mut out = settings.ai_instructions.trim().to_owned();
        let sections = [
            ("For this chat", store.prompt(Scope::Chat, &m.network, &m.chat_id)?),
            ("For this sender", store.prompt(Scope::Sender, &m.network, &m.sender_id)?),
        ];
        for (title, prompt) in sections {
            if let Some(p) = prompt {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(&format!("{title}: {p}"));
            }
        }
        Ok(out)
    }

    /// Processes up to `concurrency` messages at once; results are in input order.
    pub async fn process_many(&self, store: &Store, msgs: Vec<IncomingMessage>, concurrency: usize) -> Vec<anyhow::Result<Outcome>> {
        use futures::StreamExt;
        futures::stream::iter(msgs)
            .map(|m| self.process(store, m))
            .buffered(concurrency.max(1))
            .collect()
            .await
    }

    /// Nothing is persisted until the very end, in one transaction: a crash or error
    /// anywhere before that leaves the message unseen, so a replay processes it again.
    pub async fn process(&self, store: &Store, m: IncomingMessage) -> anyhow::Result<Outcome> {
        if store.is_seen(&m.network, &m.external_id)? {
            return Ok(Outcome::Duplicate);
        }
        let settings = store.settings()?;
        let policy = crate::policy::resolve(
            store.rule_policy(Scope::Sender, &m.network, &m.sender_id)?,
            store.rule_policy(Scope::Chat, &m.network, &m.chat_id)?,
            settings.default_policy,
        );

        let context = match policy {
            Policy::Ai => store.recent_in_chat(&m.network, &m.chat_id, settings.ai_context)?,
            _ => Vec::new(),
        };
        let commit = match policy {
            Policy::Block => Commit::Blocked,
            Policy::Allow => Commit::Message { verdict: Verdict::Shown, policy, ai_status: AiStatus::None, ai_reason: None },
            Policy::Ai => match self.classifier.classify(&m, &self.instructions(store, &m, &settings)?, &context).await {
                Ok(d) => Commit::Message {
                    verdict: if d.show { Verdict::Shown } else { Verdict::Hidden },
                    policy,
                    ai_status: AiStatus::Ok,
                    ai_reason: Some(d.reason),
                },
                Err(e) => {
                    // Fail open: never lose a message because the AI is unavailable.
                    tracing::warn!(error = %e, network = %m.network, "AI classify failed; showing message");
                    Commit::Message { verdict: Verdict::Shown, policy, ai_status: AiStatus::Unavailable, ai_reason: None }
                }
            },
        };

        let out = store.commit(&m, commit)?;
        if let Outcome::Stored(stored) = &out {
            if stored.verdict == Verdict::Shown {
                // No subscribers is fine.
                let _ = self.tx.send((store.account_id(), stored.clone()));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classifier::{ClassifyError, Decision, Fixed};
    use crate::store::msg;

    fn setup(default: Policy, result: Result<Decision, ClassifyError>) -> (Store, Arc<Fixed>, Pipeline) {
        let store = Store::open_memory().unwrap();
        store.put_settings(&Settings { default_policy: default, ai_instructions: "only urgent".into(), ..Settings::default() }).unwrap();
        let fixed = Arc::new(Fixed::new(result));
        let p = Pipeline::new(fixed.clone());
        (store, fixed, p)
    }

    fn hide() -> Result<Decision, ClassifyError> {
        Ok(Decision { show: false, reason: "newsletter".into() })
    }

    #[tokio::test]
    async fn allow_shows_without_ai() {
        let (store, ai, p) = setup(Policy::Allow, hide());
        let mut rx = p.subscribe();
        let out = p.process(&store, msg("whatsapp", "e1", "c", "alice", "hi")).await.unwrap();
        let Outcome::Stored(m) = out else { panic!("expected stored, got {out:?}") };
        assert_eq!((m.verdict, m.policy, m.ai_status), (Verdict::Shown, Policy::Allow, AiStatus::None));
        assert_eq!(ai.calls(), 0);
        assert_eq!(rx.try_recv().unwrap().1.id, m.id);
        assert_eq!(store.list_senders().unwrap()[0].message_count, 1);
    }

    #[tokio::test]
    async fn block_stores_nothing() {
        let (store, ai, p) = setup(Policy::Block, hide());
        let mut rx = p.subscribe();
        assert_eq!(p.process(&store, msg("telegram", "e1", "c", "spam", "buy")).await.unwrap(), Outcome::Blocked);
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
        let Outcome::Stored(m) = p.process(&store, msg("whatsapp", "e1", "c", "shop", "SALE")).await.unwrap() else {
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
        let (store, _, p) = setup(Policy::Ai, Ok(Decision { show: true, reason: "asks a question".into() }));
        let Outcome::Stored(m) = p.process(&store, msg("whatsapp", "e1", "c", "boss", "call me")).await.unwrap() else {
            panic!()
        };
        assert_eq!((m.verdict, m.ai_status), (Verdict::Shown, AiStatus::Ok));
    }

    #[tokio::test]
    async fn contact_and_chat_prompts_reach_the_ai() {
        let (store, ai, p) = setup(Policy::Ai, hide());
        p.process(&store, msg("whatsapp", "e1", "c", "mom", "hi")).await.unwrap();
        assert_eq!(ai.instructions().as_deref(), Some("only urgent"), "only the account's prompt when there are no others");

        store.set_prompt(Scope::Chat, "whatsapp", "c", "In this group, only plans that involve me").unwrap();
        store.set_prompt(Scope::Sender, "whatsapp", "mom", "Always show what she asks me").unwrap();
        p.process(&store, msg("whatsapp", "e2", "c", "mom", "dinner?")).await.unwrap();
        let got = ai.instructions().unwrap();
        let (account, chat, sender) = (
            got.find("only urgent").expect("account prompt"),
            got.find("In this group, only plans that involve me").expect("chat prompt"),
            got.find("Always show what she asks me").expect("sender prompt"),
        );
        assert!(account < chat && chat < sender, "most specific last: {got}");

        p.process(&store, msg("whatsapp", "e3", "other", "bob", "yo")).await.unwrap();
        assert_eq!(ai.instructions().as_deref(), Some("only urgent"), "other contacts don't get them");
    }

    #[tokio::test]
    async fn the_ai_sees_the_chats_latest_messages() {
        let (store, ai, p) = setup(Policy::Ai, Ok(Decision { show: true, reason: "ok".into() }));
        for (ext, chat, text) in [("1", "c", "one"), ("2", "c", "two"), ("3", "other", "elsewhere"), ("4", "c", "three"), ("5", "c", "four")] {
            p.process(&store, msg("whatsapp", ext, chat, "mom", text)).await.unwrap();
        }
        p.process(&store, msg("whatsapp", "6", "c", "mom", "now")).await.unwrap();
        assert_eq!(ai.context(), ["two", "three", "four"], "the default is the 3 latest, oldest first");

        store.put_settings(&Settings { ai_context: 0, ..store.settings().unwrap() }).unwrap();
        p.process(&store, msg("whatsapp", "7", "c", "mom", "again")).await.unwrap();
        assert!(ai.context().is_empty(), "0 sends the message alone");
    }

    #[tokio::test]
    async fn ai_error_fails_open() {
        let (store, _, p) = setup(Policy::Ai, Err(ClassifyError::Http("timeout".into())));
        let mut rx = p.subscribe();
        let Outcome::Stored(m) = p.process(&store, msg("whatsapp", "e1", "c", "mom", "call me")).await.unwrap() else {
            panic!()
        };
        assert_eq!((m.verdict, m.ai_status), (Verdict::Shown, AiStatus::Unavailable));
        assert_eq!(rx.try_recv().unwrap().1.id, m.id);
    }

    #[tokio::test]
    async fn duplicate_ignored() {
        let (store, ai, p) = setup(Policy::Ai, hide());
        p.process(&store, msg("whatsapp", "e1", "c", "a", "x")).await.unwrap();
        assert_eq!(p.process(&store, msg("whatsapp", "e1", "c", "a", "x")).await.unwrap(), Outcome::Duplicate);
        assert_eq!(store.list_messages(Verdict::Hidden, None, 50).unwrap().len(), 1);
        assert_eq!(ai.calls(), 1, "duplicates must not cost an AI call");
        assert_eq!(store.list_senders().unwrap()[0].message_count, 1);
    }

    /// Classifier that sleeps, to simulate a slow API or a crash mid-call.
    struct Slow(std::time::Duration);
    impl crate::classifier::Classifier for Slow {
        fn classify<'a>(&'a self, _: &'a IncomingMessage, _: &'a str, _: &'a [IncomingMessage]) -> futures::future::BoxFuture<'a, Result<Decision, ClassifyError>> {
            let d = self.0;
            Box::pin(async move {
                tokio::time::sleep(d).await;
                Ok(Decision { show: true, reason: "ok".into() })
            })
        }
    }

    #[tokio::test]
    async fn crash_mid_classify_does_not_lose_message() {
        let store = Store::open_memory().unwrap();
        let hung = Arc::new(Pipeline::new(Arc::new(Slow(std::time::Duration::from_secs(3600)))));
        let task = tokio::spawn({
            let (hung, store2) = (hung.clone(), store.clone());
            async move { hung.process(&store2, msg("whatsapp", "e1", "c", "mom", "call me")).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        task.abort(); // process dies while waiting for the AI
        let _ = task.await;

        let restarted = Pipeline::new(Arc::new(Fixed::new(hide())));
        let out = restarted.process(&store, msg("whatsapp", "e1", "c", "mom", "call me")).await.unwrap();
        assert!(matches!(out, Outcome::Stored(_)), "replayed message must be processed, got {out:?}");
    }

    #[tokio::test]
    async fn process_many_runs_concurrently_and_keeps_order() {
        let store = Store::open_memory().unwrap();
        let p = Pipeline::new(Arc::new(Slow(std::time::Duration::from_millis(300))));
        let msgs: Vec<_> = (0..4).map(|i| msg("w", &format!("e{i}"), "c", "a", "x")).collect();
        let started = std::time::Instant::now();
        let outs = p.process_many(&store, msgs, 4).await;
        assert!(started.elapsed() < std::time::Duration::from_millis(900), "took {:?}", started.elapsed());
        let ids: Vec<String> = outs
            .into_iter()
            .map(|o| match o.unwrap() {
                Outcome::Stored(m) => m.msg.external_id,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(ids, ["e0", "e1", "e2", "e3"]);
    }

    #[tokio::test]
    async fn same_message_twice_in_one_batch_stored_once() {
        let store = Store::open_memory().unwrap();
        let p = Pipeline::new(Arc::new(Slow(std::time::Duration::from_millis(50))));
        let outs = p.process_many(&store, vec![msg("w", "e1", "c", "a", "x"), msg("w", "e1", "c", "a", "x")], 4).await;
        let stored = outs.iter().filter(|o| matches!(o, Ok(Outcome::Stored(_)))).count();
        assert_eq!(stored, 1);
        assert_eq!(store.list_messages(Verdict::Shown, None, 50).unwrap().len(), 1);
        assert_eq!(store.list_senders().unwrap()[0].message_count, 1, "duplicate must not double-count");
    }

    #[tokio::test]
    async fn sender_rule_overrides_chat_block() {
        let (store, _, p) = setup(Policy::Ai, hide());
        let r = |scope, key: &str, policy| Rule { scope, network: "whatsapp".into(), key: key.into(), policy, label: None };
        store.upsert_rule(&r(Scope::Chat, "family", Policy::Block)).unwrap();
        store.upsert_rule(&r(Scope::Sender, "mom", Policy::Allow)).unwrap();
        let Outcome::Stored(m) = p.process(&store, msg("whatsapp", "e1", "family", "mom", "dinner?")).await.unwrap() else {
            panic!()
        };
        assert_eq!((m.verdict, m.policy), (Verdict::Shown, Policy::Allow));
        assert_eq!(p.process(&store, msg("whatsapp", "e2", "family", "uncle", "meme")).await.unwrap(), Outcome::Blocked);
    }

    #[tokio::test]
    async fn live_events_carry_account() {
        let db = crate::store::Db::open_memory().unwrap();
        let (a, b) = (db.account(7), db.account(8));
        b.put_settings(&Settings { default_policy: Policy::Allow, ..Settings::default() }).unwrap();
        a.put_settings(&Settings { default_policy: Policy::Allow, ..Settings::default() }).unwrap();
        let p = Pipeline::new(Arc::new(Fixed::new(hide())));
        let mut rx = p.subscribe();
        p.process(&b, msg("whatsapp", "e1", "c", "x", "hi")).await.unwrap();
        let (acct, m) = rx.try_recv().unwrap();
        assert_eq!((acct, m.msg.text.as_str()), (8, "hi"));
        let Outcome::Stored(hidden) = p.process(&a, msg("whatsapp", "e2", "c", "x", "yo")).await.unwrap() else { panic!() };
        rx.try_recv().unwrap();
        assert!(p.show(&b, hidden.id).unwrap().is_none(), "B cannot show A's message");
        assert!(rx.try_recv().is_err());
    }
}
