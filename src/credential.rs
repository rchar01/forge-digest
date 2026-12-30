use std::env;
use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use rustix::fs::{OFlags, fcntl_setfl};
use rustix::process::{
    Pid, Signal, getpid, getppid, kill_process_group, set_parent_process_death_signal,
};

use crate::state::open_token_file;

const TOKEN_LIMIT: usize = 8192;

pub enum Credential {
    File(PathBuf),
    Pass(String),
}

impl Credential {
    pub fn read(&self) -> Result<String> {
        match self {
            Self::File(path) => read_file(path).context("cannot read token_file"),
            Self::Pass(entry) => read_pass(entry).map_err(|_| {
                anyhow!(
                    "Pass lookup failed; check the entry, unlock the store and GPG key, then retry"
                )
            }),
        }
    }
}

fn token_line(token: &str) -> Result<String> {
    ensure!(
        !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()),
        "expected one token on a single line"
    );
    Ok(token.to_owned())
}

fn read_file(path: &Path) -> Result<String> {
    let mut text = String::new();
    open_token_file(path)?
        .take(TOKEN_LIMIT as u64 + 1)
        .read_to_string(&mut text)?;
    ensure!(text.len() <= TOKEN_LIMIT, "token_file is too large");
    token_line(text.trim_end_matches(['\n', '\r']))
}

fn read_pass(entry: &str) -> Result<String> {
    // Pass is a shell script. Inherit only its tool and store locations.
    let mut command = Command::new("pass");
    command.env_clear();
    for key in [
        "PATH",
        "HOME",
        "GNUPGHOME",
        "PASSWORD_STORE_DIR",
        "XDG_RUNTIME_DIR",
    ] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .args(["show", "--", entry])
        .env(
            "PASSWORD_STORE_GPG_OPTS",
            format!("--batch --no-tty --pinentry-mode error --no-autostart --no-auto-key-retrieve --max-output {TOKEN_LIMIT}"),
        );
    pass_output(entry, &mut command, Duration::from_secs(10))
}

fn pass_output(entry: &str, command: &mut Command, timeout: Duration) -> Result<String> {
    // The lookup has its own process group, so terminal Ctrl+C won't reach it.
    // SAFETY: only Linux syscalls and allocation-free error handling before exec.
    let parent = getpid();
    unsafe {
        command.pre_exec(move || {
            set_parent_process_death_signal(Some(Signal::KILL))?;
            if getppid() != Some(parent) {
                return Err(ErrorKind::Interrupted.into());
            }
            Ok(())
        });
    }
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let output = collect(&mut child, timeout);
    if output.is_err() {
        // The group leader is still unreaped, so its PID cannot have been reused.
        if kill_process_group(Pid::from_child(&child), Signal::KILL).is_ok() || child.kill().is_ok()
        {
            let _ = child.wait();
        }
    }
    let (status, bytes) = output?;
    ensure!(status.success(), "Pass exited unsuccessfully");
    let text = std::str::from_utf8(&bytes)?;
    let token = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    // `pass show` on an empty directory prints its name and exits successfully.
    ensure!(token != entry, "expected a Pass entry");
    token_line(token)
}

// A descendant may keep the pipe open after Pass exits. Bound both the read
// and the wait so a stalled lookup cannot hold the inbox lock indefinitely.
fn collect(child: &mut Child, timeout: Duration) -> Result<(ExitStatus, Vec<u8>)> {
    let pipe = child.stdout.take().unwrap();
    fcntl_setfl(&pipe, OFlags::NONBLOCK)?;
    let mut input = pipe.take(TOKEN_LIMIT as u64 + 1);
    let mut bytes = Vec::new();
    let deadline = Instant::now() + timeout;
    loop {
        match input.read_to_end(&mut bytes) {
            Ok(_) => {
                ensure!(bytes.len() <= TOKEN_LIMIT, "Pass entry is too large");
                if let Some(status) = child.try_wait()? {
                    return Ok((status, bytes));
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        ensure!(Instant::now() < deadline, "Pass lookup timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_requires_one_token_and_a_successful_exit() {
        let output = |script: &str| {
            pass_output(
                "github/fixture",
                Command::new("/bin/sh").args(["-c", script]),
                Duration::from_secs(2),
            )
        };
        assert_eq!(
            output("printf 'example-token\\r\\n'").unwrap(),
            "example-token"
        );
        for invalid in [
            "exit 0",
            "echo example-token; exit 1",
            "echo github/fixture",
            "printf 'example-token\\nnotes\\n'",
            "printf 'example-token\\n\\n'",
            "printf '%08193d' 0",
        ] {
            assert!(output(invalid).is_err());
        }
    }

    #[test]
    fn deadline_covers_inherited_pipes_and_waiting_for_exit() {
        for script in ["sleep 5 & exit 0", "exec 1>&-; exec sleep 5"] {
            let error = pass_output(
                "github/fixture",
                Command::new("/bin/sh").args(["-c", script]),
                Duration::from_millis(100),
            )
            .unwrap_err();
            assert!(error.to_string().contains("timed out"));
        }
    }
}
