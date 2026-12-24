fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=assets/sharesound.ico");
    winresource::WindowsResource::new()
        .set_icon_with_id("assets/sharesound.ico", "1")
        // Windows shows this name in the volume mixer and the task manager.
        .set("FileDescription", "ShareSound")
        .set("ProductName", "ShareSound")
        .compile()
}
