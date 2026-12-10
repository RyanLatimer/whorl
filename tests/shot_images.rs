//! Screenshots of pictures in a day. Run with `cargo test --features shots --test shot_images -- --ignored`, and
//! it writes `target/shots/images.png`.

mod shot;

use rune::ClipboardImage;
use shot::Shot;

const DAY: &str = "\
The first proper frost of the year. I walked down to the river before work, the long way, because the bus would have been quicker and I wanted to see whether the path was still there.

![](Attachments/2026-12-09-081502.png)

It was. The grass was white at the edges and the river was low and very clear, so you could see the stones on the bottom. A man with two dogs said good morning as if we did this every day.

- The light came in flat across the water and made everything look lit from underneath.
  - ![](Attachments/2026-12-09-081511.png)
- Nobody on the bus has said good morning to me in four years.

Somewhere around the bridge I stopped thinking about the report and just looked at the water. It turned up on its own, whole, the way it used to.
";

/// A landscape at dawn, drawn in code: a sky going from deep blue to amber, a low sun, and hills
/// in layers that get darker towards the front, with the river below them.
fn landscape(w: u32, h: u32) -> Vec<u8> {
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
    let ridges: [(f32, f32, f32, [f32; 3]); 3] = [
        (0.52, 0.06, 2.1, [96.0, 92.0, 128.0]),
        (0.60, 0.05, 3.3, [52.0, 66.0, 84.0]),
        (0.72, 0.035, 4.7, [22.0, 38.0, 42.0]),
    ];
    let horizon = 0.66;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let sky = |v: f32| mix([34.0, 52.0, 104.0], [248.0, 178.0, 122.0], (v / horizon).powf(1.6));
            let mut c = sky(v.min(horizon));
            // A sun low over the far hills, with a soft halo.
            let d = ((u - 0.68) * 1.5).hypot(v - 0.5);
            c = mix(c, [255.0, 236.0, 196.0], (1.0 - d / 0.07).clamp(0.0, 1.0));
            c = mix(c, [255.0, 190.0, 130.0], (0.5 - d / 0.45).clamp(0.0, 1.0) * 0.35);
            for (base, amp, freq, color) in ridges {
                let top = base - amp * (0.6 * (u * freq * std::f32::consts::TAU).sin() + 0.4 * (u * freq * 2.9 + 1.3).sin());
                if v > top {
                    let shade = mix(color, [color[0] * 0.5, color[1] * 0.5, color[2] * 0.5], (v - top) * 1.2);
                    c = if v > top + 0.01 { shade } else { mix(c, shade, 0.5) };
                }
            }
            // The river, mirroring the sky a little.
            if v > 0.8 {
                c = mix([40.0, 64.0, 80.0], [150.0, 120.0, 130.0], (v - 0.8) * 4.0 + 0.2 * (u * 40.0).sin().abs());
            }
            rgba.extend(c.map(|k| k.clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    ClipboardImage::from_rgba(w, h, &rgba).expect("a picture").png().to_vec()
}

#[test]
#[ignore]
fn images() {
    let mut s = Shot::new("images", &[("TODAY.whorl", DAY)], false);
    // The pictures are written after the day has opened, so the page is laid out again to find them.
    let folder = s.folder.join("Attachments");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("2026-12-09-081502.png"), landscape(1200, 800)).unwrap();
    std::fs::write(folder.join("2026-12-09-081511.png"), landscape(600, 400)).unwrap();
    s.rt.update(|s, _| s.listed += 1);
    s.save("images");
}
