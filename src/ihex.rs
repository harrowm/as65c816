//! Intel HEX output: text records of up to 16 bytes, with extended linear address records for
//! anything above 64 KB.

use std::io::{self, Write};

use crate::output::{Image, OutputFormat};

#[derive(Clone, Copy, Debug, Default)]
pub struct IntelHex;

fn record(out: &mut dyn Write, kind: u8, address: u16, data: &[u8]) -> io::Result<()> {
    let mut sum = (data.len() as u8)
        .wrapping_add((address >> 8) as u8)
        .wrapping_add(address as u8)
        .wrapping_add(kind);
    write!(out, ":{:02X}{address:04X}{kind:02X}", data.len())?;
    for byte in data {
        write!(out, "{byte:02X}")?;
        sum = sum.wrapping_add(*byte);
    }
    writeln!(out, "{:02X}", sum.wrapping_neg())
}

impl OutputFormat for IntelHex {
    fn name(&self) -> &'static str {
        "ihex"
    }

    fn extension(&self) -> &'static str {
        "hex"
    }

    fn write(&self, image: &Image, out: &mut dyn Write) -> io::Result<()> {
        let mut upper: Option<u16> = None;
        for segment in image.segments() {
            let mut address = u64::from(segment.address);
            for chunk in segment.bytes.chunks(16) {
                // A record must not cross a 64 KB boundary.
                let mut chunk = chunk;
                while !chunk.is_empty() {
                    let room = (0x1_0000 - (address & 0xFFFF)) as usize;
                    let (now, later) = chunk.split_at(chunk.len().min(room));
                    let high = (address >> 16) as u16;
                    if upper != Some(high) {
                        record(out, 0x04, 0, &high.to_be_bytes())?;
                        upper = Some(high);
                    }
                    record(out, 0x00, (address & 0xFFFF) as u16, now)?;
                    address += now.len() as u64;
                    chunk = later;
                }
            }
        }
        record(out, 0x01, 0, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(parts: &[(u32, &[u8])]) -> String {
        let mut image = Image::new();
        for (a, b) in parts {
            image.place(*a, b).unwrap();
        }
        let mut out = Vec::new();
        IntelHex.write(&image, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_small_image() {
        // The classic example record: :0300300002337A1E
        assert_eq!(
            hex(&[(0x30, &[0x02, 0x33, 0x7A])]),
            ":020000040000FA\n:0300300002337A1E\n:00000001FF\n"
        );
    }

    #[test]
    fn nothing_is_just_the_end_record() {
        assert_eq!(hex(&[]), ":00000001FF\n");
        assert_eq!((IntelHex.name(), IntelHex.extension()), ("ihex", "hex"));
    }

    #[test]
    fn long_runs_split_at_sixteen_bytes_and_new_banks_get_an_address_record() {
        let data = [0xAAu8; 20];
        let text = hex(&[(0x0000, &data), (0x02_0000, &[1])]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 6, "{text}");
        assert!(lines[1].starts_with(":10000000"));
        assert!(lines[2].starts_with(":04001000"));
        assert_eq!(lines[3], ":020000040002F8");
        assert_eq!(lines[4], ":0100000001FE");
    }

    #[test]
    fn a_record_never_crosses_a_64k_boundary() {
        let text = hex(&[(0xFFFE, &[1, 2, 3, 4])]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[1], ":02FFFE000102FE");
        assert_eq!(lines[2], ":020000040001F9");
        assert_eq!(lines[3], ":020000000304F7");
    }
}
