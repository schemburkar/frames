fn main() {
    println!("cargo:rerun-if-changed=assets/frames.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/frames.ico")
        .set("ProductName", "Frames")
        .set("FileDescription", "Frames photo and video gallery")
        .compile()
        .expect("embed Frames icon");
}
