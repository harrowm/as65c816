//! The stack of open `if`s that every front end keeps while reading: whether the code now is
//! being assembled, whether a branch of an `if` has been taken, and what `else` and `endif` do.
//! (What counts as true, and what an `if` is called, stays with each front end.)

/// One `if` level.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Frame {
    /// Is the enclosing code being assembled?
    pub(super) parent_active: bool,
    /// Has a branch of this `if` already been taken?
    pub(super) taken: bool,
    /// Is this branch being assembled?
    pub(super) active: bool,
    /// An `else` has been read (nothing may follow it).
    pub(super) seen_else: bool,
    /// Decided by the assembler (see `LateIf`): every branch is read.
    pub(super) late: bool,
}

#[derive(Default)]
pub(super) struct CondStack {
    frames: Vec<Frame>,
}

impl CondStack {
    /// Is the code now being assembled (no open `if`, or it is in a branch that is taken)?
    pub(super) fn active(&self) -> bool {
        self.frames.last().is_none_or(|f| f.active)
    }

    pub(super) fn depth(&self) -> usize {
        self.frames.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub(super) fn truncate(&mut self, depth: usize) {
        self.frames.truncate(depth);
    }

    pub(super) fn last(&self) -> Option<&Frame> {
        self.frames.last()
    }

    pub(super) fn last_mut(&mut self) -> Option<&mut Frame> {
        self.frames.last_mut()
    }

    /// `if`: `truth` is only looked at if the enclosing code is being assembled.
    pub(super) fn open(&mut self, parent_active: bool, truth: bool) {
        self.frames.push(Frame {
            parent_active,
            taken: truth,
            active: parent_active && truth,
            seen_else: false,
            late: false,
        });
    }

    /// An `if` that only the assembler can decide: every branch is read.
    pub(super) fn open_late(&mut self, parent_active: bool) {
        self.frames.push(Frame {
            parent_active,
            taken: true,
            active: true,
            seen_else: false,
            late: true,
        });
    }

    /// `elseif` or `else` on the innermost `if`, given what its condition came to (`else` is
    /// true). It is taken only if the enclosing code is assembled and no branch was taken yet.
    /// Returns false if there is no open `if`.
    pub(super) fn next_branch(&mut self, truth: impl FnOnce() -> bool, is_else: bool) -> bool {
        let Some(frame) = self.frames.last_mut() else {
            return false;
        };
        let take = frame.parent_active && !frame.taken && truth();
        frame.active = take;
        frame.taken |= take;
        frame.seen_else = is_else;
        true
    }

    /// `endif`: the `if` that closes, or none.
    pub(super) fn close(&mut self) -> Option<Frame> {
        self.frames.pop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_taken_once_and_only_inside_code_that_is_assembled() {
        let mut c = CondStack::default();
        assert!(c.active());
        c.open(true, false);
        assert!(!c.active());
        assert!(c.next_branch(|| true, false));
        assert!(c.active());
        // A later branch is never taken once one was.
        assert!(c.next_branch(|| unreachable!("not asked once taken"), false));
        assert!(!c.active());
        assert!(c.next_branch(|| true, true));
        assert!(!c.active() && c.last().unwrap().seen_else);
        assert!(c.close().is_some());
        assert!(c.active() && c.is_empty());
        assert!(c.close().is_none());
        assert!(!c.next_branch(|| true, true));
    }

    #[test]
    fn nothing_inside_a_skipped_branch_is_taken() {
        let mut c = CondStack::default();
        c.open(true, false);
        c.open(false, true); // opened inside code that is skipped
        assert!(!c.active());
        assert!(c.next_branch(|| unreachable!("parent is skipped"), true));
        assert!(!c.active());
        c.close();
        assert!(c.next_branch(|| true, true));
        assert!(c.active());
    }

    #[test]
    fn a_late_if_reads_every_branch() {
        let mut c = CondStack::default();
        c.open_late(true);
        assert!(c.active() && c.last().unwrap().late);
        c.truncate(0);
        assert_eq!(c.depth(), 0);
    }
}
