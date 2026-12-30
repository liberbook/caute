//! Ending a program together with everything it started. std can put a child
//! into a process group of its own, but not signal the group, nor wait for
//! the child without giving its process id back to the system.

use std::io;

/// Ends every process of the group `leader` leads (`SIGKILL`). A group
/// without processes is not an error.
///
/// Call it only while the leader was not yet waited for: until then its id
/// belongs to it, even after it ended, and the signal cannot reach others.
pub fn kill_group(leader: u32) -> io::Result<()> {
    // 0 and 1 mean "my own group" and "everyone" to `kill` once negated.
    let group = libc::pid_t::try_from(leader).ok().filter(|group| *group > 1).ok_or(io::ErrorKind::InvalidInput)?;
    // SAFETY: `kill` takes two numbers and touches no memory of ours.
    if unsafe { libc::kill(-group, libc::SIGKILL) } == 0 {
        return Ok(());
    }
    match io::Error::last_os_error() {
        error if error.raw_os_error() == Some(libc::ESRCH) => Ok(()),
        error => Err(error),
    }
}

/// Sleeps until the child `pid` of this process has ended, and leaves it to
/// be waited for (so its id stays taken; see [`kill_group`]).
pub fn wait_exited(pid: u32) -> io::Result<()> {
    loop {
        // SAFETY: `siginfo_t` is plain data, for which all zeroes is a value.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is valid and writable for the length of the call.
        if unsafe { libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Command;

    use super::*;

    #[test]
    fn a_killed_group_can_still_be_waited_for() {
        let mut child = Command::new("sleep").arg("60").process_group(0).spawn().unwrap();
        kill_group(child.id()).unwrap();
        wait_exited(child.id()).unwrap();
        // Ended, not reaped: signalling the group again is still safe.
        kill_group(child.id()).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
        assert!(wait_exited(child.id()).is_err(), "it is no child any more");
    }

    #[test]
    fn ids_with_another_meaning_are_refused() {
        for id in [0, 1, u32::MAX] {
            assert_eq!(kill_group(id).unwrap_err().kind(), io::ErrorKind::InvalidInput, "{id}");
        }
    }
}
