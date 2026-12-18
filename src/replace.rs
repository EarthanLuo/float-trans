#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReplace { pub target: isize, pub source: String, pub translated: String }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplacePhase { None, Ready(PendingReplace), InFlight(PendingReplace) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceOutcome { Replaced, WrongForeground, RefocusFailed, SelectionChanged, PasteFailed }

impl ReplaceOutcome {
    pub fn message(self) -> &'static str {
        match self {
            Self::Replaced => "已替换",
            Self::WrongForeground => "请回到原输入框再按替换快捷键",
            Self::RefocusFailed => "无法切回原输入框，请点击输入框后重试",
            Self::SelectionChanged => "选区已变化，请重新翻译",
            Self::PasteFailed => "粘贴失败，请改用复制",
        }
    }
    pub fn is_error(self) -> bool { !matches!(self, Self::Replaced) }
}
pub fn pending_from(eligible: bool, target: isize, popup: isize, source: &str, translated: &str) -> Option<PendingReplace> {
    (eligible && target != 0 && target != popup).then(|| PendingReplace { target, source: source.to_string(), translated: translated.to_string() })
}
pub fn selection_matches(expected: &str, actual: &str) -> bool { expected == actual }
pub fn finish(phase: ReplacePhase, outcome: ReplaceOutcome) -> ReplacePhase {
    let pending = match phase { ReplacePhase::None => return ReplacePhase::None, ReplacePhase::Ready(p) | ReplacePhase::InFlight(p) => p };
    match outcome {
        ReplaceOutcome::WrongForeground | ReplaceOutcome::RefocusFailed => ReplacePhase::Ready(pending),
        _ => ReplacePhase::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pending(target: isize) -> PendingReplace { PendingReplace { target, source: "Hello".into(), translated: "你好".into() } }
    #[test]
    fn pending_requires_eligible_capture_and_distinct_target() {
        assert_eq!(pending_from(true, 42, 7, "Hello", "你好"), Some(pending(42)));
        for (e, t) in [(false, 42), (true, 0), (true, 7)] { assert_eq!(pending_from(e, t, 7, "Hello", "你好"), None); }
    }
    #[test]
    fn selection_matches_requires_exact_text() {
        assert!(selection_matches("Hello", "Hello") && selection_matches("你好", "你好"));
        for actual in ["Hello ", "Hello\n", "hello", "Hello!"] { assert!(!selection_matches("Hello", actual)); }
    }
    #[test]
    fn outcome_messages_and_errors() {
        assert_eq!(ReplaceOutcome::Replaced.message(), "已替换");
        assert!(!ReplaceOutcome::Replaced.is_error());
        assert_eq!(ReplaceOutcome::WrongForeground.message(), "请回到原输入框再按替换快捷键");
        assert_eq!(ReplaceOutcome::RefocusFailed.message(), "无法切回原输入框，请点击输入框后重试");
        assert_eq!(ReplaceOutcome::SelectionChanged.message(), "选区已变化，请重新翻译");
        assert_eq!(ReplaceOutcome::PasteFailed.message(), "粘贴失败，请改用复制");
        for o in [ReplaceOutcome::WrongForeground, ReplaceOutcome::RefocusFailed, ReplaceOutcome::SelectionChanged, ReplaceOutcome::PasteFailed] { assert!(o.is_error()); }
    }
    #[test]
    fn finish_transitions() {
        let item = pending(42);
        let ready = ReplacePhase::Ready(item.clone());
        let flight = ReplacePhase::InFlight(item);
        for phase in [ready.clone(), flight] {
            for o in [ReplaceOutcome::WrongForeground, ReplaceOutcome::RefocusFailed] { assert_eq!(finish(phase.clone(), o), ready); }
            for o in [ReplaceOutcome::Replaced, ReplaceOutcome::SelectionChanged, ReplaceOutcome::PasteFailed] { assert_eq!(finish(phase.clone(), o), ReplacePhase::None); }
        }
        assert_eq!(finish(ReplacePhase::None, ReplaceOutcome::Replaced), ReplacePhase::None);
        assert_eq!(finish(ReplacePhase::None, ReplaceOutcome::WrongForeground), ReplacePhase::None);
    }
}
