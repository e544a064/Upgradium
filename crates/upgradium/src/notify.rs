use notify_rust::Notification;

/// One-time platform setup for notifications.
pub fn init() {
	#[cfg(windows)]
	register_aumid();
}

pub fn show(title: &str, body: &str) {
	let mut notification = Notification::new();
	notification
	. summary(title)
	. body(body)
	. appname("Upgradium")
	. timeout(notify_rust::Timeout::Milliseconds(6000));

	#[cfg(windows)]
	notification.app_id("Upgradium");

	match notification.show() {
		Ok(_) => log::info!("notification shown: {title}"),
		Err(error) => log::warn!("notification failed: {error}"),
	}
}

#[cfg(windows)]
fn register_aumid() {
	use winreg::RegKey;
	use winreg::enums::HKEY_CURRENT_USER;

	let result = (|| -> std::io::Result<()> {
		let hkcu = RegKey::predef(HKEY_CURRENT_USER);
		let (key, _) = hkcu.create_subkey(r"Software\Classes\AppUserModelId\Upgradium")?;
		key.set_value("DisplayName", &"Upgradium")?;
		if let Ok(exe) = std::env::current_exe() {
			key.set_value("IconUri", &exe.display().to_string())?;
		}
		Ok(())
	})();
	if let Err(error) = result {
		log::warn!("cannot register notification app id: {error}");
	}
}
