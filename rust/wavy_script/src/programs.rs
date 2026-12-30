//! A program run and waited for (a command line through the shell):
//! {code, output, error}, as script_host.cpp's run gave it.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::value::{map, V};

pub fn run(command: &str, timeout_ms: i32) -> V {
    let mut cmd = Command::new(if cfg!(windows) { "cmd" } else if cfg!(target_os = "android") { "/system/bin/sh" } else { "/bin/sh" });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.raw_arg(format!("/c {command}")).creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    cmd.arg("-c").arg(command);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else {
        return map([("code", V::Int(-1)), ("output", V::from("")), ("error", V::from(""))]);
    };
    let pipe = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let out = pipe(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = pipe(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let limit = Duration::from_millis(if timeout_ms > 0 { timeout_ms as u64 } else { 60000 });
    let began = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) if began.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break -1;
            }
        }
    };
    let output = out.join().unwrap_or_default();
    let error = err.join().unwrap_or_default();
    map([("code", V::Int(code)), ("output", V::from(output)), ("error", V::from(error))])
}
