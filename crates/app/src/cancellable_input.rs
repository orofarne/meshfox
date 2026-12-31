//! Terminal line input that another thread can give up on: a run waiting on a
//! `form` must drop its question when the form is answered somewhere else, and
//! a plain blocking `read_line` cannot be interrupted.

use std::io;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};

/// How often a waiting read looks at the cancel flag.
const POLL_MS: libc::c_int = 100;

/// Waits for a typed line. `Interrupted` once `cancel` is set; what was typed
/// but not entered is thrown away so it can't leak into the next question.
fn wait_for_line(cancel: &AtomicBool) -> io::Result<()> {
    let fd = io::stdin().as_raw_fd();
    loop {
        if cancel.load(Ordering::SeqCst) {
            // SAFETY: flushing the input queue of our own stdin.
            unsafe { libc::tcflush(fd, libc::TCIFLUSH) };
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut poll = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid `pollfd`, and a count of one.
        match unsafe { libc::poll(&mut poll, 1, POLL_MS) } {
            0 => {}
            n if n > 0 => return Ok(()),
            _ => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
}

/// One line without its line ending. The end of input is an error: there is
/// nobody left to answer.
pub fn read_line(cancel: &AtomicBool) -> io::Result<String> {
    wait_for_line(cancel)?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// Puts the terminal's settings back when dropped.
struct Restore(libc::c_int, libc::termios);

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: restoring what `tcgetattr` returned for this descriptor.
        unsafe { libc::tcsetattr(self.0, libc::TCSANOW, &self.1) };
    }
}

/// [`read_line`] without echoing what is typed. Echo is off for the whole
/// wait, not only for the read, so nothing typed meanwhile shows up.
pub fn read_hidden_line(prompt: &str, cancel: &AtomicBool) -> io::Result<String> {
    let fd = io::stdin().as_raw_fd();
    // SAFETY: `termios` is plain data that `tcgetattr` fills in.
    let mut settings: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: a valid descriptor and a valid out-pointer.
    if unsafe { libc::tcgetattr(fd, &mut settings) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let restore = Restore(fd, settings);
    settings.c_lflag &= !libc::ECHO;
    settings.c_lflag |= libc::ECHONL;
    // SAFETY: a valid descriptor and settings derived from its own.
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &settings) } != 0 {
        return Err(io::Error::last_os_error());
    }
    eprint!("{prompt}");
    let line = read_line(cancel);
    drop(restore);
    line
}
