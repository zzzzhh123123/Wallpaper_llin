mod renderer;

fn main() -> windows::core::Result<()> {
    renderer::d3d11::run()
}
