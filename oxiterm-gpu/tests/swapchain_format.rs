//! Stage 5.3: the pipeline target format is configurable (window swapchains are `Bgra8Unorm`).

mod common;

use std::sync::Arc;

use oxiterm_gpu::{page, GpuContext, GpuSink};

#[test]
fn bgra_sink_matches_rgba_sink_after_readback_and_srgb_is_refused() {
    let Some(ctx) = common::ctx_or_skip("swapchain_format", GpuContext::new_headless()) else {
        return;
    };
    let ctx = Arc::new(ctx);
    let src = r#"<box style="width: 20; height: 5; bg: #0f172a; padding: 1;"><text style="fg: #f59e0b;">Hello BGRA</text></box>"#;
    let list = page::display_list(src, None, None, 20, 5).unwrap();

    let mut rgba = GpuSink::new(Arc::clone(&ctx), 1.0);
    let a = rgba.render_cells(&list, 20, 5).unwrap();

    let mut bgra =
        GpuSink::try_new_with_format(Arc::clone(&ctx), 1.0, wgpu::TextureFormat::Bgra8Unorm)
            .expect("Bgra8Unorm pipelines");
    assert_eq!(bgra.target_format(), wgpu::TextureFormat::Bgra8Unorm);
    let b = bgra.render_cells(&list, 20, 5).unwrap();
    assert_eq!(a.width(), b.width());
    assert_eq!(a.rgba(), b.rgba(), "BGRA readback (swizzled) must equal the RGBA frame");

    assert!(
        GpuSink::try_new_with_format(ctx, 1.0, wgpu::TextureFormat::Bgra8UnormSrgb).is_err(),
        "an sRGB target would encode the sRGB bytes twice"
    );
}
