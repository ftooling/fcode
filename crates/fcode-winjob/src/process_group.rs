// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Safe Unix process-group teardown through the kernel `kill` syscall.

use std::io;

use rustix::process::{Pid, Signal};

/// Send `SIGKILL` to the process group led by `pid`.
///
/// Pid 0 (the current process group), pid 1 (init, which the kernel treats as
/// every process), and values that do not fit a positive `pid_t` are refused.
/// A missing process group is treated as success because it is already gone.
///
/// # Errors
///
/// Returns an error for a refused pid or any other failure from `kill`.
pub fn kill_process_group(pid: u32) -> io::Result<()> {
    let raw = i32::try_from(pid)
        .ok()
        .filter(|raw| *raw > 1)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing unsafe process group id {pid}"),
            )
        })?;
    let pid = Pid::from_raw(raw).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing unsafe process group id {pid}"),
        )
    })?;
    match rustix::process::kill_process_group(pid, Signal::KILL) {
        Ok(()) => Ok(()),
        Err(errno) if errno == rustix::io::Errno::SRCH => Ok(()),
        Err(errno) => Err(io::Error::from(errno)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::kill_process_group;
    use rustix::process::{Pid, test_kill_process};

    struct GroupChild(Option<Child>);

    impl GroupChild {
        fn spawn(mut command: Command) -> Self {
            command.process_group(0);
            Self(Some(command.spawn().expect("spawn child")))
        }

        fn id(&self) -> u32 {
            self.0.as_ref().expect("child handle").id()
        }

        fn wait(&mut self) -> std::process::ExitStatus {
            self.0
                .take()
                .expect("child handle")
                .wait()
                .expect("wait child")
        }
    }

    impl Drop for GroupChild {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = kill_process_group(child.id());
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    fn assert_alive(pid: u32) {
        let pid = Pid::from_raw(i32::try_from(pid).expect("pid fits")).expect("nonzero pid");
        test_kill_process(pid).expect("process should be alive");
    }

    #[test]
    fn kills_child_group_including_grandchild() {
        let mut target = GroupChild::spawn({
            let mut command = Command::new("sh");
            command
                .args(["-c", "sleep 30 & printf '%s\\n' \"$!\"; wait"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            command
        });
        let target_pid = target.id();
        let mut stdout = BufReader::new(
            target
                .0
                .as_mut()
                .and_then(|child| child.stdout.take())
                .expect("target stdout"),
        );
        let mut line = String::new();
        stdout.read_line(&mut line).expect("read grandchild pid");
        let grandchild_pid: u32 = line.trim().parse().expect("grandchild pid");
        assert_ne!(grandchild_pid, target_pid);
        assert_alive(grandchild_pid);

        kill_process_group(target_pid).expect("kill target group");
        let status = target.wait();
        assert_eq!(status.signal(), Some(9));

        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut rest = Vec::new();
            let _ = stdout.read_to_end(&mut rest);
            let _ = tx.send(rest);
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("grandchild should be gone and release the stdout pipe");
        reader.join().expect("reader thread");
    }

    #[test]
    fn spares_process_in_another_group() {
        let mut target = GroupChild::spawn({
            let mut command = Command::new("sleep");
            command
                .arg("30")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            command
        });
        let mut unrelated = GroupChild::spawn({
            let mut command = Command::new("sleep");
            command
                .arg("30")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            command
        });
        let target_pid = target.id();
        let unrelated_pid = unrelated.id();
        assert_ne!(target_pid, unrelated_pid);

        kill_process_group(target_pid).expect("kill target group");
        let status = target.wait();
        assert_eq!(status.signal(), Some(9));

        assert_alive(unrelated_pid);
        assert!(
            unrelated
                .0
                .as_mut()
                .expect("unrelated handle")
                .try_wait()
                .expect("try_wait unrelated")
                .is_none(),
            "unrelated process must still be running"
        );
    }

    #[test]
    fn refuses_pid_zero_one_and_unrepresentable_values() {
        for pid in [0, 1, i32::MAX as u32 + 1, u32::MAX] {
            let error = kill_process_group(pid).expect_err("unsafe pid must be refused");
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "pid {pid}");
        }
    }
}
