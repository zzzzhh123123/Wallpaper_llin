mod renderer;
mod scene;
mod system;

fn main() -> windows::core::Result<()> {
    renderer::d3d11::run()
}
