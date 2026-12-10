fn main() {
	#[cfg(windows)]
	{
		let mut resource = winresource::WindowsResource::new();
		resource.set_icon("../../assets/icons/upgradium.ico");
		resource.set("ProductName", "Upgradium");
		resource.set("FileDescription", "Upgradium portable app updater");
		resource.set("CompanyName", "Upgradium contributors");
		resource.set("LegalCopyright", "GPL-3.0-or-later");
		resource.set("OriginalFilename", "upgradium.exe");
		if let Err(error) = resource.compile() {
			println!("cargo:warning=failed to embed Windows resources: {error}");
		}
	}
}
