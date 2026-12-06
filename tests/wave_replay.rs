use std::process::Command;

#[test]
fn wave_replay_describes_its_three_comparison_arms() {
    let output = Command::new(env!("CARGO_BIN_EXE_devtool"))
        .args(["wave-replay", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    for arm in ["direct", "cold", "warmed", "--fmm-library", "--quadtree"] {
        assert!(help.contains(arm));
    }
}
