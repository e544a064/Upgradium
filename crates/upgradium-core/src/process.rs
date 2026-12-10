use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use sysinfo::{ProcessesToUpdate, System};

use crate::util::comparable_path;

#[derive(Debug, Clone)]
pub struct RunningProcess {
	pub pid: u32,
	pub name: String,
	pub exe: PathBuf,
}

impl RunningProcess {
	pub fn display_name(&self) -> &str {
		if self.name.is_empty() {
			self.exe
			. file_name()
			. and_then(|name| name.to_str())
			. unwrap_or("application")
		} else {
			&self.name
		}
	}
}

/// Processes whose executable lives inside `dir`.
pub fn processes_using(dir: &Path) -> Vec<RunningProcess> {
	let Ok(mut system) = System::new() else {
		return Vec::new();
	};
	system.refresh_processes(ProcessesToUpdate::All, true);

	let dir = comparable_path(dir);
	let own_pid = std::process::id();

	system
	. processes()
	. iter()
	. filter(|(pid, _)| pid.as_u32() != own_pid)
	. filter_map(|(pid, process)| {
		let exe = process.exe()?;
		let exe_text = comparable_path(exe);
		let inside = exe_text == dir || exe_text.starts_with(&format!("{dir}/"));
		if !inside {
			return None;
		}
		Some(RunningProcess {
			pid: pid.as_u32(),
			name: process.name().to_string_lossy().to_string(),
			exe: exe.to_path_buf(),
		})
	})
	. collect()
}

/// Ask the processes to close politely. Returns the number of processes we
/// managed to signal.
pub fn request_close(processes: &[RunningProcess]) -> usize {
	let mut signalled = 0;
	for process in processes {
		if close_process(process.pid) {
			signalled += 1;
		}
	}
	signalled
}

pub fn wait_until_closed(dir: &Path, timeout: Duration) -> Vec<RunningProcess> {
	let deadline = Instant::now() + timeout;
	loop {
		let running = processes_using(dir);
		if running.is_empty() || Instant::now() >= deadline {
			return running;
		}
		sleep(Duration::from_millis(250));
	}
}

#[cfg(unix)]
fn close_process(pid: u32) -> bool {
	// SIGTERM is the polite request; we never escalate to SIGKILL.
	unsafe { libc::kill(pid as i32, libc::SIGTERM) == 0 }
}

#[cfg(windows)]
fn close_process(pid: u32) -> bool {
	use windows_sys::Win32::Foundation::{HWND, LPARAM};
	use windows_sys::Win32::UI::WindowsAndMessaging::{
		EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
	};
	use windows_sys::core::BOOL;

	unsafe extern "system" fn callback(window: HWND, lparam: LPARAM) -> BOOL {
		let target = unsafe { *(lparam as *const u32) };
		let mut window_pid: u32 = 0;
		unsafe {
			GetWindowThreadProcessId(window, &mut window_pid);
		}
		if window_pid == target {
			unsafe {
				PostMessageW(window, WM_CLOSE, 0, 0);
			}
		}
		1
	}

	let target = pid;
	let posted = unsafe { EnumWindows(Some(callback), &target as *const u32 as LPARAM) };
	posted != 0
}

#[cfg(not(any(unix, windows)))]
fn close_process(_pid: u32) -> bool {
	false
}
