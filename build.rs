fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new().set_icon("assets/icon.ico").set("FileDescription", "Whorl").set("ProductName", "Whorl").compile().expect("the icon goes in");
}
