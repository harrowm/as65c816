//! The assembled program, and the file formats it can be written in.
//!
//! An [`Image`] is a set of non-overlapping byte runs in the 24-bit address space. An
//! [`OutputFormat`] turns it into a file: [`RawBinary`] today; Intel HEX, S-records, SNES ROM
//! (header and checksum), Apple IIgs OMF and IPS/BPS patches are planned, each as one more
//! implementation of the trait.

use std::io::{self, Write};

/// The 65C816 address space: 24 bits.
pub const ADDRESS_SPACE: u64 = 1 << 24;

/// A run of bytes at an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub address: u32,
    pub bytes: Vec<u8>,
}

impl Segment {
    /// The address after the last byte.
    pub fn end(&self) -> u64 {
        u64::from(self.address) + self.bytes.len() as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlaceError {
    #[error("{len} byte(s) at ${address:06X} run past the end of the 24-bit address space")]
    OutOfRange { address: u32, len: usize },
    #[error("bytes at ${address:06X} overlap bytes already placed at ${existing:06X}")]
    Overlap { address: u32, existing: u32 },
}

/// Bytes placed in the address space: sorted by address, never overlapping, never empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Image {
    segments: Vec<Segment>,
}

impl Image {
    pub fn new() -> Self {
        Self::default()
    }

    /// Place `bytes` at `address`. Placing nothing is not an error and does nothing.
    pub fn place(&mut self, address: u32, bytes: &[u8]) -> Result<(), PlaceError> {
        if bytes.is_empty() {
            return Ok(());
        }
        let end = u64::from(address) + bytes.len() as u64;
        if end > ADDRESS_SPACE {
            return Err(PlaceError::OutOfRange {
                address,
                len: bytes.len(),
            });
        }
        let at = self.segments.partition_point(|s| s.address < address);
        // Only the neighbours can overlap, since the existing segments are disjoint and sorted.
        if let Some(before) = at.checked_sub(1).map(|i| &self.segments[i])
            && before.end() > u64::from(address)
        {
            return Err(PlaceError::Overlap {
                address,
                existing: before.address,
            });
        }
        if let Some(after) = self.segments.get(at)
            && u64::from(after.address) < end
        {
            return Err(PlaceError::Overlap {
                address,
                existing: after.address,
            });
        }
        self.segments.insert(
            at,
            Segment {
                address,
                bytes: bytes.to_vec(),
            },
        );
        Ok(())
    }

    /// Put `bytes` at `address`, replacing whatever was there (asar patches over what it wrote).
    pub fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), PlaceError> {
        let end = u64::from(address) + bytes.len() as u64;
        let mut kept = Vec::new();
        for s in std::mem::take(&mut self.segments) {
            if s.end() <= u64::from(address) || u64::from(s.address) >= end {
                kept.push(s);
                continue;
            }
            if s.address < address {
                let n = (address - s.address) as usize;
                kept.push(Segment {
                    address: s.address,
                    bytes: s.bytes[..n].to_vec(),
                });
            }
            if s.end() > end {
                let n = (end - u64::from(s.address)) as usize;
                kept.push(Segment {
                    address: end as u32,
                    bytes: s.bytes[n..].to_vec(),
                });
            }
        }
        kept.sort_by_key(|s| s.address);
        self.segments = kept;
        self.place(address, bytes)
    }

    /// The byte at `address`, if one was placed there.
    pub fn byte_at(&self, address: u32) -> Option<u8> {
        let i = self.segments.partition_point(|s| s.address <= address);
        let s = &self.segments[i.checked_sub(1)?];
        s.bytes.get((address - s.address) as usize).copied()
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// The lowest address used.
    pub fn start(&self) -> Option<u32> {
        self.segments.first().map(|s| s.address)
    }

    /// The address after the highest byte used.
    pub fn end(&self) -> Option<u64> {
        self.segments.last().map(Segment::end)
    }
}

/// A file format for an [`Image`].
pub trait OutputFormat {
    /// A short name for `--format`, e.g. `"bin"`.
    fn name(&self) -> &'static str;
    /// The usual file extension, without the dot.
    fn extension(&self) -> &'static str;
    fn write(&self, image: &Image, out: &mut dyn Write) -> io::Result<()>;
}

/// The bytes from the lowest to the highest address, gaps filled with `fill`. No header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawBinary {
    pub fill: u8,
}

impl Default for RawBinary {
    fn default() -> Self {
        RawBinary { fill: 0xFF }
    }
}

impl OutputFormat for RawBinary {
    fn name(&self) -> &'static str {
        "bin"
    }

    fn extension(&self) -> &'static str {
        "bin"
    }

    fn write(&self, image: &Image, out: &mut dyn Write) -> io::Result<()> {
        let Some(start) = image.start() else {
            return Ok(());
        };
        let mut cursor = u64::from(start);
        let filler = [self.fill; 4096];
        for segment in image.segments() {
            let mut gap = u64::from(segment.address) - cursor;
            while gap > 0 {
                let n = gap.min(filler.len() as u64) as usize;
                out.write_all(&filler[..n])?;
                gap -= n as u64;
            }
            out.write_all(&segment.bytes)?;
            cursor = segment.end();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(image: &Image) -> Vec<u8> {
        let mut out = Vec::new();
        RawBinary { fill: 0xEE }.write(image, &mut out).unwrap();
        out
    }

    #[test]
    fn writing_replaces_what_was_there() {
        let mut image = Image::new();
        image.place(0x100, &[1, 2, 3, 4, 5, 6]).unwrap();
        image.place(0x200, &[9, 9]).unwrap();
        // The middle of one run, the whole of another, and a gap.
        image.write(0x102, &[0xAA, 0xBB]).unwrap();
        let run: Vec<_> = (0x100..0x106).map(|a| image.byte_at(a)).collect();
        assert_eq!(run, [1, 2, 0xAA, 0xBB, 5, 6].map(Some));
        image.write(0x1FF, &[7, 7, 7, 7]).unwrap();
        assert_eq!(image.byte_at(0x1FF), Some(7));
        assert_eq!(image.byte_at(0x202), Some(7));
        assert_eq!(image.byte_at(0x203), None);
        // Over the start of a run, and past the end of one.
        image.write(0xFE, &[8, 8, 8]).unwrap();
        assert_eq!(image.byte_at(0x100), Some(8));
        assert_eq!(image.byte_at(0x101), Some(2));
        image.write(0x104, &[6, 6, 6, 6]).unwrap();
        assert_eq!(image.byte_at(0x107), Some(6));
        assert_eq!(image.byte_at(0x103), Some(0xBB));
        // Writing nothing changes nothing; writing off the end is refused.
        let before = image.clone();
        image.write(0x300, &[]).unwrap();
        assert_eq!(image, before);
        assert!(image.write(0xFF_FFFF, &[1, 2]).is_err());
    }

    #[test]
    fn byte_at_finds_only_what_was_placed() {
        let mut image = Image::new();
        assert_eq!(image.byte_at(0), None);
        image.place(0x10, &[1, 2]).unwrap();
        assert_eq!(image.byte_at(0x0F), None);
        assert_eq!(image.byte_at(0x10), Some(1));
        assert_eq!(image.byte_at(0x11), Some(2));
        assert_eq!(image.byte_at(0x12), None);
    }

    #[test]
    fn segments_stay_sorted_whatever_the_order_of_placing() {
        let mut image = Image::new();
        image.place(0x300, &[3]).unwrap();
        image.place(0x100, &[1]).unwrap();
        image.place(0x200, &[2]).unwrap();
        assert!(!image.is_empty());
        let addresses: Vec<_> = image.segments().iter().map(|s| s.address).collect();
        assert_eq!(addresses, [0x100, 0x200, 0x300]);
        assert_eq!((image.start(), image.end()), (Some(0x100), Some(0x301)));
    }

    #[test]
    fn touching_segments_are_fine_overlapping_ones_are_not() {
        let mut image = Image::new();
        image.place(0x100, &[0; 16]).unwrap();
        image.place(0x110, &[0; 16]).unwrap(); // starts exactly where the first ends
        image.place(0xF0, &[0; 16]).unwrap(); // ends exactly where the first starts
        let mut try_place = |address: u32, len: usize| image.place(address, &vec![0; len]);
        assert!(matches!(
            try_place(0x10F, 1),
            Err(PlaceError::Overlap {
                existing: 0x100,
                ..
            })
        ));
        assert!(matches!(
            try_place(0xFF, 2),
            Err(PlaceError::Overlap { existing: 0xF0, .. })
        ));
        assert!(matches!(
            try_place(0x105, 2),
            Err(PlaceError::Overlap {
                existing: 0x100,
                ..
            })
        ));
        assert!(matches!(
            try_place(0xE0, 0x100),
            Err(PlaceError::Overlap { existing: 0xF0, .. })
        ));
        assert!(matches!(
            try_place(0x11F, 4),
            Err(PlaceError::Overlap {
                existing: 0x110,
                ..
            })
        ));
        assert!(try_place(0x120, 4).is_ok());
    }

    #[test]
    fn the_end_of_the_address_space() {
        let mut image = Image::new();
        image.place(0xFF_FFFF, &[1]).unwrap();
        image.place(0xFF_FFF0, &[0; 15]).unwrap();
        assert_eq!(image.end(), Some(ADDRESS_SPACE));
        let err = Image::new().place(0xFF_FFFF, &[1, 2]).unwrap_err();
        assert_eq!(
            err,
            PlaceError::OutOfRange {
                address: 0xFF_FFFF,
                len: 2
            }
        );
        assert_eq!(
            err.to_string(),
            "2 byte(s) at $FFFFFF run past the end of the 24-bit address space"
        );
        assert!(Image::new().place(u32::MAX, &[1]).is_err());
    }

    #[test]
    fn placing_nothing_does_nothing() {
        let mut image = Image::new();
        image.place(0x1234, &[]).unwrap();
        image.place(0xFF_FFFF_u32 + 5, &[]).unwrap();
        assert!(image.is_empty());
        assert_eq!((image.start(), image.end()), (None, None));
    }

    #[test]
    fn raw_binary_fills_the_gaps() {
        let mut image = Image::new();
        image.place(0x8000, &[1, 2]).unwrap();
        image.place(0x8005, &[3]).unwrap();
        image.place(0x8006, &[4]).unwrap();
        assert_eq!(raw(&image), [1, 2, 0xEE, 0xEE, 0xEE, 3, 4]);
    }

    #[test]
    fn raw_binary_of_an_empty_image_is_empty() {
        assert!(raw(&Image::new()).is_empty());
    }

    #[test]
    fn raw_binary_handles_gaps_larger_than_its_buffer() {
        let mut image = Image::new();
        image.place(0, &[1]).unwrap();
        image.place(10_000, &[2]).unwrap();
        let out = raw(&image);
        assert_eq!(out.len(), 10_001);
        assert_eq!((out[0], out[10_000]), (1, 2));
        assert!(out[1..10_000].iter().all(|&b| b == 0xEE));
    }

    #[test]
    fn format_metadata() {
        let format = RawBinary::default();
        assert_eq!(format.fill, 0xFF);
        assert_eq!((format.name(), format.extension()), ("bin", "bin"));
        let as_dyn: &dyn OutputFormat = &format;
        assert_eq!(as_dyn.name(), "bin");
    }
}
