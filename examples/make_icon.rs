use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let svg = include_bytes!("../assets/widget-icons/glass/glassdrift.svg");
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default())?;
    let mut icon = std::fs::File::create("assets/glassdrift.ico")?;
    let sizes = [16u32, 32, 48, 256];
    icon.write_all(&[0, 0, 1, 0, 4, 0])?;
    let mut offset = 6 + 16 * sizes.len() as u32;
    let mut payloads = Vec::new();
    for size in sizes {
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).ok_or("invalid icon size")?;
        let scale = size as f32 / 256.0;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let png = pixmap.encode_png()?;
        let length = png.len() as u32;
        icon.write_all(&[size as u8, size as u8, 0, 0, 1, 0, 32, 0])?;
        icon.write_all(&length.to_le_bytes())?;
        icon.write_all(&offset.to_le_bytes())?;
        offset += length;
        payloads.push(png);
    }
    for png in payloads {
        icon.write_all(&png)?;
    }
    Ok(())
}
