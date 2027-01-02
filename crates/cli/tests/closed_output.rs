//! Writing to a pipe nobody reads (`meshfox … | head`) is not a crash.

use std::process::{Command, Stdio};

#[test]
fn a_closed_stdout_ends_the_command_without_a_panic() {
    // The reading end is gone before the command starts, so its first write
    // fails however little it prints.
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_meshfox"))
        .arg("--agent-help")
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .expect("run meshfox");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr, "", "status: {}", output.status);
    assert_eq!(output.status.code(), Some(141));
}
