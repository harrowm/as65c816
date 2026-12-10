//! How a number worked out in floating point becomes a whole number. Every place that cuts a
//! fraction goes through here, so the rules (found by probing the real tools) are in one place.
//!
//! * **Toward zero** (WLA-DX, and ca65's expressions): `1.9` is 1 and `-1.9` is -1; but a result
//!   that is a whole number give or take rounding error (`sin(pi/2) * 256`) is that number.
//! * **Away from zero** (asar, for a decimal that is written out): a fraction is cut and then
//!   pushed one away from zero, so that it still counts as "not zero" in a condition. Results of
//!   functions and divisions of whole numbers are plain C casts (toward zero).

/// How close to a whole number a result has to be to count as that number.
const WHOLE: f64 = 1e-9;

/// A cast to an integer, as C does: the fraction is dropped (toward zero).
pub fn truncate(f: f64) -> i64 {
    f.trunc() as i64
}

/// Toward zero, except that a number that is whole give or take rounding error is that number.
pub fn cut_toward_zero(f: f64) -> i64 {
    let near = f.round();
    if (f - near).abs() < WHOLE {
        near as i64
    } else {
        truncate(f)
    }
}

/// asar's rule for a result worked out in floating point. `from_function`: it came from a
/// function such as `sin`; `has_decimal`: a decimal point was written in it.
pub fn cut_asar(f: f64, from_function: bool, has_decimal: bool) -> i64 {
    let near = f.round();
    if (f - near).abs() < WHOLE && !from_function {
        near as i64
    } else if from_function || !has_decimal {
        truncate(f)
    } else {
        away_from_zero(f)
    }
}

/// A fraction cut off and then one more away from zero (a whole number is left alone).
pub fn away_from_zero(f: f64) -> i64 {
    truncate(f)
        + if f.fract() == 0.0 {
            0
        } else {
            f.signum() as i64
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toward_zero_cuts_fractions_but_keeps_what_is_whole_give_or_take_rounding() {
        assert_eq!(cut_toward_zero(1.9), 1);
        assert_eq!(cut_toward_zero(-1.9), -1);
        assert_eq!(cut_toward_zero(255.9), 255);
        // sin(pi/2) * 256 is a hair under 256.
        assert_eq!(cut_toward_zero(256.0 - 1e-12), 256);
        assert_eq!(cut_toward_zero(-0.5), 0);
    }

    #[test]
    fn asar_pushes_a_written_decimal_away_from_zero_and_casts_the_rest() {
        assert_eq!(cut_asar(1.5, false, true), 2);
        assert_eq!(cut_asar(-1.5, false, true), -2);
        assert_eq!(cut_asar(3.0, false, true), 3);
        // A division of whole numbers (no decimal written) and a function are C casts.
        assert_eq!(cut_asar(3.5, false, false), 3);
        assert_eq!(cut_asar(0.7, true, true), 0);
        // A function's near-whole result is not rounded up.
        assert_eq!(cut_asar(2.9999999999, true, false), 2);
    }

    #[test]
    fn away_from_zero_leaves_whole_numbers_alone() {
        assert_eq!(away_from_zero(2.0), 2);
        assert_eq!(away_from_zero(0.1), 1);
        assert_eq!(away_from_zero(-0.1), -1);
    }
}
