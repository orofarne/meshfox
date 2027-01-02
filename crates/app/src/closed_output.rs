//! A reader that stops listening (`meshfox logs --list | head`) ends the
//! command quietly. Rust ignores `SIGPIPE`, so `println!` into a closed pipe
//! panics; restoring the signal would also kill a worker that writes to a
//! socket its client has left, so only this one panic is handled.

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};

/// What a shell reports for a program ended by `SIGPIPE`.
const EXIT_CODE: i32 = 141;

/// Runs `command`; if it panicked because stdout or stderr was closed, exits
/// without the panic message. The stack is unwound first, so the command's
/// own cleanup runs. Any other panic is left as it was.
pub(crate) fn exit_quietly_on_closed_output(command: impl FnOnce()) {
    let report = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if !is_closed_output(info.payload()) {
            report(info);
        }
    }));
    if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(command)) {
        if is_closed_output(payload.as_ref()) {
            std::process::exit(EXIT_CODE);
        }
        panic::resume_unwind(payload);
    }
}

/// Whether a panic payload is `print!`/`eprint!` failing on a closed pipe.
fn is_closed_output(payload: &(dyn Any + Send)) -> bool {
    payload.downcast_ref::<String>().is_some_and(|message| {
        message.starts_with("failed printing to std")
            // Unix `EPIPE`; Windows `ERROR_NO_DATA` and `ERROR_BROKEN_PIPE`.
            && ["(os error 32)", "(os error 232)", "(os error 109)"]
                .iter()
                .any(|code| message.ends_with(code))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_closed_output_stream_is_recognised() {
        let closed = |message: &str| is_closed_output(&message.to_string());
        assert!(closed(
            "failed printing to stdout: Broken pipe (os error 32)"
        ));
        assert!(closed(
            "failed printing to stderr: Broken pipe (os error 32)"
        ));
        assert!(!closed(
            "failed printing to stdout: No space left on device (os error 28)"
        ));
        assert!(!closed("index out of bounds"));
    }
}
