#[cfg(test)]
mod tests;
use crate::{
    Result,
    cli::{Diff, rt_params},
    daemon::Manager,
    embed::Scratch,
    protocol::methods,
};
use png::{BitDepth, ColorType};
use serde::Serialize;
use serde_json::{Value, json};
use std::{fs::File, io::BufReader, path::Path};

struct Image {
    width: u32,
    height: u32,
    data: Vec<u8>,
}
fn decode(path: &Path) -> Result<Image> {
    let mut reader = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
    let mut raw = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut raw)?;
    if info.bit_depth != BitDepth::Eight || info.color_type == ColorType::Indexed {
        return Err("expected RGB, RGBA, grayscale or grayscale-alpha 8-bit PNG".into());
    }
    raw.truncate(info.buffer_size());
    let data = if info.color_type == ColorType::Rgba {
        raw
    } else {
        let mut pixels = Vec::with_capacity(info.width as usize * info.height as usize * 4);
        for p in raw.chunks_exact(info.color_type.samples()) {
            pixels.extend_from_slice(&match *p {
                [y] => [y, y, y, 255],
                [y, a] => [y, y, y, a],
                [r, g, b] => [r, g, b, 255],
                _ => unreachable!(),
            });
        }
        pixels
    };
    Ok(Image {
        width: info.width,
        height: info.height,
        data,
    })
}
fn write_png(path: &Path, width: u32, height: u32, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut encoder = png::Encoder::new(File::create(path)?, width, height);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(data)?;
    writer.finish()?;
    Ok(())
}
#[derive(Serialize)]
struct Metrics {
    width: u32,
    height: u32,
    total_pixels: u64,
    changed_pixels: u64,
    changed_ratio: f64,
    max_abs_diff: u8,
    max_abs_diff_normalized: f64,
    mae: f64,
    psnr_db: Option<f64>,
    changed_bbox: Option<[u32; 4]>,
}
fn compare(a: &Path, b: &Path, tolerance: f64, save: Option<&Path>) -> Result<Metrics> {
    let Image {
        width,
        height,
        data,
    } = decode(a)?;
    let other = decode(b)?;
    if (width, height) != (other.width, other.height) {
        return Err(format!(
            "PNG dimension mismatch: {width}x{height} vs {}x{}",
            other.width, other.height
        )
        .into());
    }
    if width == 0 || height == 0 {
        return Err("PNG image has zero dimensions".into());
    }
    let total_pixels = u64::from(width) * u64::from(height);
    let mut heat = save.map(|_| Vec::with_capacity(data.len()));
    let mut changed_pixels = 0;
    let mut max_abs_diff = 0;
    let mut sum = 0u64;
    let mut squared = 0u64;
    let mut bounds = [width, height, 0, 0];
    for (i, (left, right)) in data
        .as_chunks::<4>()
        .0
        .iter()
        .zip(other.data.as_chunks::<4>().0)
        .enumerate()
    {
        let mut delta = 0;
        for (l, r) in left.iter().zip(right) {
            let d = l.abs_diff(*r);
            delta = delta.max(d);
            sum += u64::from(d);
            squared += u64::from(d).pow(2);
        }
        max_abs_diff = max_abs_diff.max(delta);
        let changed = f64::from(delta) / 255. > tolerance;
        if changed {
            changed_pixels += 1;
            let x = (i % width as usize) as u32;
            let y = (i / width as usize) as u32;
            bounds = [
                bounds[0].min(x),
                bounds[1].min(y),
                bounds[2].max(x),
                bounds[3].max(y),
            ];
        }
        if let Some(map) = &mut heat {
            map.extend_from_slice(&if changed {
                [255, delta, 0, 255]
            } else {
                [0, 0, 0, 255]
            });
        }
    }
    if let (Some(path), Some(map)) = (save, heat) {
        write_png(path, width, height, &map)?;
    }
    let channels = total_pixels as f64 * 4.;
    Ok(Metrics {
        width,
        height,
        total_pixels,
        changed_pixels,
        changed_ratio: changed_pixels as f64 / total_pixels as f64,
        max_abs_diff,
        max_abs_diff_normalized: f64::from(max_abs_diff) / 255.,
        mae: sum as f64 / channels / 255.,
        psnr_db: (squared > 0).then(|| 10. * (255. * 255. * channels / squared as f64).log10()),
        changed_bbox: (changed_pixels > 0).then_some(bounds),
    })
}
#[derive(Serialize, PartialEq)]
struct Counts {
    draw_count: u64,
    dispatch_count: u64,
    pass_count: u64,
    resource_count: u64,
}
fn extract(
    manager: &Manager<'_>,
    capture: &Path,
    png: &Path,
    eid: Option<u32>,
    rt: u32,
) -> Result<Counts> {
    let session = manager.open(Some(capture), false, true)?;
    let result = (|| {
        let info = manager.rpc(&session, methods::INFO, json!({}))?;
        let passes = manager.rpc(&session, methods::PASSES, json!({}))?;
        let count = |key: &str| {
            info[key]
                .as_u64()
                .ok_or_else(|| format!("missing {key} in info"))
        };
        let pass_count = passes
            .get("passes")
            .unwrap_or(&passes)
            .as_array()
            .map(|v| v.len() as u64)
            .or_else(|| info["pass_count"].as_u64())
            .ok_or("missing pass count")?;
        let counts = Counts {
            draw_count: count("draw_count")?,
            dispatch_count: count("dispatch_count")?,
            resource_count: count("resource_count")?,
            pass_count,
        };
        manager.rpc(&session, methods::SAVE_RT, rt_params(png, eid, rt)?)?;
        Ok(counts)
    })();
    if session.launched {
        let close_res = manager.close_key(&session.key, Some(&session.record.instance_id));
        if result.is_ok() {
            close_res?;
        }
    }
    result
}
pub fn run(manager: &Manager<'_>, args: &Diff) -> Result<(Value, bool)> {
    if args.tolerance > 1. {
        return Err("--tolerance must be in [0,1]".into());
    }
    let tmp = Scratch::new(&manager.root)?;
    let a = tmp.0.join("a.png");
    let b = tmp.0.join("b.png");
    let left = extract(manager, &args.rdc_a, &a, args.eid_a, args.rt)?;
    let right = extract(manager, &args.rdc_b, &b, args.eid_b, args.rt)?;
    let metrics = compare(&a, &b, args.tolerance, args.save_diff.as_deref())?;
    let pass = metrics.changed_pixels == 0 && (args.pixel_only || left == right);
    let mut report = json!(metrics);
    report["structure"] = json!({"a":left,"b":right,"equal":left==right});
    report["pass"] = json!(pass);
    Ok((report, pass))
}
