pub mod animation;
mod frame_cache;
mod animation_player;
mod editor;
mod image_decode;
mod renderer;
mod scene;
mod system;
mod timeline_editor;
mod wallpaper_library;

fn main() -> windows::core::Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let mode_index = args.iter().position(|arg| arg == "--timeline" || arg == "--play" || arg == "--editor");
    let project_root = mode_index.and_then(|index| args.get(index + 1))
        .map(std::path::PathBuf::from);
    let timeline_mode = args.iter().any(|arg| arg == "--timeline");
    let play_mode = args.iter().any(|arg| arg == "--play");
    let editor_mode = args.iter().any(|arg| arg == "--editor");

    if timeline_mode {
        timeline_editor::run(project_root).map_err(|error| {
            eprintln!("时间轴编辑器启动失败：{error}");
            windows::core::Error::from_thread()
        })?;
        return Ok(());
    }
    if play_mode {
        renderer::d3d11::run_with_root(project_root)?;
        return Ok(());
    }
    if editor_mode {
        editor::run().map_err(|error| {
            eprintln!("壁纸编辑器启动失败：{error}");
            windows::core::Error::from_thread()
        })?;
        return Ok(());
    }
    wallpaper_library::run().map_err(|error| {
        eprintln!("壁纸管理器启动失败：{error}");
        windows::core::Error::from_thread()
    })
}
