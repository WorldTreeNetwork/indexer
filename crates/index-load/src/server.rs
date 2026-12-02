//! Child `index-server` on loopback, pinned to CPUs 0-7.

use std::fs::File;
use std::net::SocketAddr;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::generate::Catalog;
use crate::plan;
use crate::procinfo;

pub struct Server {
    child: Option<Child>,
    pub log_path: std::path::PathBuf,
}

impl Server {
    pub fn spawn(
        bin: &Path,
        data: &Path,
        catalog: &Catalog,
        http: SocketAddr,
        udp: SocketAddr,
    ) -> Result<Self> {
        if !bin.is_file() {
            bail!("server binary {} is not a file", bin.display());
        }
        let log_path = data.join("server.log");
        let log =
            File::create(&log_path).with_context(|| format!("creating {}", log_path.display()))?;
        let mut cmd = Command::new(bin);
        cmd.arg("serve")
            .arg("--data")
            .arg(data)
            .arg("--publisher-key")
            .arg(&catalog.key_hex)
            .arg("--http")
            .arg(http.to_string())
            .arg("--reload-secs")
            .arg("0")
            .arg("--tracker-udp")
            .arg(udp.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log))
            .env("RUST_LOG", "info");
        // Safety: the process is still single-threaded here. The child sets its
        // own affinity before exec, so the parent's pin is not the server's.
        unsafe {
            cmd.pre_exec(|| procinfo::pin(plan::SERVER_CPUS));
        }
        let child = cmd
            .spawn()
            .with_context(|| format!("spawning {}", bin.display()))?;
        Ok(Server {
            child: Some(child),
            log_path,
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.as_ref().map(|c| c.id()).unwrap_or(0)
    }

    pub fn exited(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(Some(_))),
            None => true,
        }
    }

    pub fn shutdown(&mut self) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let pid = child.id() as i32;
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed() < Duration::from_secs(3) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
        self.child = None;
    }
}

pub fn tail_file(path: &Path, lines: usize) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn sighup(pid: u32) -> Result<()> {
    let rc = unsafe { libc::kill(pid as i32, libc::SIGHUP) };
    if rc != 0 {
        bail!("SIGHUP {pid}: {}", std::io::Error::last_os_error());
    }
    Ok(())
}
