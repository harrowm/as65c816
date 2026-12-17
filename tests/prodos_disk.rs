//! The disk image is read back the way GS/OS reads it: the volume header, the folder entry in its
//! parent, the folder's own header with its parent pointer, the file entries and the icon file.
//! (Issue #17: a folder stored in lower case, a wrong entry count or parent pointer each make the
//! Finder ignore the `Icons` folder.)

use as65c816::icon::icon_file;
use as65c816::prodos::Volume;

const BLOCK: usize = 512;

fn w(image: &[u8], at: usize) -> usize {
    usize::from(image[at]) | usize::from(image[at + 1]) << 8
}

/// The name in a directory entry or header.
fn name(image: &[u8], at: usize) -> String {
    let len = usize::from(image[at] & 15);
    String::from_utf8(image[at + 1..at + 1 + len].to_vec()).unwrap()
}

/// The (offset of the) entry called `wanted` in the directory with key block `key`.
fn find(image: &[u8], key: usize, wanted: &str) -> Option<usize> {
    let mut block = key;
    while block != 0 {
        for slot in 0..13 {
            if block == key && slot == 0 {
                continue;
            }
            let at = block * BLOCK + 4 + slot * 0x27;
            if image[at] >> 4 != 0 && name(image, at) == wanted {
                return Some(at);
            }
        }
        block = w(image, block * BLOCK + 2);
    }
    None
}

fn disk_with_a_program() -> Volume {
    let mut v = Volume::blank(1600, "game").unwrap();
    v.add("game", b"program", 0xB3, 0).unwrap();
    v.mkdir_all("icons").unwrap();
    v.add("icons/game", &icon_file("GAME", 0xB3, 0), 0xCA, 0)
        .unwrap();
    v
}

#[test]
fn names_are_stored_in_upper_case() {
    let v = disk_with_a_program();
    let image = v.bytes();
    assert_eq!(name(image, 2 * BLOCK + 4), "GAME"); // the volume
    assert!(find(image, 2, "ICONS").is_some());
    assert!(find(image, 2, "icons").is_none());
    assert!(find(image, 2, "GAME").is_some());
}

#[test]
fn the_folder_entry_and_header_point_at_each_other() {
    let v = disk_with_a_program();
    let image = v.bytes();
    let entry = find(image, 2, "ICONS").unwrap();
    assert_eq!(image[entry] >> 4, 0xD, "a folder entry");
    assert_eq!(image[entry + 0x10], 0x0F, "file type DIR");
    let key = w(image, entry + 0x11);
    assert_eq!(w(image, entry + 0x13), 1, "blocks used");
    assert_eq!(w(image, entry + 0x25), 2, "the volume directory holds it");
    // The folder's header.
    let header = key * BLOCK + 4;
    assert_eq!(image[header] >> 4, 0xE);
    assert_eq!(name(image, header), "ICONS");
    assert_eq!(image[header + 0x10], 0x76, "reserved");
    assert_eq!(image[header + 0x1E], 0xE3, "access");
    assert_eq!(image[header + 0x1F], 0x27, "entry length");
    assert_eq!(image[header + 0x20], 13, "entries per block");
    assert_eq!(w(image, header + 0x21), 1, "one file in it");
    // The parent pointer: the block with the entry, and the entry's number in it (from 1).
    let block = entry / BLOCK;
    assert_eq!(w(image, header + 0x23), block);
    assert_eq!(
        usize::from(image[header + 0x25]),
        (entry % BLOCK - 4) / 0x27 + 1
    );
    assert_eq!(image[header + 0x26], 0x27, "the parent's entry length");
}

#[test]
fn the_counts_and_the_bitmap_are_right() {
    let v = disk_with_a_program();
    let image = v.bytes();
    // The volume directory holds the program and the folder.
    assert_eq!(w(image, 2 * BLOCK + 4 + 0x21), 2);
    // Every block a file or folder uses is marked used in the bitmap.
    let used = |n: usize| image[6 * BLOCK + n / 8] & (0x80 >> (n % 8)) == 0;
    let program = find(image, 2, "GAME").unwrap();
    assert!(used(w(image, program + 0x11)));
    let folder = find(image, 2, "ICONS").unwrap();
    assert!(used(w(image, folder + 0x11)));
    assert!(!used(1500));
}

#[test]
fn the_icon_is_a_type_ca_file_that_matches_the_program() {
    let v = disk_with_a_program();
    let image = v.bytes();
    let folder = find(image, 2, "ICONS").unwrap();
    let icon = find(image, w(image, folder + 0x11), "GAME").unwrap();
    assert_eq!(image[icon + 0x10], 0xCA);
    assert_eq!(w(image, icon + 0x25), w(image, folder + 0x11), "its folder");
    let key = w(image, icon + 0x11);
    let size = w(image, icon + 0x15);
    let expected = icon_file("GAME", 0xB3, 0);
    assert_eq!(size, expected.len());
    // (A file of three blocks or more has an index block; read the data blocks from it.)
    let mut data = Vec::new();
    if image[icon] >> 4 == 2 {
        for i in 0..size.div_ceil(BLOCK) {
            let b = usize::from(image[key * BLOCK + i])
                | usize::from(image[key * BLOCK + 256 + i]) << 8;
            data.extend_from_slice(&image[b * BLOCK..(b + 1) * BLOCK]);
        }
    } else {
        data.extend_from_slice(&image[key * BLOCK..(key + 1) * BLOCK]);
    }
    data.truncate(size);
    assert_eq!(data, expected);
    // The record names the file, its type, and its path in any volume.
    assert_eq!(&data[26 + 3..26 + 3 + 6], b"*:GAME");
    let record = 26 + 2;
    assert_eq!(&data[record + 64..record + 68], b"\x04GAM");
    assert_eq!(w(&data, record + 64 + 16), 0xB3);
}

#[test]
fn what_cannot_be_written_is_refused_and_leaves_the_disk_alone() {
    let mut v = Volume::blank(280, "x").unwrap();
    assert!(v.add("1bad", b"", 6, 0).is_err());
    assert!(v.add("no/dir/file", b"", 6, 0).is_err());
    v.add("a", b"", 6, 0).unwrap();
    assert!(
        v.add("A", b"", 6, 0).is_err(),
        "the same name in lower case"
    );
    assert!(v.mkdir("a").is_err());
    // The disk fills up: 280 blocks are 140 KB, and a second 100 KB file does not fit.
    v.add("big", &vec![0; 100 * 1024], 6, 0).unwrap();
    let before = v.bytes().to_vec();
    assert!(v.add("big2", &vec![0; 100 * 1024], 6, 0).is_err());
    assert_eq!(v.bytes(), before.as_slice());
    // A subdirectory holds 12 entries in its key block.
    v.mkdir("d").unwrap();
    for i in 0..12 {
        v.add(&format!("d/f{i}"), b"", 6, 0).unwrap();
    }
    assert!(v.add("d/f12", b"", 6, 0).is_err());
}

#[test]
fn a_disk_read_back_lists_the_same_things() {
    let v = disk_with_a_program();
    let again = Volume::open(v.bytes().to_vec()).unwrap();
    let root = again.list("").unwrap();
    assert_eq!(
        root.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["GAME", "ICONS"]
    );
    let icons = again.list("/icons").unwrap();
    assert_eq!(icons.len(), 1);
    assert_eq!(icons[0].file_type, 0xCA);
    assert!(again.list("nothing").is_err());
    assert!(again.list("game").is_err(), "a file is not a folder");
    assert!(Volume::open(vec![0; 300 * BLOCK]).is_err());
}

/// The block number at `i` of an index block (low bytes, then high bytes).
fn pointer(image: &[u8], index: usize, i: usize) -> usize {
    usize::from(image[index * BLOCK + i]) | usize::from(image[index * BLOCK + 256 + i]) << 8
}

/// A file read the way ProDOS reads it, from its directory entry at `entry`: the storage type
/// says how the key block is used (data, an index of data, or an index of indexes), and the end
/// of file says how much of the last block counts.
fn read_file(image: &[u8], entry: usize) -> Vec<u8> {
    let storage = image[entry] >> 4;
    let key = w(image, entry + 0x11);
    let size = w(image, entry + 0x15) | usize::from(image[entry + 0x17]) << 16;
    let mut data = Vec::new();
    match storage {
        1 => data.extend_from_slice(&image[key * BLOCK..(key + 1) * BLOCK]),
        2 | 3 => {
            let indexes: Vec<usize> = if storage == 2 {
                vec![key]
            } else {
                (0..128).map(|i| pointer(image, key, i)).collect()
            };
            for index in indexes {
                for i in 0..256 {
                    if data.len() >= size {
                        break;
                    }
                    let b = pointer(image, index, i);
                    data.extend_from_slice(&image[b * BLOCK..(b + 1) * BLOCK]);
                }
            }
        }
        other => panic!("storage type {other}"),
    }
    data.truncate(size);
    data
}

/// Bytes that differ from one block to the next and from one file size to another.
fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31) ^ (i >> 9) ^ (i >> 17)) as u8)
        .collect()
}

#[test]
fn a_file_over_128_kb_is_a_tree_that_reads_back_whole() {
    // The sizes either side of each boundary: one block, 256 blocks (the largest sapling),
    // one byte more (the smallest tree), the 143 KB of the report, and a few indexes' worth.
    for len in [512, 513, 131_072, 131_073, 143 * 1024, 700_000, 3_000_000] {
        let mut v = Volume::blank(20_000, "t").unwrap();
        let content = pattern(len);
        v.add("big", &content, 0xB3, 0).unwrap();
        let image = v.bytes();
        let entry = find(image, 2, "BIG").unwrap();
        let storage = image[entry] >> 4;
        let data = len.div_ceil(BLOCK);
        let expected = match len {
            0..=512 => 1,
            513..=131_072 => 2,
            _ => 3,
        };
        assert_eq!(storage, expected, "{len} bytes");
        assert_eq!(read_file(image, entry), content, "{len} bytes");
        // Blocks used: the data, its index blocks and (for a tree) the master.
        let used = match storage {
            1 => 1,
            2 => data + 1,
            _ => data + data.div_ceil(256) + 1,
        };
        assert_eq!(w(image, entry + 0x13), used, "{len} bytes: blocks used");
        let listed = &v.list("").unwrap()[0];
        assert_eq!((listed.size, listed.blocks), (len, used));
        // A second file of the same size lands on blocks of its own, and both read back.
        v.add("two", &content, 0xB3, 0).unwrap();
        let image = v.bytes();
        assert_eq!(read_file(image, find(image, 2, "BIG").unwrap()), content);
        assert_eq!(read_file(image, find(image, 2, "TWO").unwrap()), content);
    }
}

#[test]
fn the_largest_file_is_16_mb_less_a_byte() {
    let mut v = Volume::blank(65535, "t").unwrap();
    let content = vec![7u8; 0xFF_FFFF];
    v.add("max", &content, 6, 0).unwrap();
    let image = v.bytes();
    let entry = find(image, 2, "MAX").unwrap();
    assert_eq!(image[entry] >> 4, 3);
    assert_eq!(read_file(image, entry), content);
    let mut v = Volume::blank(65535, "t").unwrap();
    assert!(v.add("max", &vec![7u8; 0x100_0000], 6, 0).is_err());
}

#[test]
fn a_tree_that_does_not_fit_leaves_the_disk_alone() {
    let mut v = Volume::blank(1600, "t").unwrap();
    let before = v.bytes().to_vec();
    assert!(v.add("big", &pattern(900 * 1024), 6, 0).is_err());
    assert_eq!(v.bytes(), before.as_slice());
    v.add("fits", &pattern(700 * 1024), 6, 0).unwrap();
}
