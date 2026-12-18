pub mod animation;
mod editor;
mod image_decode;
mod renderer;
mod scene;
mod system;

fn main() -> windows::core::Result<()> {
    let editor_mode = std::env::args().any(|arg| arg == "--editor");

    if editor_mode {
        editor::run().map_err(|error| {
            eprintln!("壁纸编辑器启动失败：{error}");
            windows::core::Error::from_thread()
        })?;
        return Ok(());
    }

    renderer::d3d11::run()
}
