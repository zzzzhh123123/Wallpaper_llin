mod renderer;
mod system;

fn main() -> windows::core::Result<()> {
    renderer::d3d11::run()
}
