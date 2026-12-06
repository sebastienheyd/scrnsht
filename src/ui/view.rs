//! Mapping between the drawing area and the image pixels.

use crate::model::Point;

/// Height taken by the toolbars and button bars.
const CHROME_H: i32 = 120;
/// Width taken by the side margins.
const CHROME_W: i32 = 24;
const MIN_W: i32 = 560;
const MIN_H: i32 = 400;

/// Placement of the image in the drawing area: screen point = image × scale + (ox, oy).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f64,
    pub ox: f64,
    pub oy: f64,
}

impl View {
    /// Shrinks the image to fit the area, never enlarging it beyond its real
    /// size, and centers it. `device_scale` is the monitor scale factor,
    /// fractional included: at 2, one logical pixel covers two image pixels.
    pub fn fit(img_w: f64, img_h: f64, area_w: f64, area_h: f64, device_scale: f64) -> View {
        let scale = (area_w / img_w)
            .min(area_h / img_h)
            .min(1.0 / device_scale.max(1.0));
        View {
            scale,
            ox: (area_w - img_w * scale) / 2.0,
            oy: (area_h - img_h * scale) / 2.0,
        }
    }

    /// Image point under the point `(wx, wy)` of the drawing area.
    pub fn to_image(self, wx: f64, wy: f64) -> Point {
        Point {
            x: (wx - self.ox) / self.scale,
            y: (wy - self.oy) / self.scale,
        }
    }
}

/// Initial window size in logical pixels: the image at its real size plus the
/// bars, capped at 90% of the screen, with a usable minimum.
pub fn initial_window_size(
    img_w: i32,
    img_h: i32,
    mon_w: i32,
    mon_h: i32,
    device_scale: f64,
) -> (i32, i32) {
    let s = device_scale.max(1.0);
    let img_w = (f64::from(img_w) / s).ceil() as i32;
    let img_h = (f64::from(img_h) / s).ceil() as i32;
    let max_w = mon_w * 9 / 10;
    let max_h = mon_h * 9 / 10;
    (
        (img_w + CHROME_W).min(max_w).max(MIN_W),
        (img_h + CHROME_H).min(max_h).max(MIN_H),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn view_maps_widget_to_image_coordinates() {
        let v = View::fit(3840., 2160., 1280., 720., 1.0);
        assert!(close(v.scale, 1.0 / 3.0));
        let p = v.to_image(640., 360.);
        assert!(close(p.x, 1920.) && close(p.y, 1080.), "{p:?}");

        let v = View::fit(1000., 500., 1000., 1000., 1.0);
        assert!(close(v.scale, 1.0));
        assert!(close(v.oy, 250.));
        let p = v.to_image(0., 250.);
        assert!(close(p.x, 0.) && close(p.y, 0.), "{p:?}");
    }

    #[test]
    fn window_size_clamps_small_and_huge_captures() {
        assert_eq!(initial_window_size(10, 10, 1920, 1080, 1.0), (560, 400));
        assert_eq!(
            initial_window_size(7680, 2160, 1920, 1080, 1.0),
            (1728, 972)
        );
    }

    #[test]
    fn hidpi_shows_image_at_physical_size() {
        // Scale factor 2 screen: 1200×800 image pixels = 600×400 logical pixels.
        let v = View::fit(1200., 800., 1000., 1000., 2.0);
        assert!(close(v.scale, 0.5));
        assert_eq!(initial_window_size(1200, 800, 1920, 1080, 2.0), (624, 520));
    }

    #[test]
    fn fractional_scale_uses_exact_factor() {
        // 125%: 1500×1000 image pixels = 1200×800 logical pixels.
        let v = View::fit(1500., 1000., 2000., 2000., 1.25);
        assert!(close(v.scale, 0.8));
        assert_eq!(
            initial_window_size(1500, 1000, 2048, 1152, 1.25),
            (1224, 920)
        );
    }
}
