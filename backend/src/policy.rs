//! Policy precedence: sender rule → chat rule → default.

use crate::model::Policy;

pub fn resolve(sender: Option<Policy>, chat: Option<Policy>, default: Policy) -> Policy {
    sender.or(chat).unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Policy::*;

    #[test]
    fn precedence_table() {
        // (sender, chat, default) -> expected
        let cases = [
            (Some(Allow), Some(Block), Ai, Allow), // sender beats chat
            (Some(Block), Some(Allow), Allow, Block),
            (None, Some(Block), Allow, Block), // chat beats default
            (None, Some(Ai), Block, Ai),
            (None, None, Ai, Ai), // none -> default
            (None, None, Block, Block),
        ];
        for (s, c, d, want) in cases {
            assert_eq!(resolve(s, c, d), want, "sender={s:?} chat={c:?} default={d:?}");
        }
    }
}
