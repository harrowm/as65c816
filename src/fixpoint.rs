//! Repeat a step until what it finds stops changing. The assembler does this twice: with the
//! addresses a `.if *` needs (`asm::assemble`), and with what each WLA-DX file exports
//! (`lower::lower`). Both are this loop.

/// Run `step` on `state`; it gives its result and the state it found. Stop when `settled` says
/// the new state is the old one, or after `rounds` steps. Returns the last step's result, the
/// last state found, and whether it settled.
pub(crate) fn settle<S, R>(
    mut state: S,
    rounds: usize,
    mut step: impl FnMut(&S) -> (R, S),
    settled: impl Fn(&S, &S) -> bool,
) -> (R, S, bool) {
    assert!(rounds > 0, "a fixpoint needs at least one round");
    let mut round = 0;
    loop {
        let (result, found) = step(&state);
        round += 1;
        let done = settled(&state, &found);
        if done || round == rounds {
            return (result, found, done);
        }
        state = found;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stops_when_the_state_stops_changing() {
        // halving settles at 0
        let (_, state, done) = settle(100u32, 20, |s| ((), s / 2), |a, b| a == b);
        assert!(done);
        assert_eq!(state, 0);
    }

    #[test]
    fn it_gives_up_after_the_rounds_and_says_so() {
        let mut steps = 0;
        let (last, _, done) = settle(
            0u32,
            5,
            |s| {
                steps += 1;
                (steps, s + 1)
            },
            |a, b| a == b,
        );
        assert!(!done);
        assert_eq!((steps, last), (5, 5));
    }

    #[test]
    fn a_state_that_is_already_right_takes_one_round() {
        let mut steps = 0;
        settle(
            7u32,
            5,
            |s| {
                steps += 1;
                ((), *s)
            },
            |a, b| a == b,
        );
        assert_eq!(steps, 1);
    }
}
