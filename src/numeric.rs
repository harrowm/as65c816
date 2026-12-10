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

/// asar's rule for a result worked out in floating point: cut toward zero, `from_function` (it came
/// from a function such as `sin`) or not; a result that is whole give or take rounding error is
/// that number, unless a function made it. (Checked against asar: `db 4.5` is 4, `-4.5` is -4.)
pub fn cut_asar(f: f64, from_function: bool) -> i64 {
    if from_function {
        truncate(f)
    } else {
        cut_toward_zero(f)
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
    fn asar_cuts_toward_zero_and_a_function_is_a_plain_cast() {
        assert_eq!(cut_asar(1.5, false), 1);
        assert_eq!(cut_asar(-1.5, false), -1);
        assert_eq!(cut_asar(3.0, false), 3);
        assert_eq!(cut_asar(0.7, true), 0);
        // A function's near-whole result is not rounded up.
        assert_eq!(cut_asar(2.9999999999, true), 2);
        // A sum that is whole give or take rounding error is that whole number.
        assert_eq!(cut_asar(0.1 + 0.2 + 0.7, false), 1);
    }
}
