//! A command `exec` runs, driven by the thread that called the machine: it writes the command's
//! input and reads its output as the pipes allow, and in between sees the command's exit, the
//! call's cancel and the time limit. A command takes no thread besides the caller's.
use crate::runtime::cancel::CancelToken;
use crate::runtime::host::{lock, wait_timeout_while};
use std::collections::BTreeMap;
use std::io::{ErrorKind, PipeReader, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How often a command that prints nothing is looked at: whether it has exited, its call was
/// cancelled, or its time is up.
const TICK: Duration = Duration::from_millis(20);
/// How long a command that is told to stop (SIGTERM) has until it is killed.
pub(super) const GRACE: Duration = Duration::from_secs(5);
/// How long the output of a command that has exited is waited for: a process it left running in
/// the background may keep it open for good.
const LEFTOVER: Duration = Duration::from_secs(2);
/// What a pipe that has room takes without blocking (`PIPE_BUF`).
const PIECE: usize = if cfg!(target_os = "linux") { 4096 } else { 512 };

/// A command for the program `name` with the environment `env` and none of the runtime's own.
///
/// The program is looked up here, on the `PATH` in `env`. Left to `Command`, that search happens
/// in the child after a `fork`, which copies the page tables of the whole runtime and has every
/// thread of it fault its memory in again. A program named by its path starts with `posix_spawn`,
/// which copies nothing.
pub(super) fn program(name: &str, env: &BTreeMap<String, String>) -> Command {
    let path = env.get("PATH").map_or("/bin:/usr/bin", String::as_str);
    let mut command = match find(name, path) {
        Some(file) => Command::new(file),
        None => Command::new(name),
    };
    command.arg0(name).env_clear().envs(env);
    command
}

/// The file that `execvp` runs for `name` on the search path `path`: the first one this process
/// may execute. None if there is none, and also if a relative directory comes before it: that one
/// is meant from where the command starts, so the search is the child's.
fn find(name: &str, path: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(path) {
        if !dir.is_absolute() {
            return None;
        }
        let file = dir.join(name);
        if file.is_file() && may_execute(&file) {
            return Some(file);
        }
    }
    None
}

fn may_execute(file: &Path) -> bool {
    const X_OK: i32 = 1;
    unsafe extern "C" {
        fn access(path: *const std::ffi::c_char, mode: i32) -> i32;
    }
    let Ok(file) = std::ffi::CString::new(file.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `file` is a NUL-terminated string that outlives the call.
    unsafe { access(file.as_ptr(), X_OK) == 0 }
}

/// A command that runs, leading its own process group, so a signal to that group reaches
/// everything it started.
pub(super) struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    /// What it prints: one pipe for its standard output and error, which keep their order.
    output: Option<PipeReader>,
}

/// How a command ended.
pub(super) struct Ended {
    /// Its exit; none if it could not be learned.
    pub status: Option<ExitStatus>,
    /// It was told to stop, because its call was cancelled or its time was up.
    pub stopped: bool,
    /// It was told to stop because its time was up.
    pub timed_out: bool,
    /// Its output, if a process it left in the background still holds it open. Read it to its end
    /// (`drain`): that process would stop at a full pipe, and die at a closed one.
    pub open: Option<PipeReader>,
}

/// Start `command`.
pub(super) fn start(mut command: Command) -> std::io::Result<Running> {
    let (output, printed) = std::io::pipe()?;
    let mut child = command
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(printed.try_clone()?)
        .stderr(printed)
        .spawn()?;
    // `command` holds the writing end of the pipe, and the output ends when nobody does.
    drop(command);
    Ok(Running {
        stdin: child.stdin.take(),
        child,
        output: Some(output),
    })
}

impl Running {
    /// Give the command `input` and hand what it prints to `seen`, until it has exited and its
    /// output has ended. A cancelled `cancel` or a passed `deadline` stops it and all it started, with
    /// `grace` between being told to and being killed.
    pub(super) fn finish(
        mut self,
        mut input: &[u8],
        cancel: &CancelToken,
        deadline: Instant,
        grace: Duration,
        mut seen: impl FnMut(&[u8]),
    ) -> std::io::Result<Ended> {
        let mut buf = [0u8; 64 << 10];
        // Without input, the command's standard input is at its end from the start.
        if input.is_empty() {
            self.stdin = None;
        }
        let (mut stopped, mut timed_out): (Option<Instant>, bool) = (None, false);
        let mut exited: Option<(Option<ExitStatus>, Instant)> = None;
        // Its output ends a moment before it can be waited for.
        let mut pause = Duration::from_micros(50);
        let status = loop {
            if exited.is_none() {
                if let Some(status) = self.child.try_wait()? {
                    // The shell has gone, but what it started may ignore SIGTERM: a stopped command
                    // leaves nothing of its group running.
                    if stopped.is_some() {
                        signal_group(self.child.id(), SIGKILL);
                    }
                    exited = Some((Some(status), Instant::now()));
                } else if stopped.is_some_and(|since| since.elapsed() > grace) {
                    signal_group(self.child.id(), SIGKILL);
                    let _ = self.child.kill();
                    exited = Some((self.child.wait().ok(), Instant::now()));
                } else if stopped.is_none() && (cancel.is_cancelled() || Instant::now() > deadline) {
                    timed_out = !cancel.is_cancelled();
                    stopped = Some(Instant::now());
                    signal_group(self.child.id(), SIGTERM);
                }
            }
            if let Some((status, at)) = exited
                && (self.output.is_none() || at.elapsed() >= LEFTOVER)
            {
                break status;
            }
            if self.output.is_none() && self.stdin.is_none() {
                std::thread::sleep(pause);
                pause = (pause * 2).min(TICK);
                continue;
            }
            let (readable, writable) = ready(
                self.output.as_ref().map(AsRawFd::as_raw_fd),
                self.stdin.as_ref().map(AsRawFd::as_raw_fd),
                TICK,
            );
            if writable && let Some(stdin) = &mut self.stdin {
                match stdin.write(&input[..input.len().min(PIECE)]) {
                    Ok(n) => input = &input[n..],
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    // A command that exits without reading is judged by its exit.
                    Err(_) => input = &[],
                }
                if input.is_empty() {
                    self.stdin = None;
                }
            }
            if readable && let Some(output) = &mut self.output {
                match output.read(&mut buf) {
                    Ok(n) if n > 0 => seen(&buf[..n]),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    _ => self.output = None,
                }
            }
        };
        Ok(Ended {
            status,
            stopped: stopped.is_some(),
            timed_out,
            open: self.output,
        })
    }
}

/// The process group a command leads: itself, and what it started.
///
/// The group's number is the command's pid, and nothing else can get that number before the command
/// has been waited for. It is forgotten in the moment of the wait (`Group::wait`), so a signal reaches
/// this group or nobody.
#[derive(Clone)]
pub(super) struct Group(Arc<(Mutex<Option<u32>>, Condvar)>);

impl Group {
    /// The group of a command started with `process_group(0)`.
    pub(super) fn of(command: &Child) -> Group {
        Group(Arc::new((Mutex::new(Some(command.id())), Condvar::new())))
    }

    /// Wait for the command to exit, once its output has ended: what it left running can be stopped
    /// only until then.
    pub(super) fn wait(&self, command: &mut Child) -> std::io::Result<ExitStatus> {
        let (leader, gone) = &*self.0;
        let mut pause = Duration::from_micros(50);
        loop {
            let mut leader = lock(leader);
            if let Some(ended) = command.try_wait().transpose() {
                *leader = None;
                gone.notify_all();
                return ended;
            }
            drop(leader);
            std::thread::sleep(pause);
            pause = (pause * 2).min(TICK);
        }
    }

    /// Tell the group to stop (SIGTERM), and kill it when its command has not been waited for within
    /// `grace`. Returns once either has happened.
    pub(super) fn stop(&self, grace: Duration) {
        let (leader, gone) = &*self.0;
        let leader = lock(leader);
        if let Some(group) = *leader {
            signal_group(group, SIGTERM);
        }
        let (leader, _) = wait_timeout_while(gone, leader, grace, |leader| leader.is_some());
        if let Some(group) = *leader {
            signal_group(group, SIGKILL);
        }
    }

    /// The same, on a thread of its own: a cancel must not wait, and a run that closes cancels many
    /// calls at once.
    pub(super) fn stop_soon(&self, grace: Duration) {
        let group = self.clone();
        std::thread::spawn(move || group.stop(grace));
    }

    /// Leave the lock as a thread does that panics while it holds it.
    #[cfg(test)]
    pub(super) fn poison(&self) {
        let group = self.clone();
        let _ = std::thread::spawn(move || {
            let _held = lock(&group.0.0);
            panic!("a panic that a test makes");
        })
        .join();
    }
}

const SIGKILL: i32 = 9;
const SIGTERM: i32 = 15;

/// Send `signal` to every process of the group `group`.
fn signal_group(group: u32, signal: i32) {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    // A negative pid names a group, except -1: that is every process there is.
    if let Ok(group @ 2..) = i32::try_from(group) {
        // SAFETY: `kill` takes two numbers and touches no memory of this process.
        unsafe { kill(-group, signal) };
    }
}

/// Read an output that outlives its command to its end, on a thread of its own.
pub(super) fn drain(mut output: PipeReader, mut seen: impl FnMut(&[u8]) + Send + 'static) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 64 << 10];
        loop {
            match output.read(&mut buf) {
                Ok(n) if n > 0 => seen(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                _ => return,
            }
        }
    });
}

/// Wait until `output` has something to read or has ended, or `input` has room or no reader left,
/// at most `limit`: whether each is so.
fn ready(output: Option<RawFd>, input: Option<RawFd>, limit: Duration) -> (bool, bool) {
    #[repr(C)]
    struct PollFd {
        fd: RawFd,
        events: i16,
        revents: i16,
    }
    #[cfg(target_os = "linux")]
    type Count = std::ffi::c_ulong;
    #[cfg(not(target_os = "linux"))]
    type Count = std::ffi::c_uint;
    const POLLIN: i16 = 1;
    const POLLOUT: i16 = 4;
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, count: Count, timeout_ms: i32) -> i32;
    }
    // A negative descriptor is passed over.
    let entry = |fd: Option<RawFd>, events| PollFd {
        fd: fd.unwrap_or(-1),
        events,
        revents: 0,
    };
    let mut fds = [entry(output, POLLIN), entry(input, POLLOUT)];
    let timeout_ms = i32::try_from(limit.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: `fds` is an array of two `struct pollfd` that outlives the call.
    let n = unsafe { poll(fds.as_mut_ptr(), fds.len() as Count, timeout_ms) };
    (n > 0 && fds[0].revents != 0, n > 0 && fds[1].revents != 0)
}
