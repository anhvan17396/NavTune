use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");

    // Generate matching glossy aurora soundwave multi-size Windows .ico (16..128px)
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = out_dir.join("NavTune.ico");
    let ico_bytes = generate_brand_ico(&[16, 24, 32, 48, 64, 128]);
    fs::write(&ico_path, ico_bytes).expect("write NavTune.ico");

    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico_path.to_str().expect("ico path"));
    res.set_manifest_file("app.manifest");
    res.set("ProductName", "NavTune");
    res.set("FileDescription", "NavTune – chỉnh âm thanh toàn hệ thống");
    res.set("CompanyName", "navtools.vn");
    res.set("LegalCopyright", "© navtools.vn");
    res.set("ProductVersion", "1.6.0");
    res.set("FileVersion", "1.6.0.0");
    res.compile().expect("failed to compile Windows resources");
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn render_icon_dib(size: usize) -> Vec<u8> {
    let s = size as f32;
    let radius = s * 0.255;
    let half = s * 0.5;
    let small = size <= 32;
    let bars: &[f32] = if small {
        &[0.36, 0.66, 0.44]
    } else {
        &[0.26, 0.54, 0.72, 0.48, 0.30]
    };
    let n = bars.len() as f32;
    let bar_w = s * if small { 0.145 } else { 0.098 };
    let gap = s * if small { 0.105 } else { 0.068 };
    let total_w = n * bar_w + (n - 1.0) * gap;
    let start_x = (s - total_w) * 0.5;
    let cy = s * 0.51;

    let xor_len = size * size * 4;
    let and_stride = ((size + 31) / 32) * 4;
    let and_len = and_stride * size;
    let mut dib = Vec::with_capacity(40 + xor_len + and_len);

    // BITMAPINFOHEADER (biHeight = 2 * size for ICO DIB format, bottom-up)
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(size as i32).to_le_bytes());
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&((xor_len + and_len) as u32).to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA pixels (4x4 supersampled)
    let mut and_mask = vec![0u8; and_len];
    for row in 0..size {
        let y = size - 1 - row;
        for x in 0..size {
            let mut ar = 0.0f32;
            let mut ag = 0.0f32;
            let mut ab = 0.0f32;
            let mut aa = 0.0f32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) * 0.25;
                    let py = y as f32 + (sy as f32 + 0.5) * 0.25;
                    let qx = (px - half).abs() - (half - radius);
                    let qy = (py - half).abs() - (half - radius);
                    let dist = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
                    if dist > 0.0 {
                        continue;
                    }
                    let nx = px / s;
                    let ny = py / s;
                    let t = (nx * 0.56 + ny * 0.68 - 0.12).clamp(0.0, 1.0);
                    let (mut r, mut g, mut b) = if t < 0.42 {
                        let u = t / 0.42;
                        (lerp(6.0, 79.0, u), lerp(214.0, 70.0, u), lerp(240.0, 229.0, u))
                    } else if t < 0.78 {
                        let u = (t - 0.42) / 0.36;
                        (lerp(79.0, 168.0, u), lerp(70.0, 52.0, u), lerp(229.0, 235.0, u))
                    } else {
                        let u = (t - 0.78) / 0.22;
                        (lerp(168.0, 236.0, u), lerp(52.0, 72.0, u), lerp(235.0, 153.0, u))
                    };
                    let spec_d = ((nx - 0.24) / 0.58).hypot((ny - 0.14) / 0.46);
                    let spec = (1.0 - spec_d).clamp(0.0, 1.0).powi(2) * 0.32;
                    r = lerp(r, 255.0, spec);
                    g = lerp(g, 255.0, spec);
                    b = lerp(b, 255.0, spec);

                    if dist > -(s * 0.032).max(1.0) {
                        r = lerp(r, 255.0, 0.28);
                        g = lerp(g, 255.0, 0.28);
                        b = lerp(b, 255.0, 0.28);
                    }

                    let pill_r = bar_w * 0.5;
                    for (i, &ratio) in bars.iter().enumerate() {
                        let bh = s * ratio;
                        let bx_c = start_x + i as f32 * (bar_w + gap) + pill_r;
                        let half_h = (bh * 0.5 - pill_r).max(0.0);
                        let sh_dy = (py - (cy + s * 0.028)).abs() - half_h;
                        if (px - bx_c).hypot(sh_dy.max(0.0)) - pill_r <= 0.0 {
                            r = lerp(r, 12.0, 0.26);
                            g = lerp(g, 10.0, 0.26);
                            b = lerp(b, 42.0, 0.26);
                        }
                        let p_dy = (py - cy).abs() - half_h;
                        if (px - bx_c).hypot(p_dy.max(0.0)) - pill_r <= 0.0 {
                            let bt = ((py - (cy - bh * 0.5)) / bh.max(1.0)).clamp(0.0, 1.0);
                            r = lerp(255.0, 224.0, bt);
                            g = lerp(255.0, 242.0, bt);
                            b = 255.0;
                        }
                    }
                    ar += r;
                    ag += g;
                    ab += b;
                    aa += 1.0;
                }
            }
            if aa > 0.0 {
                dib.push((ab / aa).clamp(0.0, 255.0) as u8);
                dib.push((ag / aa).clamp(0.0, 255.0) as u8);
                dib.push((ar / aa).clamp(0.0, 255.0) as u8);
                dib.push(((aa / 16.0) * 255.0).clamp(0.0, 255.0) as u8);
            } else {
                dib.extend_from_slice(&[0, 0, 0, 0]);
                and_mask[row * and_stride + (x / 8)] |= 0x80 >> (x % 8);
            }
        }
    }
    dib.extend_from_slice(&and_mask);
    dib
}

fn generate_brand_ico(sizes: &[usize]) -> Vec<u8> {
    let images: Vec<(usize, Vec<u8>)> = sizes.iter().map(|&sz| (sz, render_icon_dib(sz))).collect();
    let header_len = 6 + images.len() * 16;
    let total_len = header_len + images.iter().map(|(_, b)| b.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total_len);

    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // ICO
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = header_len as u32;
    for (sz, data) in &images {
        let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend_from_slice(&data);
    }
    out
}
