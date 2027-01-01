//! The fast rasterizer against a slow exact one that follows the GPU's rules.
use egui::epaint::{ClippedPrimitive, ClippedShape, ImageData, Primitive};
use egui::{Color32, Mesh, Pos2, Rect, Stroke, StrokeKind, TextureId, pos2, vec2};

const SIZE: [usize; 2] = [240, 160];

/// Pixel centers, vertices snapped to 1/256, top-left rule, float colors, bilinear clamped textures.
fn reference(frame: &[ClippedPrimitive], textures: &[(TextureId, egui::ColorImage)], clear: [f64; 4]) -> Vec<[f64; 4]> {
    let mut out = vec![clear; SIZE[0] * SIZE[1]];
    for ClippedPrimitive { clip_rect, primitive } in frame {
        let Primitive::Mesh(mesh) = primitive else { continue };
        let image = &textures.iter().find(|(id, _)| *id == mesh.texture_id).unwrap().1;
        let texel = |x: f64, y: f64| {
            let at = |v: f64, n: usize| v.clamp(0.0, n as f64 - 1.0) as usize;
            image.pixels[at(x, image.size[0]) + at(y, image.size[1]) * image.size[0]].to_array().map(|c| f64::from(c) / 255.0)
        };
        for t in mesh.indices.chunks_exact(3) {
            let mut v = [0, 1, 2].map(|i| mesh.vertices[t[i] as usize]);
            let snap = |v: &egui::epaint::Vertex| [(v.pos.x * 256.0).round() as i64, (v.pos.y * 256.0).round() as i64];
            let edge = |a: [i64; 2], b: [i64; 2], p: [i64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
            if edge(snap(&v[0]), snap(&v[1]), snap(&v[2])) < 0 { v.swap(1, 2); }
            let s = v.map(|v| snap(&v));
            let area = edge(s[0], s[1], s[2]);
            if area == 0 { continue; }
            let (left, right) = (s.iter().map(|p| p[0]).min().unwrap() / 256 - 1, s.iter().map(|p| p[0]).max().unwrap() / 256 + 1);
            let (top, bottom) = (s.iter().map(|p| p[1]).min().unwrap() / 256 - 1, s.iter().map(|p| p[1]).max().unwrap() / 256 + 1);
            for y in top.max(clip_rect.min.y.round() as i64).max(0)..bottom.min(clip_rect.max.y.round() as i64 - 1).min(SIZE[1] as i64 - 1) + 1 {
                for x in left.max(clip_rect.min.x.round() as i64).max(0)..right.min(clip_rect.max.x.round() as i64 - 1).min(SIZE[0] as i64 - 1) + 1 {
                    let p = [x * 256 + 128, y * 256 + 128];
                    let w = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| {
                        let (dx, dy) = (s[b][0] - s[a][0], s[b][1] - s[a][1]);
                        // clockwise on screen: a left edge goes up, a top edge goes right
                        let owns = dy < 0 || dy == 0 && dx > 0;
                        (edge(s[a], s[b], p), owns)
                    });
                    if w.iter().any(|&(w, owns)| w < 0 || w == 0 && !owns) { continue; }
                    let b = w.map(|(w, _)| w as f64 / area as f64);
                    let mix = |f: &dyn Fn(usize) -> f64| b[0] * f(0) + b[1] * f(1) + b[2] * f(2);
                    let u = mix(&|i| f64::from(v[i].uv.x)) * image.size[0] as f64 - 0.5;
                    let t = mix(&|i| f64::from(v[i].uv.y)) * image.size[1] as f64 - 0.5;
                    let (fu, ft) = (u - u.floor(), t - t.floor());
                    let c = [texel(u.floor(), t.floor()), texel(u.floor() + 1.0, t.floor()), texel(u.floor(), t.floor() + 1.0), texel(u.floor() + 1.0, t.floor() + 1.0)];
                    let to = &mut out[x as usize + y as usize * SIZE[0]];
                    let color: [f64; 4] = std::array::from_fn(|k| {
                        let tex = (c[0][k] * (1.0 - fu) + c[1][k] * fu) * (1.0 - ft) + (c[2][k] * (1.0 - fu) + c[3][k] * fu) * ft;
                        tex * mix(&|i| f64::from(v[i].color.to_array()[k]) / 255.0)
                    });
                    for k in 0..4 { to[k] = (((color[k] + to[k] * (1.0 - color[3])) * 255.0).round() / 255.0).min(1.0); }
                }
            }
        }
    }
    out
}

fn compare(name: &str, shapes: Vec<egui::Shape>) -> i32 {
    let ctx = egui::Context::default();
    let texture_pixels: Vec<Color32> = (0..32 * 32).map(|i| Color32::from_rgb((i % 32 * 8) as u8, (i / 32 * 8) as u8, (i * 7 % 256) as u8)).collect();
    let picture = egui::ColorImage::new([32, 32], texture_pixels);
    let handle = ctx.load_texture("picture", picture, egui::TextureOptions::LINEAR);
    assert_eq!(handle.id(), TextureId::Managed(1));
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SIZE[0] as f32, SIZE[1] as f32))), ..Default::default() };
    let output = ctx.run_ui(input, |ui| {
        ui.ctx().layer_painter(egui::LayerId::background()).extend(shapes.clone());
    });
    let clip = Rect::from_min_max(pos2(3.0, 2.0), pos2(233.0, 155.0));
    let shapes = shapes.into_iter().map(|shape| ClippedShape { clip_rect: clip, shape }).collect();
    let frame = ctx.tessellate(shapes, 1.0);
    let mut raster = egui_cpu::Raster::default();
    let mut textures = Vec::new();
    for (id, delta) in &output.textures_delta.set {
        raster.update_texture(*id, delta);
        let ImageData::Color(image) = &delta.image;
        textures.push((*id, (**image).clone()));
    }
    let clear = [12u8, 12, 12, 245];
    let want = reference(&frame, &textures, clear.map(|c| f64::from(c) / 255.0));
    let mut worst = 0;
    for helpers in [0, 2] {
        let mut got = vec![[0u8; 4]; SIZE[0] * SIZE[1]];
        raster.draw(&mut got, SIZE, [clear[2], clear[1], clear[0], clear[3]], &frame, 1.0, helpers);
        let mut bad = Vec::new();
        for (i, (got, want)) in got.iter().zip(&want).enumerate() {
            let got = [got[2], got[1], got[0], got[3]];
            let off = (0..4).map(|k| (i32::from(got[k]) - (want[k] * 255.0).round() as i32).abs()).max().unwrap();
            worst = worst.max(off);
            if off > 2 { bad.push((off, i % SIZE[0], i / SIZE[0], got, want.map(|w| (w * 255.0).round() as u8))); }
        }
        bad.sort_by_key(|b| -b.0);
        println!("{name}, {helpers} helpers: worst {worst}, {} pixels off by more than 2 {:?}", bad.len(), &bad[..bad.len().min(4)]);
    }
    worst
}

#[test]
fn matches_the_reference() {
    let gray = Stroke::new(1.0, Color32::from_gray(45));
    let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
    let image = |rect: Rect, uv: Rect| { let mut m = Mesh::with_texture(TextureId::Managed(1)); m.add_rect_with_uv(rect, uv, Color32::from_white_alpha(200)); egui::Shape::mesh(m) };
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let mut turned = Mesh::with_texture(TextureId::Managed(1));
    turned.add_rect_with_uv(r(20.0, 20.0, 60.0, 50.0), full, Color32::WHITE);
    turned.rotate(egui::emath::Rot2::from_angle(std::f32::consts::FRAC_PI_2), pos2(50.0, 45.0));
    let mut corners = Mesh::default();
    for (x, y, c) in [(10.0, 10.0, Color32::RED), (90.0, 10.0, Color32::RED), (10.0, 90.0, Color32::RED), (90.0, 90.0, Color32::BLUE)] { corners.colored_vertex(pos2(x, y), c); }
    corners.add_triangle(0, 1, 2); corners.add_triangle(2, 1, 3);
    let cases: Vec<(&str, Vec<egui::Shape>)> = vec![
        ("rounded outline", vec![egui::Shape::rect_stroke(r(10.0, 10.0, 200.0, 80.0), 10.0, gray, StrokeKind::Inside), egui::Shape::rect_stroke(r(20.3, 100.6, 90.0, 40.0), 7.0, Stroke::new(1.5, Color32::RED), StrokeKind::Middle)]),
        ("filled", vec![egui::Shape::rect_filled(r(10.0, 10.0, 183.0, 38.0), 6.0, Color32::from_rgb(90, 170, 255)), egui::Shape::rect_filled(r(12.5, 60.5, 81.3, 38.7), 0.0, Color32::from_rgba_unmultiplied(200, 40, 40, 90))]),
        ("circles and lines", vec![egui::Shape::circle_stroke(pos2(40.0, 40.0), 7.3, Stroke::new(1.4, Color32::GRAY)), egui::Shape::circle_filled(pos2(90.2, 60.7), 30.0, Color32::GREEN), egui::Shape::line_segment([pos2(5.0, 150.0), pos2(230.0, 11.0)], Stroke::new(1.0, Color32::WHITE))]),
        ("image", vec![image(r(10.0, 10.0, 100.0, 70.0), full), image(r(120.4, 30.3, 32.0, 32.0), full)]),
        ("flipped image", vec![image(r(10.0, 10.0, 100.0, 70.0), Rect::from_min_max(pos2(1.0, 0.0), pos2(0.0, 1.0)))]),
        ("turned image", vec![egui::Shape::mesh(turned)]),
        ("rounded image", vec![egui::epaint::RectShape::filled(r(10.0, 10.0, 170.0, 90.0), 12.0, Color32::WHITE).with_texture(TextureId::Managed(1), full).into()]),
        ("one odd corner", vec![egui::Shape::mesh(corners)]),
    ];
    let worst: Vec<_> = cases.into_iter().map(|(name, shapes)| (name, compare(name, shapes))).collect();
    assert!(worst.iter().all(|(_, off)| *off <= 3), "{worst:?}");
}
