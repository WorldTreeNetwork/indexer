//! CPU affinity and `/proc` samples for the server child and this process.

use std::io;
use std::time::Duration;

use anyhow::{bail, Context, Result};

pub struct Sample {
    pub rss_kib: u64,
    pub hwm_kib: u64,
    pub cpu_ticks: u64,
}

pub fn logical_cpus() -> i64 {
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    if n < 1 {
        1
    } else {
        n
    }
}

pub fn clock_ticks() -> u64 {
    let n = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if n <= 0 {
        100
    } else {
        n as u64
    }
}

pub fn pin(cpus: &[usize]) -> io::Result<()> {
    unsafe {
        let mut set = std::mem::zeroed::<libc::cpu_set_t>();
        libc::CPU_ZERO(&mut set);
        for &cpu in cpus {
            libc::CPU_SET(cpu, &mut set);
        }
        let rc = libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

pub fn sample(pid: u32) -> Result<Sample> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .with_context(|| format!("reading /proc/{pid}/status"))?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .with_context(|| format!("reading /proc/{pid}/stat"))?;
    Ok(Sample {
        rss_kib: status_kib(&status, "VmRSS:").context("VmRSS")?,
        hwm_kib: status_kib(&status, "VmHWM:").context("VmHWM")?,
        cpu_ticks: cpu_ticks(&stat).context("stat ticks")?,
    })
}

pub fn cores(ticks: u64, wall: Duration, clk: u64) -> f64 {
    if clk == 0 || wall.is_zero() {
        return 0.0;
    }
    (ticks as f64 / clk as f64) / wall.as_secs_f64()
}

fn status_kib(status: &str, key: &str) -> Option<u64> {
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let n = rest.split_whitespace().next()?;
            return n.parse().ok();
        }
    }
    None
}

pub fn cpu_ticks(stat: &str) -> Option<u64> {
    let rest = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let user: u64 = fields.get(11)?.parse().ok()?;
    let system: u64 = fields.get(12)?.parse().ok()?;
    Some(user.saturating_add(system))
}

pub fn require_pin_room() -> Result<()> {
    let n = logical_cpus();
    let need = crate::plan::GENERATOR_CPUS
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        + 1;
    if n < need as i64 {
        bail!("need at least {need} logical CPUs to pin server 0-7 and generator 8-11, found {n}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_survive_a_comm_with_spaces() {
        let stat = "12 (index (srv)) S 1 1 1 0 -1 0 0 0 0 0 10 20 1";
        assert_eq!(cpu_ticks(stat), Some(30));
    }

    #[test]
    fn rss_field_parses() {
        let status = "Name:\tindex-server\nVmRSS:\t  4321 kB\nVmHWM:\t  9999 kB\n";
        assert_eq!(status_kib(status, "VmRSS:"), Some(4321));
        assert_eq!(status_kib(status, "VmHWM:"), Some(9999));
    }
}
