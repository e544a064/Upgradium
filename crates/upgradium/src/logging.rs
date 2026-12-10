use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};
use upgradium_core::paths::Paths;

struct FileLogger {
	file: Mutex<File>,
}

impl Log for FileLogger {
	fn enabled(&self, metadata: &Metadata) -> bool {
		metadata.level() <= log::max_level()
	}

	fn log(&self, record: &Record) {
		if !self.enabled(record.metadata()) {
			return;
		}
		let line = format!(
			"{} {:<5} {}: {}\n",
			timestamp(),
			record.level(),
			record.target(),
			record.args()
		);
		if let Ok(mut file) = self.file.lock() {
			let _ = file.write_all(line.as_bytes());
			let _ = file.flush();
		}
		if record.level() <= log::Level::Warn {
			eprint!("{line}");
		}
	}

	fn flush(&self) {
		if let Ok(mut file) = self.file.lock() {
			let _ = file.flush();
		}
	}
}

impl Drop for FileLogger {
	fn drop(&mut self) {
		self.flush();
	}
}

pub fn init(paths: &Paths, level: &str) {
	let _ = fs::create_dir_all(paths.logs_dir());
	let path = paths.logs_dir().join("upgradium.log");
	if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 2 * 1024 * 1024) {
		let _ = fs::rename(&path, paths.logs_dir().join("upgradium.old.log"));
	}
	let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) else {
		return;
	};

	let logger = FileLogger {
		file: Mutex::new(file),
	};
	let level = match level.to_ascii_lowercase().as_str() {
		"trace" => LevelFilter::Trace,
		"debug" => LevelFilter::Debug,
		"warn" => LevelFilter::Warn,
		"error" => LevelFilter::Error,
		"off" => LevelFilter::Off,
		_ => LevelFilter::Info,
	};
	if log::set_boxed_logger(Box::new(logger)).is_ok() {
		log::set_max_level(level);
		log::info!("Upgradium {} starting", env!("CARGO_PKG_VERSION"));
	}
}

fn timestamp() -> String {
	let seconds = (
		SystemTime::now()
		. duration_since(UNIX_EPOCH)
		. map(|duration| duration.as_secs())
		. unwrap_or(0)
	);
	let days = (seconds / 86_400) as i64;
	let time = seconds % 86_400;
	let (year, month, day) = civil_from_days(days);
	format!(
		"{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
		time / 3_600,
		(time % 3_600) / 60,
		time % 60
	)
}

/// Howard Hinnant's civil_from_days, valid for the range we care about.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
	let z = days + 719_468;
	let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
	let doe = (z - era * 146_097) as u64;
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = yoe as i64 + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
	let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
	(if m <= 2 { y + 1 } else { y }, m, d)
}
