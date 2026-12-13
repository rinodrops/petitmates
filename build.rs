use std::path::Path;

#[path = "src/coat.rs"]
#[allow(dead_code)]
mod coat;

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let base = Path::new(&manifest_dir).join("assets");
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let out = Path::new(&out_dir);

    generate_coat_masks(&base, out);
    // Windows also embeds the sprites and executable icon.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let chars = ["bearded_dragon", "pond_turtle", "leopard_gecko"];

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", base.join("appicon.png").display());

    for char_name in &chars {
        let char_base  = base.join(char_name);
        let sprite_dir = char_base.join("sprite");
        println!("cargo:rerun-if-changed={}", char_base.join("manifest.toml").display());
        for entry in std::fs::read_dir(&sprite_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().map_or(false, |e| e == "png") {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }

    // ----------------------------------------------------------------
    // Generate OUT_DIR/embedded_assets.rs
    // Contains compile-time include_bytes! references for every sprite
    // and the manifest.toml for each character, so the Windows exe is
    // fully self-contained.
    // ----------------------------------------------------------------
    let out_path = out.join("embedded_assets.rs");

    let mut code = String::new();

    for char_name in &chars {
        let char_base  = base.join(char_name);
        let sprite_dir = char_base.join("sprite");

        code.push_str(&format!("pub mod {char_name} {{\n"));

        // manifest.toml
        code.push_str(&format!(
            "    pub const MANIFEST_TOML: &[u8] = include_bytes!({:?});\n",
            char_base.join("manifest.toml"),
        ));

        // All sprite PNGs, sorted for deterministic output.
        let mut sprites: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(&sprite_dir)
            .unwrap()
            .filter_map(|e| {
                let path = e.ok()?.path();
                if path.extension()? == "png" {
                    let name = path.file_stem()?.to_string_lossy().into_owned();
                    Some((name, path))
                } else {
                    None
                }
            })
            .collect();
        sprites.sort_by(|a, b| a.0.cmp(&b.0));

        code.push_str("    pub const SPRITES: &[(&str, &[u8])] = &[\n");
        for (name, path) in &sprites {
            code.push_str(&format!("        ({:?}, include_bytes!({:?})),\n", name, path));
        }
        code.push_str("    ];\n");

        code.push_str("}\n\n");
    }

    let prop_root = base.join("vivarium/prop");
    println!("cargo:rerun-if-changed={}", prop_root.display());
    let mut dirs: Vec<_> = std::fs::read_dir(prop_root).unwrap().map(|e| e.unwrap().path())
        .filter(|p| p.join("part.toml").is_file()).collect();
    dirs.sort();
    code.push_str("pub const VIVARIUM_PARTS: &[(&str, &str, &[u8])] = &[\n");
    for dir in dirs {
        code.push_str(&format!("({:?}, include_str!({:?}), include_bytes!({:?})),\n",
            dir.file_name().unwrap().to_str().unwrap(), dir.join("part.toml"), dir.join("sprite.png")));
    }
    code.push_str("];\n");
    std::fs::write(out_path, code).unwrap();

    // ----------------------------------------------------------------
    // Windows resources (icons and compatibility manifest)
    //
    // Temp artifacts are written under OUT_DIR (a per-build, per-crate
    // private directory) rather than predictable, world-writable paths in
    // /tmp.  Fixed /tmp names are vulnerable to symlink/race attacks on
    // shared hosts and break concurrent builds.  Process args are passed
    // directly (no shell), so spaces in OUT_DIR are handled correctly.
    // ----------------------------------------------------------------
    let ico_path = out.join("pm_appicon.ico");
    let rc_path  = out.join("pm_resource.rc");

    let badge = out.join("pm_update.ico");
    write_icon(&base.join("appicon.png"), &badge, true).expect("Failed to generate update icon");
    write_icon(&base.join("appicon.png"), &ico_path, false).expect("Failed to generate Windows icon");

    // All three resource IDs point to the same appicon so that the
    // application icon is consistent at every size.
    //   1 = window-class / Explorer icon
    //   2 = tray icon (taskbar dark mode – white/light icon)
    //   3 = tray icon (taskbar light mode – coloured icon)
    let manifest = base.join("windows/app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let rc_src = format!(
        "#pragma code_page(65001)\n\
         1 ICON {0:?}\n\
         2 ICON {0:?}\n\
         4 ICON {2:?}\n\
         3 ICON {0:?}\n\
         1 24 {1:?}\n",
        ico_path.display().to_string(),
        manifest.display().to_string(),
        badge.display().to_string(),
    );
    std::fs::write(&rc_path, rc_src).unwrap();

    // Use the target toolchain's resource format, including MSVC on Arm64.
    winresource::WindowsResource::new()
        .set_resource_file(rc_path.to_str().expect("Invalid resource file path"))
        .compile()
        .expect("Failed to compile Windows icons and manifest");
}

/// Generate matching Explorer and tray sizes directly from the original artwork.
fn write_icon(source: &Path, dest: &Path, badge: bool) -> image::ImageResult<()> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    use image::imageops::FilterType;

    let icon = image::open(source)?;
    let mut frames = Vec::new();
    for size in [256, 128, 64, 48, 32, 16] {
        let mut pixels = icon.resize_exact(size, size, FilterType::Lanczos3).into_rgba8();
        if badge {
            for (x, y, pixel) in pixels.enumerate_pixels_mut() {
                let dx = ((x as f32 + 0.5) / size as f32 - 0.75).abs();
                let dy = (y as f32 + 0.5) / size as f32 - 0.25;
                if dx * dx + dy * dy <= 0.25 * 0.25 {
                    let arrow = (dx < 0.052 && (-0.12..0.16).contains(&dy))
                        || (dx < 0.17 && (dy + 0.13 - dx).abs() < 0.06);
                    *pixel = image::Rgba(if arrow { [255; 4] } else { [20, 99, 203, 255] });
                }
            }
        }
        frames.push(IcoFrame::as_png(&pixels, size, size, image::ExtendedColorType::Rgba8)?);
    }
    IcoEncoder::new(std::fs::File::create(dest)?).encode_images(&frames)
}

/// Store runs of up to 64 pixels in one byte (two region bits and six length bits).
fn generate_coat_masks(assets: &Path, out: &Path) {
    println!("cargo:rerun-if-changed=src/coat.rs");
    println!("cargo:rerun-if-changed={}", assets.join("pond_turtle/mask").display());

    let mut table = String::from("&[\n");
    let mut masks = Vec::new();
    for (species, turtle) in [("bearded_dragon", false), ("pond_turtle", true)] {
        let sprite_dir = assets.join(species).join("sprite");
        println!("cargo:rerun-if-changed={}", sprite_dir.display());

        let mut paths: Vec<_> = std::fs::read_dir(&sprite_dir)
            .unwrap_or_else(|err| panic!("Could not list {}: {err}", sprite_dir.display()))
            .map(|entry| entry.expect("Could not read sprite directory entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
            .collect();
        paths.sort_by(|a, b| a.file_stem().cmp(&b.file_stem()));
        for path in paths {
            let name = path.file_stem().and_then(|name| name.to_str()).expect("Invalid sprite name");
            let png = std::fs::read(&path)
                .unwrap_or_else(|err| panic!("Could not read {}: {err}", path.display()));
            let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .unwrap_or_else(|err| panic!("Could not decode {}: {err}", path.display()))
                .into_rgba8();
            let start = masks.len();
            let regions = coat::tint_regions(&image, name, turtle);
            for (region, len) in coat::region_runs(&regions) {
                let full = len / 64;
                masks.extend(std::iter::repeat_n(((region as u8) << 6) | 63, full));
                let remainder = len % 64;
                if remainder != 0 {
                    masks.push(((region as u8) << 6) | (remainder - 1) as u8);
                }
            }
            let (width, height) = image.dimensions();
            let key = (turtle, name);
            let end = masks.len();
            let size = png.len();
            let crc = crc32fast::hash(&png);
            use std::fmt::Write;
            writeln!(
                table,
                "    ({key:?}, Mask {{ dimensions: ({width}, {height}), png_len: {size}, crc: {crc}, start: {start}, end: {end} }}),"
            ).unwrap();
        }
    }
    table.push_str("]\n");
    std::fs::write(out.join("coat_masks.rs"), table).expect("Could not write coat mask table");
    std::fs::write(out.join("coat_masks.bin"), masks).expect("Could not write coat mask data");
}
