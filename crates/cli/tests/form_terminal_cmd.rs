//! A `form` step asked in the terminal by `meshfox run`, driven through a pty:
//! only what is typed counts, and the question goes away when the form is
//! answered from somewhere else.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};

const CANVAS: &str = concat!(
    "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
    "<!-- meshfox:var name=\"TARGET\" default=\"dev\" -->\n",
    "<!-- meshfox:var name=\"TOKEN\" secret -->\n\n",
    "```form name=\"f\" send=\"Go\"\nfield var=\"TARGET\"\n```\n\n",
    "```form name=\"s\" send=\"Go\"\nfield var=\"TOKEN\"\n```\n\n",
    "```bash name=\"show\" env=\"$TARGET\" deps=\"f\"\necho \"TARGET=$TARGET\"\n```\n\n",
    "```bash name=\"token\" env=\"$TOKEN\" deps=\"s\"\necho \"LENGTH=${#TOKEN}\"\n```\n",
);

struct Project {
    dir: PathBuf,
}

impl Project {
    fn new() -> Self {
        #[cfg(target_os = "macos")]
        {
            static SIGN_ONCE: std::sync::Once = std::sync::Once::new();
            SIGN_ONCE.call_once(|| {
                let status = Command::new("codesign")
                    .args(["--force", "-s", "-", env!("CARGO_BIN_EXE_meshfox")])
                    .status()
                    .expect("run codesign");
                assert!(status.success(), "codesign failed");
            });
        }
        let dir = std::env::temp_dir().join(format!("mf-form-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::write(dir.join("doc.canvas.md"), CANVAS).unwrap();
        Project {
            dir: dir.canonicalize().unwrap(),
        }
    }

    fn canvas(&self) -> PathBuf {
        self.dir.join("doc.canvas.md")
    }

    /// `meshfox <canvas> <args>` to completion, outside any terminal.
    fn meshfox(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_meshfox"))
            .arg(self.canvas())
            .args(args)
            .env("HOME", self.dir.join("home"))
            .env("MESHFOX_SERVER_SOCKET", "")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The same command in a pty. With `then_stty`, a shell prints the
    /// terminal's settings once meshfox is gone.
    fn terminal(&self, args: &[&str], then_stty: bool) -> Terminal {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 40,
                cols: 200,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");
        let mut cmd = if then_stty {
            let mut cmd = CommandBuilder::new("sh");
            cmd.args(["-c", "trap : INT; \"$0\" \"$@\"; stty -a; echo END"]);
            cmd.arg(env!("CARGO_BIN_EXE_meshfox"));
            cmd
        } else {
            CommandBuilder::new(env!("CARGO_BIN_EXE_meshfox"))
        };
        cmd.arg(self.canvas());
        cmd.args(args);
        cmd.env("HOME", self.dir.join("home"));
        cmd.env("MESHFOX_SERVER_SOCKET", "");
        let child = pair.slave.spawn_command(cmd).expect("spawn meshfox");
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        // Read on a thread so a question that never goes away fails the test
        // instead of hanging it.
        let (tx, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Terminal {
            child,
            writer,
            output,
            seen: String::new(),
            _master: pair.master,
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Terminal {
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    output: mpsc::Receiver<Vec<u8>>,
    seen: String,
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

impl Terminal {
    /// Waits for `needle`, returning the output up to and including it.
    fn read_until(&mut self, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !self.seen.contains(needle) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.output.recv_timeout(left) {
                Ok(bytes) => self.seen.push_str(&String::from_utf8_lossy(&bytes)),
                Err(_) => panic!("never saw {needle:?}; output so far:\n{}", self.seen),
            }
        }
        let rest = self
            .seen
            .split_off(self.seen.find(needle).unwrap() + needle.len());
        std::mem::replace(&mut self.seen, rest)
    }

    fn send(&mut self, text: &str) {
        self.writer.write_all(text.as_bytes()).unwrap();
        self.writer.flush().unwrap();
    }

    fn finish(mut self) {
        let status = self.child.wait().expect("meshfox exits");
        assert!(status.success(), "run failed: {status:?}");
    }
}

/// Runs `show`, answering the form with `typed` (empty: just Enter).
fn run_show(project: &Project, extra: &[&str], typed: &str, expect: &str) {
    let mut args = vec!["run"];
    args.extend(extra);
    args.push("show");
    let mut term = project.terminal(&args, false);
    term.read_until("[c] Cancel: ");
    term.send("\r");
    term.read_until("]: ");
    term.send(&format!("{typed}\r"));
    term.read_until(&format!("TARGET={expect}\r\n"));
    term.finish();
}

#[test]
fn enter_keeps_the_runs_value_without_remembering_it() {
    let project = Project::new();
    run_show(&project, &["--var", "TARGET=once"], "", "once");
    run_show(&project, &[], "", "dev");
}

#[test]
fn a_typed_value_is_remembered_even_when_it_is_the_current_one() {
    let project = Project::new();
    run_show(&project, &["--var", "TARGET=once"], "once", "once");
    run_show(&project, &[], "", "once");
}

#[test]
fn a_form_sent_elsewhere_closes_the_terminals_question() {
    let project = Project::new();
    // Both at the "send or cancel" question and in the middle of a field.
    for (value, in_field) in [("first", false), ("second", true)] {
        let mut term = project.terminal(&["run", "show"], false);
        term.read_until("[c] Cancel: ");
        if in_field {
            term.send("\r");
            term.read_until("]: ");
            // Typed but not entered: must not be sent.
            term.send("half");
        }
        project.meshfox(&[
            "form",
            "submit",
            "root",
            "f",
            "--set",
            &format!("TARGET={value}"),
        ]);
        term.read_until("form root/f was sent from elsewhere");
        term.read_until(&format!("TARGET={value}\r\n"));
        term.finish();
        run_show(&project, &[], "", value);
    }
}

#[test]
fn a_typed_secret_is_not_echoed_and_enter_keeps_it() {
    let project = Project::new();
    for (typed, length) in [("", "3"), ("hunter2", "7")] {
        let mut term = project.terminal(&["run", "--var", "TOKEN=abc", "token"], false);
        term.read_until("[c] Cancel: ");
        term.send("\r");
        term.read_until("TOKEN: ");
        term.send(&format!("{typed}\r"));
        let output = term.read_until(&format!("LENGTH={length}\r\n"));
        assert!(!output.contains("hunter2"), "secret echoed:\n{output}");
        term.finish();
    }
}

#[test]
fn echo_is_back_after_a_secret_question_is_dropped() {
    let project = Project::new();
    for interrupt in [false, true] {
        let mut term = project.terminal(&["run", "token"], true);
        term.read_until("[c] Cancel: ");
        term.send("\r");
        term.read_until("TOKEN: ");
        if interrupt {
            term.send("\x03");
        } else {
            project.meshfox(&["form", "submit", "root", "s", "--set", "TOKEN=abc"]);
        }
        let output = term.read_until("END\r\n");
        let echo = output
            .split_whitespace()
            .any(|word| word.trim_end_matches(';') == "echo");
        assert!(echo, "echo was left off:\n{output}");
        term.finish();
    }
}

#[test]
fn ctrl_c_at_a_form_stops_the_run_at_once() {
    let project = Project::new();
    let mut term = project.terminal(&["run", "show"], false);
    term.read_until("[c] Cancel: ");
    let pressed = Instant::now();
    term.send("\x03");
    let status = term.child.wait().expect("meshfox exits");
    assert_eq!(status.exit_code(), 130, "{status:?}");
    assert!(
        pressed.elapsed() < Duration::from_secs(4),
        "waited for a run nothing was going to end: {:?}",
        pressed.elapsed()
    );
}

#[test]
fn ctrl_c_at_any_question_exits_130() {
    let canvas = concat!(
        "<!-- meshfox:canvas -->\n# Root\n<!-- meshfox:node id=\"root\" -->\n\n",
        "<!-- meshfox:var name=\"PLAIN\" prompt=\"ASK\" -->\n",
        "<!-- meshfox:var name=\"HIDDEN\" prompt=\"ASK\" secret -->\n\n",
        "```bash name=\"plain\" env=\"$PLAIN\"\ntrue\n```\n\n",
        "```bash name=\"hidden\" env=\"$HIDDEN\"\ntrue\n```\n\n",
        "```bash name=\"gated\" confirm\ntrue\n```\n",
    );
    for (args, question) in [
        (&["run", "plain"][..], "ASK: "),
        (&["run", "hidden"], "ASK: "),
        (&["run", "gated"], "]"),
        (&["configure"], "ASK"),
    ] {
        let project = Project::new();
        std::fs::write(project.canvas(), canvas).unwrap();
        let mut term = project.terminal(args, false);
        term.read_until(question);
        // Let the hidden input take over the terminal before the key.
        std::thread::sleep(Duration::from_millis(300));
        term.send("\x03");
        let status = term.child.wait().expect("meshfox exits");
        assert_eq!(status.exit_code(), 130, "{args:?}: {status:?}");
    }
}
