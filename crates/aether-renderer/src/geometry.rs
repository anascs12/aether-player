//! Video placement maths: where the picture goes in the view (aspect ratio,
//! crop, zoom, rotation) and how output coordinates map to texture
//! coordinates. Pure functions, unit-tested without a GPU.

use aether_core::player::{AspectMode, PictureSettings};

/// An axis-aligned rectangle (in whatever unit the caller uses).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// Total clockwise rotation: container rotation plus the user's.
pub fn total_rotation(stream_rotation: u32, picture: &PictureSettings) -> u32 {
    (stream_rotation + picture.rotation) % 360 / 90 * 90
}

/// Aspect ratio (w/h) of the picture as displayed.
pub fn display_aspect(
    source_aspect: f64,
    rotation: u32,
    picture: &PictureSettings,
    view: Rect,
) -> f64 {
    let [l, t, r, b] = picture.crop.map(f64::from);
    let fx = (1.0 - l - r).max(0.05);
    let fy = (1.0 - t - b).max(0.05);
    let cropped = source_aspect.max(1e-3) * fx / fy;
    let rotated = if rotation % 180 == 90 {
        1.0 / cropped
    } else {
        cropped
    };
    match picture.aspect {
        AspectMode::Auto => rotated,
        AspectMode::Ratio(a, b) if a > 0 && b > 0 => a as f64 / b as f64,
        AspectMode::Ratio(..) => rotated,
        AspectMode::Fill => (view.w.max(1.0) / view.h.max(1.0)) as f64,
    }
}

/// The rectangle the picture occupies: fitted inside `view`, centred, then
/// scaled by the zoom factor (zoom > 1 overflows and is clipped by the caller).
pub fn video_rect(view: Rect, aspect: f64, zoom: f32) -> Rect {
    if view.w <= 0.0 || view.h <= 0.0 {
        return Rect {
            x: view.x,
            y: view.y,
            w: 0.0,
            h: 0.0,
        };
    }
    let va = (view.w / view.h) as f64;
    let (mut w, mut h) = if aspect > va {
        (view.w, (view.w as f64 / aspect) as f32)
    } else {
        ((view.h as f64 * aspect) as f32, view.h)
    };
    let z = if zoom.is_finite() {
        zoom.clamp(0.25, 8.0)
    } else {
        1.0
    };
    w *= z;
    h *= z;
    let (cx, cy) = view.center();
    Rect {
        x: cx - w / 2.0,
        y: cy - h / 2.0,
        w,
        h,
    }
}

/// Affine map from output coordinates (u, v ∈ [0, 1], v down) to texture
/// coordinates: rows `[a, b, c]` with `tex = a·u + b·v + c`.
pub fn uv_transform(rotation: u32, picture: &PictureSettings) -> [[f32; 3]; 2] {
    // Compose in output→texture order: flip, then rotation, then crop.
    let compose = |m: [[f32; 3]; 2], n: [[f32; 3]; 2]| -> [[f32; 3]; 2] {
        // Result applies `m` first, then `n`.
        let mut r = [[0.0f32; 3]; 2];
        for (i, row) in n.iter().enumerate() {
            r[i][0] = row[0] * m[0][0] + row[1] * m[1][0];
            r[i][1] = row[0] * m[0][1] + row[1] * m[1][1];
            r[i][2] = row[0] * m[0][2] + row[1] * m[1][2] + row[2];
        }
        r
    };
    let mut m = [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0]];
    if picture.flip_h {
        m = compose(m, [[-1.0, 0.0, 1.0], [0.0, 1.0, 0.0]]);
    }
    if picture.flip_v {
        m = compose(m, [[1.0, 0.0, 0.0], [0.0, -1.0, 1.0]]);
    }
    // Displayed point (u, v) of a picture rotated clockwise comes from:
    //  90°: (v, 1-u)   180°: (1-u, 1-v)   270°: (1-v, u)
    let rot = match rotation % 360 {
        90 => [[0.0, 1.0, 0.0], [-1.0, 0.0, 1.0]],
        180 => [[-1.0, 0.0, 1.0], [0.0, -1.0, 1.0]],
        270 => [[0.0, -1.0, 1.0], [1.0, 0.0, 0.0]],
        _ => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    };
    m = compose(m, rot);
    let [l, t, r, b] = picture.crop;
    let crop = [
        [(1.0 - l - r).max(0.05), 0.0, l],
        [0.0, (1.0 - t - b).max(0.05), t],
    ];
    compose(m, crop)
}

/// Applies a [`uv_transform`] matrix.
pub fn apply(m: &[[f32; 3]; 2], u: f32, v: f32) -> (f32, f32) {
    (
        m[0][0] * u + m[0][1] * v + m[0][2],
        m[1][0] * u + m[1][1] * v + m[1][2],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1600.0,
        h: 900.0,
    };

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5
    }

    #[test]
    fn letterboxes_and_pillarboxes() {
        let wide = video_rect(VIEW, 2.39, 1.0);
        assert_eq!(wide.w, 1600.0);
        assert!((wide.h - 669.46).abs() < 0.1);
        assert!((wide.y - (900.0 - wide.h) / 2.0).abs() < 1e-3);
        let tall = video_rect(VIEW, 4.0 / 3.0, 1.0);
        assert_eq!(tall.h, 900.0);
        assert_eq!(tall.w, 1200.0);
        assert_eq!(tall.x, 200.0);
        let zoomed = video_rect(VIEW, 16.0 / 9.0, 2.0);
        assert_eq!((zoomed.w, zoomed.h), (3200.0, 1800.0));
        assert_eq!(zoomed.center(), VIEW.center());
        assert_eq!(video_rect(Rect { w: 0.0, ..VIEW }, 1.0, 1.0).w, 0.0);
    }

    #[test]
    fn aspect_accounts_for_crop_rotation_and_overrides() {
        let p = PictureSettings::default();
        assert!((display_aspect(16.0 / 9.0, 0, &p, VIEW) - 16.0 / 9.0).abs() < 1e-9);
        assert!((display_aspect(16.0 / 9.0, 90, &p, VIEW) - 9.0 / 16.0).abs() < 1e-9);
        let cropped = PictureSettings {
            crop: [0.125, 0.0, 0.125, 0.0],
            ..p
        };
        assert!((display_aspect(16.0 / 9.0, 0, &cropped, VIEW) - 4.0 / 3.0).abs() < 1e-6);
        let forced = PictureSettings {
            aspect: AspectMode::Ratio(4, 3),
            ..p
        };
        assert!((display_aspect(16.0 / 9.0, 0, &forced, VIEW) - 4.0 / 3.0).abs() < 1e-9);
        let fill = PictureSettings {
            aspect: AspectMode::Fill,
            ..p
        };
        assert!((display_aspect(1.0, 0, &fill, VIEW) - 16.0 / 9.0).abs() < 1e-6);
        assert_eq!(
            total_rotation(270, &PictureSettings { rotation: 180, ..p }),
            90
        );
    }

    #[test]
    fn uv_maps_corners_for_each_rotation() {
        let p = PictureSettings::default();
        let id = uv_transform(0, &p);
        assert!(close(apply(&id, 0.0, 0.0), (0.0, 0.0)));
        assert!(close(apply(&id, 1.0, 1.0), (1.0, 1.0)));
        // 90° clockwise: displayed top-right shows the source's top-left.
        let r90 = uv_transform(90, &p);
        assert!(close(apply(&r90, 1.0, 0.0), (0.0, 0.0)));
        assert!(close(apply(&r90, 0.0, 0.0), (0.0, 1.0)));
        let r180 = uv_transform(180, &p);
        assert!(close(apply(&r180, 0.0, 0.0), (1.0, 1.0)));
        let r270 = uv_transform(270, &p);
        assert!(close(apply(&r270, 0.0, 1.0), (0.0, 0.0)));
        // Horizontal flip mirrors u before rotation.
        let fh = uv_transform(0, &PictureSettings { flip_h: true, ..p });
        assert!(close(apply(&fh, 0.0, 0.25), (1.0, 0.25)));
        // Crop restricts the sampled region.
        let c = uv_transform(
            0,
            &PictureSettings {
                crop: [0.1, 0.2, 0.3, 0.0],
                ..p
            },
        );
        assert!(close(apply(&c, 0.0, 0.0), (0.1, 0.2)));
        assert!(close(apply(&c, 1.0, 1.0), (0.7, 1.0)));
    }
}
