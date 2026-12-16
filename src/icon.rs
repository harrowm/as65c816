//! The Finder icon of a program: the file (ProDOS type `$CA`) the Apple IIgs Finder reads from the
//! `Icons` folder of a volume, and the default picture a program gets.
//!
//! The Finder draws icons in 640 mode, where each pixel is two bits and a nibble of the icon is two
//! neighbouring pixels. With the desktop palette the even pixels give black, red, green, white and
//! the odd ones black, blue, yellow, white, so a colour is a dither of one from each row (orange is
//! red and yellow). The layout is that of the Apple II File Type Note `$CA/xxxx` and CiderPress
//! II's `GSFinderIcon-notes.md`.

/// The ProDOS file type of an icon file.
pub const ICON_FILE_TYPE: u8 = 0xCA;

/// The nibble that draws each letter of the art: `.` black, `w` white.
fn nibble(letter: char) -> u8 {
    match letter {
        'w' => 0xF,
        _ => 0x0,
    }
}

/// The 3 by 5 letters of the default picture: `X` is ink.
fn glyph(letter: char) -> [&'static str; 5] {
    match letter {
        'L' => ["X..", "X..", "X..", "X..", "XXX"],
        'D' => ["XX.", "X.X", "X.X", "X.X", "XX."],
        'A' => [".X.", "X.X", "XXX", "X.X", "X.X"],
        'J' => ["..X", "..X", "..X", "X.X", ".X."],
        'M' => ["X.X", "XXX", "XXX", "X.X", "X.X"],
        _ => ["XX.", "X.X", "XX.", "X..", "X.."], // P
    }
}

/// The default picture: a black outline round a white page with "LDA" and "JMP" on it, one letter
/// per nibble (`.` black, `w` white).
fn large_art() -> Vec<String> {
    let mut grid = vec![vec!['w'; 20]; 20];
    for i in 0..20 {
        for (y, x) in [(0, i), (19, i), (i, 0), (i, 19)] {
            grid[y][x] = '.';
        }
    }
    for (row, text) in [(4, "LDA"), (11, "JMP")] {
        for (n, letter) in text.chars().enumerate() {
            for (dy, line) in glyph(letter).iter().enumerate() {
                for (dx, c) in line.chars().enumerate() {
                    if c == 'X' {
                        grid[row + dy][4 + n * 4 + dx] = '.';
                    }
                }
            }
        }
    }
    grid.into_iter().map(|r| r.into_iter().collect()).collect()
}

/// The small picture: the same page with two dashes of "text".
fn small_art() -> Vec<String> {
    [
        "........", ".w.ww.w.", ".wwwwww.", ".w.w.ww.", ".wwwwww.", "........",
    ]
    .iter()
    .map(|r| (*r).to_string())
    .collect()
}

/// A picture (large or small) and its mask, from text with one letter per nibble.
fn picture(rows: &[String]) -> Vec<u8> {
    let cols = rows.iter().map(String::len).max().unwrap_or(0);
    let cols = cols + cols % 2;
    let rows: Vec<Vec<u8>> = rows
        .iter()
        .map(|r| {
            let mut cells: Vec<u8> = r.chars().map(nibble).collect();
            cells.resize(cols, 0);
            cells
        })
        .collect();
    let pack = |cells: &[u8]| -> Vec<u8> { cells.chunks(2).map(|c| c[0] << 4 | c[1]).collect() };
    let image: Vec<u8> = rows.iter().flatten().copied().collect();
    // Everything is solid but the four corners.
    let mut mask = vec![0xFu8; image.len()];
    let height = rows.len();
    for (y, x) in [
        (0, 0),
        (0, cols - 1),
        (height - 1, 0),
        (height - 1, cols - 1),
    ] {
        mask[y * cols + x] = 0;
    }
    let (image, mask) = (pack(&image), pack(&mask));
    let mut out = Vec::new();
    for v in [0, image.len(), height, cols] {
        out.extend_from_slice(&(v as u16).to_le_bytes());
    }
    out.extend(image);
    out.extend(mask);
    out
}

fn pascal(text: &str, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size];
    let bytes = text.as_bytes();
    let len = bytes.len().min(size - 1);
    out[0] = len as u8;
    out[1..=len].copy_from_slice(&bytes[..len]);
    out
}

/// The icon file for the program `program` (matched by its name, in any volume, and its file
/// type): a header, one record with the large and the small picture, and the zero that ends them.
pub fn icon_file(program: &str, file_type: u8, aux: u16) -> Vec<u8> {
    let (large, small) = (large_art(), small_art());
    let mut record = pascal(&format!("*:{program}"), 64);
    record.extend(pascal(program, 16));
    record.extend_from_slice(&u16::from(file_type).to_le_bytes());
    record.extend_from_slice(&aux.to_le_bytes());
    record.extend(picture(&large));
    record.extend(picture(&small));
    let mut out = Vec::new();
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend(pascal("as65c816", 16));
    out.extend_from_slice(&((2 + record.len()) as u16).to_le_bytes());
    out.extend(record);
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_art_is_a_rectangle_of_even_width() {
        for rows in [large_art(), small_art()] {
            let width = rows[0].len();
            assert_eq!(width % 2, 0);
            assert!(rows.iter().all(|r| r.len() == width), "ragged art");
        }
    }

    #[test]
    fn the_file_names_the_program_and_its_type() {
        let file = icon_file("GAME", 0xB3, 0);
        assert_eq!(&file[26 + 2 + 1..26 + 2 + 1 + 6], b"*:GAME");
        assert_eq!(&file[file.len() - 2..], [0, 0]);
    }
}
