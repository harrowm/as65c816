//! `.IF` blocks that depend on an address (`.IF bankbyte(label) >= 3`): decided on every pass,
//! with the addresses of the pass before, so the branch taken can change the size of the code
//! until the passes agree.

use super::*;
use crate::lower::LateIf;

/// One open block.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    /// Was the code around it being assembled?
    parent: bool,
    /// Has a branch already been taken?
    taken: bool,
    active: bool,
}

impl Pass<'_> {
    /// Are the statements here left out (in a branch that is not taken)?
    pub(super) fn late_skipping(&self) -> bool {
        self.late.last().is_some_and(|f| !f.active)
    }

    pub(super) fn late_if(&mut self, part: &LateIf, loc: Loc) {
        match part {
            LateIf::If(expr) => {
                let parent = !self.late_skipping();
                let truth = parent && self.late_truth(expr, loc);
                self.late.push(Frame {
                    parent,
                    taken: truth,
                    active: truth,
                });
            }
            LateIf::ElseIf(expr) => {
                let Some(frame) = self.late.last().copied() else {
                    return;
                };
                let truth = frame.parent && !frame.taken && self.late_truth(expr, loc);
                if let Some(top) = self.late.last_mut() {
                    top.active = truth;
                    top.taken |= truth;
                }
            }
            LateIf::Else => {
                if let Some(top) = self.late.last_mut() {
                    top.active = top.parent && !top.taken;
                    top.taken = true;
                }
            }
            LateIf::End => {
                self.late.pop();
            }
        }
    }

    /// The condition, with an address not yet known (the first pass) counting as 0.
    fn late_truth(&mut self, expr: &Expr, loc: Loc) -> bool {
        self.eval(expr, loc).is_some_and(|(value, _)| value != 0)
    }
}
