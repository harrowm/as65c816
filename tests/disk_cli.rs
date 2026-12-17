//! `as65c816 disk` from the command line: a program on a disk with its icon.

use std::fs;

use assert_cmd::Command;

fn run(args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("as65c816").unwrap().args(args).assert()
}

#[test]
fn a_program_goes_on_a_disk_with_the_default_icon() {
    let dir = std::env::temp_dir().join(format!("as65c816-disk-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (po, s16) = (dir.join("g.po"), dir.join("game.s16"));
    fs::write(&s16, b"omf").unwrap();
    let (po, s16) = (po.to_str().unwrap(), s16.to_str().unwrap());
    run(&["disk", "new", po, "--name", "game"]).success();
    run(&["disk", "add", po, &format!("game:{s16}")]).success();
    let root = run(&["disk", "ls", po]).success();
    let root = String::from_utf8_lossy(&root.get_output().stdout).into_owned();
    assert!(root.contains("GAME") && root.contains("$B3"), "{root}");
    assert!(root.contains("ICONS") && root.contains("DIR"), "{root}");
    let icons = run(&["disk", "ls", po, "ICONS"]).success();
    assert!(String::from_utf8_lossy(&icons.get_output().stdout).contains("$CA"));
    // A second program, without an icon, and a file of its own type (`B3` is hexadecimal).
    run(&["disk", "add", po, &format!("PLAIN:{s16}:B3"), "--no-icon"]).success();
    run(&["disk", "add", po, &format!("data:{s16}:6:$4000")]).success();
    let all = run(&["disk", "ls", po]).success();
    let all = String::from_utf8_lossy(&all.get_output().stdout).into_owned();
    assert!(all.contains("DATA") && all.contains("$4000"), "{all}");
    let icons = run(&["disk", "ls", po, "ICONS"]).success();
    assert!(!String::from_utf8_lossy(&icons.get_output().stdout).contains("PLAIN"));
    // Mistakes are errors.
    run(&["disk", "add", po, &format!("x:{s16}:zz")]).failure();
    run(&["disk", "add", po, "x"]).failure();
    run(&["disk", "mkdir", po, "A/B"]).failure();
    run(&["disk", "mkdir", po, "a"]).success();
    run(&["disk", "mkdir", po, "a/b"]).success();
    // A copy of a disk to add to.
    let copy = dir.join("copy.po");
    run(&["disk", "new", copy.to_str().unwrap(), "--from", po]).success();
    run(&["disk", "ls", copy.to_str().unwrap(), "a"]).success();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_over_128_kb_goes_on_a_disk_as_a_tree_file() {
    let dir = std::env::temp_dir().join(format!("as65c816-disk-big-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (po, s16) = (dir.join("g.po"), dir.join("game.s16"));
    fs::write(&s16, vec![0x5A; 143 * 1024]).unwrap();
    let (po, s16) = (po.to_str().unwrap(), s16.to_str().unwrap());
    run(&["disk", "new", po, "--name", "game"]).success();
    run(&["disk", "add", po, &format!("game:{s16}")]).success();
    let root = run(&["disk", "ls", po]).success();
    let root = String::from_utf8_lossy(&root.get_output().stdout).into_owned();
    // 143 KB is 286 data blocks, 2 index blocks and the master.
    assert!(
        root.contains("146432 bytes") && root.contains("289 blocks"),
        "{root}"
    );
    let _ = fs::remove_dir_all(&dir);
}
