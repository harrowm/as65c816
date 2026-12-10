//! WLA-DX's generated tables: `.DBSIN`, `.DBCOS`, `.DWSIN`, `.DWCOS`.
//!
//! The value of step `i` (0 to `steps`, so `steps + 1` values) is `trunc(f(start + i * add) * amplitude + constant)`, with the angle in
//! degrees and `f` the sine or cosine (found by probing the real tool: the result is cut, not
//! rounded, toward zero). Pure numbers, so it is tested on its own.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Wave {
    Sin,
    Cos,
}

/// The values of the table. `args` are the five numbers `start, steps, add, amplitude, constant`
/// as written (real numbers are allowed).
pub(super) fn table(wave: Wave, args: &[&str]) -> Result<Vec<i64>, String> {
    let [start, steps, add, amplitude, constant] = args else {
        return Err("needs start, steps, add, amplitude and constant".to_string());
    };
    let real = |text: &str| -> Result<f64, String> {
        text.trim()
            .parse::<f64>()
            .map_err(|_| format!("`{}` is not a number", text.trim()))
    };
    let (start, add, amplitude, constant) =
        (real(start)?, real(add)?, real(amplitude)?, real(constant)?);
    let steps = real(steps)?;
    if !(0.0..=65536.0).contains(&steps) {
        return Err("the number of steps is out of range".to_string());
    }
    // The first and the last step are both written: `steps` steps make `steps + 1` values (found
    // by probing the real tool).
    let count = steps as usize + 1;
    Ok((0..count)
        .map(|i| {
            let angle = (start + i as f64 * add).to_radians();
            let f = match wave {
                Wave::Sin => angle.sin(),
                Wave::Cos => angle.cos(),
            };
            crate::numeric::truncate(f * amplitude + constant)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_tools_table_is_reproduced() {
        // `.dbsin 0.2, 10, 3.2, 120, 1.3` assembled with the real tools.
        let got = table(Wave::Sin, &["0.2", "10", "3.2", "120", "1.3"]).unwrap();
        let bytes: Vec<u8> = got.iter().map(|&v| v as u8).collect();
        assert_eq!(
            bytes,
            [
                0x01, 0x08, 0x0F, 0x15, 0x1C, 0x22, 0x29, 0x2F, 0x35, 0x3B, 0x41
            ]
        );
    }

    #[test]
    fn values_are_cut_toward_zero_and_cosine_starts_high() {
        assert_eq!(
            table(Wave::Sin, &["270", "0", "0", "1.5", "0"]).unwrap(),
            [-1]
        );
        assert_eq!(
            table(Wave::Sin, &["0", "1", "90", "1.5", "0"]).unwrap(),
            [0, 1]
        );
        assert_eq!(
            table(Wave::Cos, &["0", "2", "120", "100", "0"]).unwrap(),
            [100, -49, -50]
        );
    }

    #[test]
    fn wrong_arguments_are_said() {
        assert!(table(Wave::Sin, &["0", "1", "1"]).is_err());
        assert!(table(Wave::Sin, &["x", "1", "1", "1", "1"]).is_err());
        assert!(table(Wave::Sin, &["0", "-1", "1", "1", "1"]).is_err());
    }
}
