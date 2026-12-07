use assert_cmd::Command;

fn as65c816() -> Command {
    Command::cargo_bin("as65c816").unwrap()
}

#[test]
fn reports_its_version() {
    let out = as65c816().arg("--version").assert().success();
    let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
}

#[test]
fn build_is_not_implemented_yet() {
    as65c816().args(["build", "x.s"]).assert().code(2);
}
