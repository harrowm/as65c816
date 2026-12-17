//! A ProDOS volume in memory: the disk image (`.po`, 512-byte blocks in order) a program is put on
//! after `build --omf`. It makes a volume, adds files and subdirectories, and lists a directory.
//!
//! Names are stored in upper case (GS/OS cannot open a folder stored in lower case). A new volume
//! has no boot code: add programs to a copy of a system disk with [`Volume::open`], or mount the
//! image as a second drive.

use thiserror::Error;

const BLOCK: usize = 512;
/// A directory entry is 39 bytes.
const ENTRY: usize = 0x27;
const PER_BLOCK: usize = 13;
/// The data blocks one index block points to.
const PER_INDEX: usize = 256;
/// The bytes of a file a "sapling" (one index block) holds: 256 blocks, 128 KB.
const SAPLING: usize = PER_INDEX * BLOCK;
/// A "tree" file has a master index block of up to 128 index blocks: 16 MB less a byte (the end
/// of file is three bytes).
const MAX_FILE: usize = 0xFF_FFFF;

/// What can go wrong with a disk.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DiskError {
    #[error("a volume has 280 to 65535 blocks")]
    Size,
    #[error("not a ProDOS-order disk image ({0})")]
    NotProdos(&'static str),
    #[error("`{0}` is not a ProDOS name (a letter, then up to 14 letters, digits and dots)")]
    Name(String),
    #[error("`{0}` is already on the disk")]
    Exists(String),
    #[error("`{0}` is not on the disk")]
    Missing(String),
    #[error("`{0}` is not a directory")]
    NotDirectory(String),
    #[error("`{0}` is too big for this tool (over 16 MB)")]
    TooBig(String),
    #[error("the disk is full")]
    Full,
    #[error("the directory `{0}` is full ({1} entries)")]
    DirectoryFull(String, usize),
}

/// One line of a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub name: String,
    pub file_type: u8,
    pub aux: u16,
    pub size: usize,
    pub blocks: usize,
    pub directory: bool,
}

/// A ProDOS volume.
#[derive(Clone)]
pub struct Volume {
    data: Vec<u8>,
    total: usize,
    bitmap: usize,
}

fn le(value: usize, n: usize) -> impl Iterator<Item = u8> {
    value.to_le_bytes().into_iter().take(n)
}

fn word(data: &[u8], at: usize) -> usize {
    usize::from(data[at]) | usize::from(data[at + 1]) << 8
}

/// A ProDOS name in upper case, or an error.
pub fn prodos_name(name: &str) -> Result<String, DiskError> {
    let upper = name.to_ascii_uppercase();
    let mut chars = upper.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && upper.len() <= 15
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.');
    if ok {
        Ok(upper)
    } else {
        Err(DiskError::Name(name.to_string()))
    }
}

impl Volume {
    /// An empty volume of `blocks` blocks.
    pub fn blank(blocks: usize, name: &str) -> Result<Volume, DiskError> {
        if !(280..=65535).contains(&blocks) {
            return Err(DiskError::Size);
        }
        // (A volume name is made valid rather than refused: `my game` is `MY.GAME`.)
        let name: String = name
            .to_ascii_uppercase()
            .chars()
            .map(|c| {
                if c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.' {
                    c
                } else {
                    '.'
                }
            })
            .take(15)
            .collect();
        let name = prodos_name(&name)?;
        let mut data = vec![0u8; blocks * BLOCK];
        // Blocks 0 and 1 are boot code (none here), 2-5 the volume directory, 6 on the bitmap.
        for block in 2..=5usize {
            let at = block * BLOCK;
            let previous = if block > 2 { block - 1 } else { 0 };
            let next = if block < 5 { block + 1 } else { 0 };
            data[at..at + 2].copy_from_slice(&[previous as u8, 0]);
            data[at + 2..at + 4].copy_from_slice(&[next as u8, 0]);
        }
        let header = 2 * BLOCK + 4;
        data[header] = 0xF0 | name.len() as u8;
        data[header + 1..header + 1 + name.len()].copy_from_slice(name.as_bytes());
        data[header + 0x1E] = 0xC3; // access
        data[header + 0x1F] = ENTRY as u8;
        data[header + 0x20] = PER_BLOCK as u8;
        data[header + 0x23..header + 0x25].copy_from_slice(&[6, 0]);
        data[header + 0x25..header + 0x27].copy_from_slice(&(blocks as u16).to_le_bytes());
        let mut volume = Volume {
            data,
            total: blocks,
            bitmap: 6,
        };
        let first_free = 6 + blocks.div_ceil(4096);
        for b in 0..blocks {
            volume.set_free(b, b >= first_free);
        }
        Ok(volume)
    }

    /// A volume from the bytes of an image.
    pub fn open(data: Vec<u8>) -> Result<Volume, DiskError> {
        if !data.len().is_multiple_of(BLOCK) || data.len() < 280 * BLOCK {
            return Err(DiskError::NotProdos(
                "the size is not a whole number of blocks",
            ));
        }
        if data[2 * BLOCK + 4] >> 4 != 0xF {
            return Err(DiskError::NotProdos(
                "block 2 is not a volume directory header",
            ));
        }
        let header = 2 * BLOCK + 4;
        let total = word(&data, header + 0x25).min(data.len() / BLOCK);
        let bitmap = word(&data, header + 0x23);
        if bitmap * BLOCK + total.div_ceil(8) > data.len() {
            return Err(DiskError::NotProdos("the bitmap is outside the image"));
        }
        Ok(Volume {
            data,
            total,
            bitmap,
        })
    }

    /// The image.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// The name of the volume.
    pub fn name(&self) -> String {
        let at = 2 * BLOCK + 4;
        let len = usize::from(self.data[at] & 15);
        String::from_utf8_lossy(&self.data[at + 1..at + 1 + len]).into_owned()
    }

    fn set_free(&mut self, n: usize, free: bool) {
        let byte = self.bitmap * BLOCK + n / 8;
        let mask = 0x80u8 >> (n % 8);
        if free {
            self.data[byte] |= mask;
        } else {
            self.data[byte] &= !mask;
        }
    }

    fn is_free(&self, n: usize) -> bool {
        self.data[self.bitmap * BLOCK + n / 8] & (0x80 >> (n % 8)) != 0
    }

    fn allocate(&mut self, count: usize) -> Result<Vec<usize>, DiskError> {
        let found: Vec<usize> = (0..self.total)
            .filter(|&n| self.is_free(n))
            .take(count)
            .collect();
        if found.len() < count {
            return Err(DiskError::Full);
        }
        for &n in &found {
            self.set_free(n, false);
        }
        Ok(found)
    }

    /// The (block, offset) of each entry slot of the directory whose key block is `key`, in order.
    fn slots(&self, key: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut block = key;
        while block != 0 && block < self.total {
            for slot in 0..PER_BLOCK {
                if block == key && slot == 0 {
                    continue; // the directory's own header
                }
                out.push((block, 4 + slot * ENTRY));
            }
            let next = word(&self.data, block * BLOCK + 2);
            if next == block {
                break;
            }
            block = next;
        }
        out
    }

    /// The key block of the directory at `path` (empty: the volume directory).
    fn directory(&self, path: &[String]) -> Result<usize, DiskError> {
        let mut key = 2;
        for (i, part) in path.iter().enumerate() {
            let wanted = prodos_name(part)?;
            let found = self.slots(key).into_iter().find_map(|(block, off)| {
                let base = block * BLOCK + off;
                let kind = self.data[base] >> 4;
                let len = usize::from(self.data[base] & 15);
                (kind != 0 && &self.data[base + 1..base + 1 + len] == wanted.as_bytes())
                    .then_some((kind, word(&self.data, base + 0x11)))
            });
            match found {
                Some((0xD, next)) => key = next,
                Some(_) => return Err(DiskError::NotDirectory(path[..=i].join("/"))),
                None => return Err(DiskError::Missing(path[..=i].join("/"))),
            }
        }
        Ok(key)
    }

    /// Split `A/B/NAME` into its directories and its last name; a leading `/` is allowed.
    fn split(path: &str) -> Vec<String> {
        path.split('/')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// What is in the directory at `path` ("" is the volume directory).
    pub fn list(&self, path: &str) -> Result<Vec<Listing>, DiskError> {
        let key = self.directory(&Self::split(path))?;
        let mut out = Vec::new();
        for (block, off) in self.slots(key) {
            let base = block * BLOCK + off;
            let kind = self.data[base] >> 4;
            if matches!(kind, 1 | 2 | 3 | 0xD) {
                let len = usize::from(self.data[base] & 15);
                out.push(Listing {
                    name: String::from_utf8_lossy(&self.data[base + 1..base + 1 + len])
                        .into_owned(),
                    file_type: self.data[base + 0x10],
                    aux: word(&self.data, base + 0x1F) as u16,
                    size: word(&self.data, base + 0x15) | usize::from(self.data[base + 0x17]) << 16,
                    blocks: word(&self.data, base + 0x13),
                    directory: kind == 0xD,
                });
            }
        }
        Ok(out)
    }

    /// Is there anything at `path`?
    pub fn exists(&self, path: &str) -> bool {
        let mut parts = Self::split(path);
        let Some(name) = parts.pop() else {
            return true;
        };
        let Ok(name) = prodos_name(&name) else {
            return false;
        };
        self.list(&parts.join("/"))
            .is_ok_and(|l| l.iter().any(|e| e.name == name))
    }

    /// Put an entry in the directory `dir` (a key block); `storage`, `file_type`, `key`, `used`,
    /// `size` and `aux` are the entry's. Returns the (block, slot number from 1) it took.
    #[allow(clippy::too_many_arguments)]
    fn enter(
        &mut self,
        dir: usize,
        name: &str,
        storage: u8,
        file_type: u8,
        key: usize,
        used: usize,
        size: usize,
        aux: u16,
    ) -> Result<(usize, usize), DiskError> {
        let slot = self
            .slots(dir)
            .into_iter()
            .find(|&(block, off)| self.data[block * BLOCK + off] >> 4 == 0);
        let Some((block, off)) = slot else {
            let count = self.slots(dir).len();
            return Err(DiskError::DirectoryFull(self.dir_name(dir), count));
        };
        let base = block * BLOCK + off;
        let mut e = [0u8; ENTRY];
        e[0] = storage << 4 | name.len() as u8;
        e[1..=name.len()].copy_from_slice(name.as_bytes());
        e[0x10] = file_type;
        e[0x11..0x13].copy_from_slice(&(key as u16).to_le_bytes());
        e[0x13..0x15].copy_from_slice(&(used as u16).to_le_bytes());
        e[0x15..0x18].copy_from_slice(&le(size, 3).collect::<Vec<_>>());
        e[0x1E] = 0xE3; // access
        e[0x1F..0x21].copy_from_slice(&aux.to_le_bytes());
        e[0x25..0x27].copy_from_slice(&(dir as u16).to_le_bytes());
        self.data[base..base + ENTRY].copy_from_slice(&e);
        // The directory's header counts its files.
        let header = dir * BLOCK + 4;
        let count = word(&self.data, header + 0x21) + 1;
        self.data[header + 0x21..header + 0x23].copy_from_slice(&(count as u16).to_le_bytes());
        Ok((block, off / ENTRY + 1))
    }

    fn dir_name(&self, key: usize) -> String {
        let at = key * BLOCK + 4;
        let len = usize::from(self.data[at] & 15);
        String::from_utf8_lossy(&self.data[at + 1..at + 1 + len]).into_owned()
    }

    /// Make the directory `path` (its parent must exist).
    pub fn mkdir(&mut self, path: &str) -> Result<(), DiskError> {
        let mut parts = Self::split(path);
        let name = parts
            .pop()
            .ok_or_else(|| DiskError::Name(path.to_string()))?;
        let name = prodos_name(&name)?;
        let dir = self.directory(&parts)?;
        if self.exists(path) {
            return Err(DiskError::Exists(path.to_string()));
        }
        let key = self.allocate(1)?[0];
        let (block, entry) = match self.enter(dir, &name, 0xD, 0x0F, key, 1, BLOCK, 0) {
            Ok(at) => at,
            Err(e) => {
                self.set_free(key, true);
                return Err(e);
            }
        };
        // The new directory's key block: no previous or next block, then its header.
        let at = key * BLOCK;
        self.data[at..at + BLOCK].fill(0);
        let header = at + 4;
        self.data[header] = 0xE0 | name.len() as u8;
        self.data[header + 1..header + 1 + name.len()].copy_from_slice(name.as_bytes());
        // (The first reserved byte of a folder header is $76, and its access $E3: as written by
        // the tool the Finder was tested with.)
        self.data[header + 0x10] = 0x76;
        self.data[header + 0x1E] = 0xE3;
        self.data[header + 0x1F] = ENTRY as u8;
        self.data[header + 0x20] = PER_BLOCK as u8;
        self.data[header + 0x23..header + 0x25].copy_from_slice(&(block as u16).to_le_bytes());
        self.data[header + 0x25] = entry as u8;
        self.data[header + 0x26] = ENTRY as u8;
        Ok(())
    }

    /// Make `path` and any directory above it that is not there yet.
    pub fn mkdir_all(&mut self, path: &str) -> Result<(), DiskError> {
        let parts = Self::split(path);
        for i in 1..=parts.len() {
            let so_far = parts[..i].join("/");
            if !self.exists(&so_far) {
                self.mkdir(&so_far)?;
            }
        }
        Ok(())
    }

    /// Block `n` holds `bytes` (at most a block), then zeros.
    fn put_block(&mut self, n: usize, bytes: &[u8]) {
        self.data[n * BLOCK..(n + 1) * BLOCK].fill(0);
        self.data[n * BLOCK..n * BLOCK + bytes.len()].copy_from_slice(bytes);
    }

    /// `content` in the blocks `blocks`, a block's worth each.
    fn put_data(&mut self, blocks: &[usize], content: &[u8]) {
        for (&block, chunk) in blocks.iter().zip(content.chunks(BLOCK)) {
            self.put_block(block, chunk);
        }
    }

    /// An index block: the low bytes of the block numbers, then the high bytes.
    fn put_index(&mut self, index: usize, blocks: &[usize]) {
        self.put_block(index, &[]);
        for (i, &b) in blocks.iter().enumerate() {
            self.data[index * BLOCK + i] = b as u8;
            self.data[index * BLOCK + PER_INDEX + i] = (b >> 8) as u8;
        }
    }

    /// Add a file at `path` (`NAME`, or `DIR/NAME`).
    pub fn add(
        &mut self,
        path: &str,
        content: &[u8],
        file_type: u8,
        aux: u16,
    ) -> Result<(), DiskError> {
        let mut parts = Self::split(path);
        let name = parts
            .pop()
            .ok_or_else(|| DiskError::Name(path.to_string()))?;
        let name = prodos_name(&name)?;
        let dir = self.directory(&parts)?;
        if self.exists(path) {
            return Err(DiskError::Exists(path.to_string()));
        }
        if content.len() > MAX_FILE {
            return Err(DiskError::TooBig(name));
        }
        let data_blocks = content.len().div_ceil(BLOCK).max(1);
        let saved = self.data.clone();
        let result = (|| {
            let (storage, key, used) = if data_blocks == 1 {
                let key = self.allocate(1)?[0];
                self.put_block(key, content);
                (1, key, 1)
            } else if content.len() <= SAPLING {
                let blocks = self.allocate(data_blocks + 1)?;
                let key = blocks[0];
                self.put_data(&blocks[1..], content);
                self.put_index(key, &blocks[1..]);
                (2, key, data_blocks + 1)
            } else {
                // A tree: the master index block points to index blocks, which point to data.
                let indexes = data_blocks.div_ceil(PER_INDEX);
                let blocks = self.allocate(1 + indexes + data_blocks)?;
                let (master, rest) = blocks.split_first().expect("a master block");
                let (index_blocks, data) = rest.split_at(indexes);
                self.put_data(data, content);
                for (index, chunk) in index_blocks.iter().zip(data.chunks(PER_INDEX)) {
                    self.put_index(*index, chunk);
                }
                self.put_index(*master, index_blocks);
                (3, *master, blocks.len())
            };
            self.enter(
                dir,
                &name,
                storage,
                file_type,
                key,
                used,
                content.len(),
                aux,
            )
        })();
        if let Err(e) = result {
            // (A failed add leaves the disk as it was.)
            self.data = saved;
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_upper_case_and_checked() {
        assert_eq!(prodos_name("icons").unwrap(), "ICONS");
        assert_eq!(prodos_name("a.b1").unwrap(), "A.B1");
        for bad in ["", "1abc", "a b", "a_b", "abcdefghijklmnop"] {
            assert!(prodos_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_blank_volume_has_a_header_and_a_bitmap() {
        let v = Volume::blank(1600, "my game").unwrap();
        assert_eq!(v.name(), "MY.GAME");
        assert!(v.list("").unwrap().is_empty());
        assert!(!v.is_free(0) && !v.is_free(6) && v.is_free(100));
        assert!(Volume::blank(10, "x").is_err());
    }
}
