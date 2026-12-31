fn main() {
    println!("cargo:rerun-if-changed=assets/oopskey.ico");
    // The resource compiler exists only on Windows. Other hosts build without the file icon.
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/oopskey.ico")
        .set("FileDescription", "Oopskey")
        .compile()
        .expect("could not embed the icon");
}
