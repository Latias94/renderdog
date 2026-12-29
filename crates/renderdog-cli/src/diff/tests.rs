use super::*;
use std::process::ExitCode;
#[test]
fn identical_changed_tolerance_and_heatmap() {
    let dir = Scratch::new(&std::env::temp_dir()).unwrap();
    let a = dir.0.join("a.png");
    let b = dir.0.join("b.png");
    let heat = dir.0.join("heat.png");
    let mut raw = vec![0; 4 * 3 * 4];
    write_png(&a, 4, 3, &raw).unwrap();
    let m = compare(&a, &a, 0., None).unwrap();
    assert_eq!(m.changed_bbox, None);
    assert_eq!(m.psnr_db, None);
    assert_eq!(m.mae, 0.);
    assert_eq!(crate::finish(Ok(m.changed_pixels == 0)), ExitCode::SUCCESS);
    for y in 1..3 {
        for x in 1..3 {
            raw[(y * 4 + x) * 4] = 128;
        }
    }
    write_png(&b, 4, 3, &raw).unwrap();
    let m = compare(&a, &b, 0., Some(&heat)).unwrap();
    assert_eq!(m.changed_pixels, 4);
    assert_eq!(m.max_abs_diff, 128);
    assert_eq!(m.changed_ratio, 1. / 3.);
    assert_eq!(m.mae, 512. / 48. / 255.);
    assert_eq!(m.changed_bbox, Some([1, 1, 2, 2]));
    assert!(m.psnr_db.unwrap().is_finite());
    assert_eq!(crate::finish(Ok(m.changed_pixels == 0)), ExitCode::FAILURE);
    let image = decode(&heat).unwrap();
    assert_eq!(&image.data[20..24], &[255, 128, 0, 255]);
    assert_eq!(
        compare(&a, &b, 128. / 255., None).unwrap().changed_pixels,
        0
    );
    write_png(&b, 3, 4, &raw).unwrap();
    assert_eq!(
        crate::finish(compare(&a, &b, 0., None).map(|_| true)),
        ExitCode::from(2)
    );
}
#[test]
fn expands_all_color_types() {
    let dir = Scratch::new(&std::env::temp_dir()).unwrap();
    let path = dir.0.join("test.png");
    for (color, data, expected) in [
        (ColorType::Grayscale, vec![9], [9, 9, 9, 255]),
        (ColorType::GrayscaleAlpha, vec![9, 2], [9, 9, 9, 2]),
        (ColorType::Rgb, vec![1, 2, 3], [1, 2, 3, 255]),
        (ColorType::Rgba, vec![1, 2, 3, 4], [1, 2, 3, 4]),
    ] {
        let mut enc = png::Encoder::new(File::create(&path).unwrap(), 1, 1);
        enc.set_color(color);
        enc.set_depth(BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&data).unwrap();
        assert_eq!(decode(&path).unwrap().data, expected);
    }
}
