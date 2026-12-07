//! Build-time metadata, versioning, and Windows executable resource embedding.
//!
//! Computes `APP_VERSION_SHORT` (`0.1.<commit_count>`) and `APP_VERSION_FULL` from Git history,
//! procedurally renders a matching 32/64 px `.ico` file inside `OUT_DIR`, and compiles Win32
//! version-info & icon resources into the native binary via `winresource`.

use std::env;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs a short read-only `git` command to extract build metadata (returns `None` outside Git checkouts).
fn git_output(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn main() {
    // Re-run only when build logic or the current branch HEAD changes.
    println!("cargo:rerun-if-changed=build.rs");
    if Path::new(".git/HEAD").exists() {
        println!("cargo:rerun-if-changed=.git/HEAD");
    }
    if Path::new(".git/refs/heads").exists() {
        println!("cargo:rerun-if-changed=.git/refs/heads");
    }
    if Path::new(".git/refs/heads/main").exists() {
        println!("cargo:rerun-if-changed=.git/refs/heads/main");
    }

    let major = env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".to_string());
    let minor = env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "1".to_string());
    let build_num = git_output(&["rev-list", "--count", "HEAD"]).unwrap_or_else(|| "0".to_string());
    let git_hash = git_output(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "dev".to_string());

    let short_ver = format!("{major}.{minor}.{build_num}");
    let full_ver = format!("{major}.{minor}.{build_num} (build {build_num} · {git_hash})");
    println!("cargo:rustc-env=APP_VERSION_SHORT={short_ver}");
    println!("cargo:rustc-env=APP_VERSION_FULL={full_ver}");

    #[cfg(target_os = "windows")]
    {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
        let ico_path = out_dir.join("app.ico");
        write_ico(&ico_path).expect("failed to generate app.ico");

        let file_ver = format!("{major}.{minor}.{build_num}.0");
        let prod_ver = format!("{short_ver} ({git_hash})");

        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico_path.to_str().expect("invalid ico path"));
        res.set("ProductName", "Marantz M-CR510 Control");
        res.set(
            "FileDescription",
            "Native Windows Telnet Controller for Marantz M-CR510 Melody Stream",
        );
        res.set("CompanyName", "guidooswald");
        res.set("FileVersion", &file_ver);
        res.set("ProductVersion", &prod_ver);
        res.compile().expect("failed to compile Windows resources");
    }
}

/// Encodes 32 px and 64 px RGBA icons into a standard multi-image Windows `.ico` container.
#[cfg(target_os = "windows")]
fn write_ico(path: &PathBuf) -> std::io::Result<()> {
    let sizes: [u32; 2] = [32, 64];
    let mut images: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for &size in &sizes {
        images.push((size, render_icon_bmp(size)));
    }

    let mut out = Vec::new();
    // ICONDIR header: reserved (2), type=1 (2), count (2)
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = 6u32 + (images.len() as u32) * 16;
    for (size, data) in &images {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim); // width
        out.push(dim); // height
        out.push(0); // color count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }

    for (_, data) in images {
        out.extend_from_slice(&data);
    }

    let mut file = File::create(path)?;
    file.write_all(&out)
}

/// Renders one square icon bitmap as a Windows 32-bit bottom-up BGRA DIB + 1-bit AND mask.
#[cfg(target_os = "windows")]
fn render_icon_bmp(size: u32) -> Vec<u8> {
    let mut buf = Vec::new();
    let w = size as i32;
    let h = size as i32;

    // BITMAPINFOHEADER (40 bytes)
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&w.to_le_bytes());
    buf.extend_from_slice(&(h * 2).to_le_bytes()); // height * 2 for XOR + AND mask
    buf.extend_from_slice(&1u16.to_le_bytes()); // planes
    buf.extend_from_slice(&32u16.to_le_bytes()); // bpp
    buf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    buf.extend_from_slice(&(size * size * 4).to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    let s = size as f32;
    let cx = (s - 1.0) * 0.5;
    let cy = (s - 1.0) * 0.5;
    let half = s * 0.47;
    let corner = s * 0.16;

    // Indicator angle at ~1 o'clock (-60 deg from +X in screen-top-down, which is +60 deg in bottom-up)
    let angle = 60.0_f32.to_radians();
    let nx = angle.cos();
    let ny = angle.sin();

    // BMP rows are bottom-up
    for row in 0..size {
        let py = row as f32;
        for col in 0..size {
            let px = col as f32;
            let dx = (px - cx).abs() - (half - corner);
            let dy = (py - cy).abs() - (half - corner);
            let outside_dist = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt()
                + dx.max(dy).min(0.0)
                - corner;

            if outside_dist > 0.75 {
                // Transparent BGRA
                buf.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            let alpha = if outside_dist > -0.75 {
                ((-outside_dist + 0.75) / 1.5).clamp(0.0, 1.0)
            } else {
                1.0
            };

            let r_dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let ring_outer = s * 0.34;
            let ring_inner = s * 0.27;
            let inner_disc = s * 0.24;

            // Base anodized graphite #161513
            let mut r = 0x16_u8;
            let mut g = 0x15_u8;
            let mut b = 0x13_u8;

            // Subtle chassis bevel
            if outside_dist > -s * 0.045 {
                r = 0x38;
                g = 0x34;
                b = 0x2E;
            }

            // Champagne gold bezel ring #C8A96E
            if r_dist <= ring_outer && r_dist >= ring_inner {
                r = 0xC8;
                g = 0xA9;
                b = 0x6E;
            } else if r_dist < inner_disc {
                // Machined dial face #26231F
                r = 0x26;
                g = 0x23;
                b = 0x1F;
            }

            // Pointer notch at 1 o'clock on inner dial
            let vx = px - cx;
            let vy = py - cy;
            let proj = vx * nx + vy * ny;
            let perp = (vx * (-ny) + vy * nx).abs();
            if proj >= s * 0.08 && proj <= s * 0.23 && perp <= (s * 0.025).max(0.9) {
                r = 0xE0;
                g = 0x91;
                b = 0x32;
            }

            let a = (alpha * 255.0).round() as u8;
            buf.extend_from_slice(&[b, g, r, a]);
        }
    }

    // AND mask (1 bit per pixel, rows padded to 4-byte boundary)
    let row_bytes = size.div_ceil(32) * 4;
    buf.resize(buf.len() + (row_bytes * size) as usize, 0);
    buf
}
