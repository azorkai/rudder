//! The Windows exe icon (`assets/rudder.ico`) is generated from the same drawing code as the
//! window icon. `RUDDER_WRITE_ICON=1 cargo test --test icon` rewrites it; the plain test checks
//! the committed file is a valid multi-size ICO.

use std::io::Cursor;
use std::path::Path;

use rudder::icon;

const SIZES: [u32; 6] = [16, 32, 48, 64, 128, 256];

fn png(size: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_raw(size, size, icon::rgba(size)).expect("rgba size");
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode png");
    out
}

/// ICO container with one PNG-compressed image per size (supported since Windows Vista).
fn ico_bytes() -> Vec<u8> {
    let frames: Vec<(u32, Vec<u8>)> = SIZES.iter().map(|&s| (s, png(s))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * frames.len() as u32;
    for (size, data) in &frames {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &frames {
        out.extend_from_slice(data);
    }
    out
}

#[test]
fn committed_ico_is_valid() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("rudder.ico");
    if std::env::var_os("RUDDER_WRITE_ICON").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, ico_bytes()).expect("write ico");
        println!("wrote {}", path.display());
    }
    let bytes = std::fs::read(&path).expect("assets/rudder.ico exists");
    assert_eq!(&bytes[..4], &[0, 0, 1, 0], "ICO header");
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]) as usize,
        SIZES.len(),
        "one entry per size"
    );
    // Every entry points at a PNG signature inside the file.
    for i in 0..SIZES.len() {
        let e = 6 + 16 * i;
        let off = u32::from_le_bytes(bytes[e + 12..e + 16].try_into().unwrap()) as usize;
        assert_eq!(&bytes[off..off + 8], b"\x89PNG\r\n\x1a\n");
    }
}
