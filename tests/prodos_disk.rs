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
