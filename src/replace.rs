/// Pure replacement state and outcome mapping. No Win32 types belong here.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReplace {
    pub target: isize,
    pub source: String,
    pub translated: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplacePhase {
    None,
    Ready(PendingReplace),
    InFlight(PendingReplace),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceOutcome {
    Replaced,
    WrongForeground,
    RefocusFailed,
    SelectionChanged,
    PasteFailed,
}

impl ReplaceOutcome {
    /// Chinese UI message for the card footer.
    pub fn message(self) -> &'static str {
        match self {
            ReplaceOutcome::Replaced => "已替换",
            ReplaceOutcome::WrongForeground => "请回到原输入框再按替换快捷键",
            ReplaceOutcome::RefocusFailed => "无法切回原输入框，请点击输入框后重试",
            ReplaceOutcome::SelectionChanged => "选区已变化，请重新翻译",
            ReplaceOutcome::PasteFailed => "粘贴失败，请改用复制",
        }
    }

    pub fn is_error(self) -> bool {
        !matches!(self, ReplaceOutcome::Replaced)
    }
}

/// Build a pending replacement only when the capture was eligible and the target
/// window is a real window distinct from our own popup.
pub fn pending_from(
    capture_eligible: bool,
    target: isize,
    popup: isize,
    source: &str,
    translated: &str,
) -> Option<PendingReplace> {
    if !capture_eligible || target == 0 || target == popup {
        return None;
    }
    Some(PendingReplace {
        target,
        source: source.to_string(),
        translated: translated.to_string(),
    })
}

/// The freshly copied selection must match the source we translated exactly.
pub fn selection_matches(expected: &str, actual: &str) -> bool {
    expected == actual
}

/// Combine a phase with a replacement outcome, keeping the same pending item
/// only when the user can retry without retranslating.
pub fn finish(phase: ReplacePhase, outcome: ReplaceOutcome) -> ReplacePhase {
    let pending = match phase {
        ReplacePhase::None => return ReplacePhase::None,
        ReplacePhase::Ready(pending) | ReplacePhase::InFlight(pending) => pending,
    };
    match outcome {
        ReplaceOutcome::Replaced
        | ReplaceOutcome::SelectionChanged
        | ReplaceOutcome::PasteFailed => ReplacePhase::None,
        ReplaceOutcome::WrongForeground | ReplaceOutcome::RefocusFailed => {
            ReplacePhase::Ready(pending)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(target: isize) -> PendingReplace {
        PendingReplace {
            target,
            source: "Hello".into(),
            translated: "你好".into(),
        }
    }

    #[test]
    fn pending_requires_eligible_capture_and_distinct_target() {
        assert_eq!(
            pending_from(true, 42, 7, "Hello", "你好"),
            Some(pending(42))
        );
        assert_eq!(pending_from(false, 42, 7, "Hello", "你好"), None);
        assert_eq!(pending_from(true, 0, 7, "Hello", "你好"), None);
        assert_eq!(pending_from(true, 7, 7, "Hello", "你好"), None);
    }

    #[test]
    fn selection_matches_requires_exact_text() {
        assert!(selection_matches("Hello", "Hello"));
        assert!(selection_matches("你好", "你好"));
        assert!(!selection_matches("Hello", "Hello "));
        assert!(!selection_matches("Hello", "Hello\n"));
        assert!(!selection_matches("Hello", "hello"));
        assert!(!selection_matches("Hello", "Hello!"));
    }

    #[test]
    fn outcome_messages_and_errors() {
        assert_eq!(ReplaceOutcome::Replaced.message(), "已替换");
        assert!(!ReplaceOutcome::Replaced.is_error());
        assert_eq!(
            ReplaceOutcome::WrongForeground.message(),
            "请回到原输入框再按替换快捷键"
        );
        assert_eq!(
            ReplaceOutcome::RefocusFailed.message(),
            "无法切回原输入框，请点击输入框后重试"
        );
        assert_eq!(
            ReplaceOutcome::SelectionChanged.message(),
            "选区已变化，请重新翻译"
        );
        assert_eq!(ReplaceOutcome::PasteFailed.message(), "粘贴失败，请改用复制");
        for outcome in [
            ReplaceOutcome::WrongForeground,
            ReplaceOutcome::RefocusFailed,
            ReplaceOutcome::SelectionChanged,
            ReplaceOutcome::PasteFailed,
        ] {
            assert!(outcome.is_error());
        }
    }

    #[test]
    fn finish_transitions() {
        let item = pending(42);
        let ready = ReplacePhase::Ready(item.clone());
        let in_flight = ReplacePhase::InFlight(item.clone());

        assert_eq!(finish(ready.clone(), ReplaceOutcome::Replaced), ReplacePhase::None);
        assert_eq!(
            finish(ready.clone(), ReplaceOutcome::WrongForeground),
            ready
        );
        assert_eq!(
            finish(ready.clone(), ReplaceOutcome::RefocusFailed),
            ready
        );
        assert_eq!(
            finish(ready.clone(), ReplaceOutcome::SelectionChanged),
            ReplacePhase::None
        );
        assert_eq!(
            finish(ready.clone(), ReplaceOutcome::PasteFailed),
            ReplacePhase::None
        );

        assert_eq!(
            finish(in_flight.clone(), ReplaceOutcome::Replaced),
            ReplacePhase::None
        );
        assert_eq!(
            finish(in_flight.clone(), ReplaceOutcome::WrongForeground),
            ready
        );
        assert_eq!(
            finish(in_flight.clone(), ReplaceOutcome::RefocusFailed),
            ready
        );
        assert_eq!(
            finish(in_flight.clone(), ReplaceOutcome::SelectionChanged),
            ReplacePhase::None
        );
        assert_eq!(
            finish(in_flight, ReplaceOutcome::PasteFailed),
            ReplacePhase::None
        );

        assert_eq!(finish(ReplacePhase::None, ReplaceOutcome::Replaced), ReplacePhase::None);
        assert_eq!(
            finish(ReplacePhase::None, ReplaceOutcome::WrongForeground),
            ReplacePhase::None
        );
    }
}
