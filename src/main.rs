pub mod animation;\nmod frame_cache;
mod animation_player;
mod editor;
mod image_decode;
mod renderer;
mod scene;
mod system;
mod timeline_editor;

fn main() -> windows::core::Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let timeline_mode = args.iter().any(|arg| arg == "--timeline");
    let editor_mode = args.iter().any(|arg| arg == "--editor");

    if timeline_mode {
        timeline_editor::run().map_err(|error| {
            eprintln!("时间轴编辑器启动失败：{error}");
            windows::core::Error::from_thread()
        })?;
        return Ok(());
    }

    if editor_mode {
        editor::run().map_err(|error| {
            eprintln!("壁纸编辑器启动失败：{error}");
            windows::core::Error::from_thread()
        })?;
        return Ok(());
    }

    renderer::d3d11::run()
}
