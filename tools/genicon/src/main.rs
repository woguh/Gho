//! Generates the Windows icon and in-app logo sizes from crates/app/assets/brand/gho.png.
//! Run with cargo run -p genicon after replacing the source image.

#![allow(
    clippy::print_stdout,
    clippy::expect_used,
    reason = "command-line tool: prints progress and stops on errors"
)]

use std::path::Path;

use image::{RgbaImage, imageops};

/// Sizes used by the Windows taskbar, notification area, and file icons.
const ICO_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

fn render(source: &RgbaImage, size: u32) -> RgbaImage {
    let available = size - 2 * (size / 32).max(1);
    let longest = u64::from(source.width().max(source.height()));
    let fit = |side: u32| {
        u32::try_from((u64::from(available) * u64::from(side)).div_ceil(longest))
            .expect("fitted dimension")
    };
    let scaled = imageops::resize(
        source,
        fit(source.width()),
        fit(source.height()),
        imageops::FilterType::Lanczos3,
    );
    let mut canvas = RgbaImage::new(size, size);
    imageops::replace(
        &mut canvas,
        &scaled,
        i64::from((size - scaled.width()) / 2),
        i64::from((size - scaled.height()) / 2),
    );
    canvas
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "preview") && args.len() == 3 {
        let source = image::open(&args[1]).expect("read preview image").into_rgba8();
        let out = Path::new(&args[2]);
        for size in [16, 24, 32, 48, 256] {
            render(&source, size)
                .save(out.join(format!("{size}.png")))
                .expect("write preview PNG");
        }
        return;
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/app/assets/brand");
    let source = image::open(root.join("gho.png")).expect("read Gho PNG").into_rgba8();

    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in ICO_SIZES {
        let rgba = render(&source, size).into_raw();
        let image = ico::IconImage::from_rgba_data(size, size, rgba);
        dir.add_entry(ico::IconDirEntry::encode(&image).expect("encode icon"));
    }
    let file = std::fs::File::create(root.join("gho.ico")).expect("write gho.ico");
    dir.write(file).expect("write gho.ico");

    for (name, size) in [("gho-32.png", 32), ("gho-96.png", 96)] {
        render(&source, size).save(root.join(name)).expect("write PNG");
    }
    println!("generated {}", root.display());
}
