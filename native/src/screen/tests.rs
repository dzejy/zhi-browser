use super::*;
use image::Rgba;

fn pic(w: u32, h: u32) -> Arc<pixels::Raw> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, 187, 255]));
    Arc::new(pixels::Raw {
        img,
        memory: pixels::Reservation::claim(w as u64 * h as u64).unwrap(),
    })
}
fn mark(brush: Brush, a: Pt, b: Pt) -> Mark {
    Mark {
        brush,
        path: vec![a, b],
        rgb: 0xff7700,
        weight: 4,
        text: "雪线".into(),
    }
}
#[test]
fn selection_uses_only_this_crop_and_hides_raw_bytes() {
    for dpi in [1., 1.25, 1.5, 1.75, 2., 2.5] {
        let surface = rect(118. / dpi, 246. / dpi, 1600. / dpi, 1200. / dpi);
        let box_ = rect(
            surface.x + 100. / dpi,
            surface.y + 100. / dpi,
            900. / dpi,
            600. / dpi,
        );
        let (p, q) = input::crop_points(surface, box_, 1600, 1200).unwrap();
        assert!((99..=100).contains(&p.0) && (999..=1000).contains(&q.0));
        assert!((99..=100).contains(&p.1) && (699..=700).contains(&q.1));
        assert!(input::crop_points(surface, rect(1., 3., 16., 30.), 1600, 1200).is_err());
    }
    let img = pic(120, 110);
    let a = mark(Brush::Crop, (101, 101), (10, 5));
    let b = mark(Brush::Mask, (0, 0), (22, 25));
    let c = mark(Brush::Pixel, (54, 46), (88, 80));
    let flat = pixels::flatten(img.clone(), vec![a, b, c], vec![]).unwrap();
    assert_eq!((flat.w, flat.h), (92, 97));
    let out = image::load_from_memory(&flat.png).unwrap().into_rgba8();
    for j in 0..=25 {
        for i in 0..=22 {
            assert_eq!(out.get_pixel(i, j).0, [29, 33, 43, 255])
        }
    }
    assert_eq!(out.get_pixel(54, 46), out.get_pixel(69, 61));
    assert_eq!(out.get_pixel(23, 0), img.img.get_pixel(33, 5));
    let reduced = pixels::decode(Input::Note(flat.png.to_vec())).unwrap();
    assert_eq!(reduced.original.img, out);
    assert_eq!(reduced.marks.len(), 0);
    assert_eq!(img.img.get_pixel(10, 5).0, [10, 5, 187, 255]);
}
#[test]
fn limits_and_degenerate_selection() {
    let img = pic(12, 24);
    assert!(pixels::flatten(img.clone(), vec![mark(Brush::Crop, (0, 5), (4, 5))], vec![]).is_err());
    assert!(
        pixels::flatten(
            img.clone(),
            vec![mark(Brush::Arrow, (6, 4), (15, 23))],
            vec![]
        )
        .is_err()
    );
    assert!(pixels::flatten(img, vec![mark(Brush::Mask, (6, 4), (11, 23)); 65], vec![]).is_err());
    assert!(pixels::decode(Input::Body("////".into())).is_err());
    assert!(pixels::decode(Input::Note(vec![0; 127])).is_err());
}
#[test]
fn editing_leaves_long_capture_tiled_without_missing_rows() {
    let img = pic(224, 4700);
    let mut marks = vec![];
    for (i, tool) in [
        Brush::Frame,
        Brush::Pen,
        Brush::Light,
        Brush::Mask,
        Brush::Text,
        Brush::Arrow,
    ]
    .into_iter()
    .enumerate()
    {
        let y = (i * 95) as u32 + 3050;
        marks.push(mark(tool, (12, y), (210, y + 88)))
    }
    let flat = pixels::flatten(img.clone(), marks, vec![]).unwrap();
    assert_eq!(flat.tiles.len(), 4);
    assert_eq!(
        flat.tiles.iter().map(|(_, v)| v.height()).sum::<u32>(),
        4700
    );
    let out = image::load_from_memory(&flat.png).unwrap().into_rgba8();
    for i in 0..6 {
        let start = 3050 + 95 * i;
        assert!(
            (start..start + 92)
                .any(|j| (10..212).any(|x| out.get_pixel(x, j) != img.img.get_pixel(x, j)))
        );
    }
    assert_eq!(out.get_pixel(0, 4699), img.img.get_pixel(0, 4699))
}
