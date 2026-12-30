//! Pure picture placement arithmetic shared by the GPU window and CRT Looks.
//!
//! Handles arbitrary canvas dimensions and target screen aspect ratios, with
//! convenience helpers for a `384x224` arcade frame on a `4:3` monitor.

/// Default arcade canvas size.
pub const DEFAULT_CANVAS: (u32, u32) = (384, 224);
/// Default arcade monitor aspect ratio.
pub const DEFAULT_SCREEN: (u32, u32) = (4, 3);
/// Maximum windowed integer scale offered to callers.
pub const MAX_SCALE: u8 = 20;
/// Margin reserved for window chrome and taskbar when fitting a windowed scale.
const WORK_AREA_MARGIN: u32 = 120;

/// How the game picture is fitted inside the window surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Aspect {
    /// Target screen shape (`4:3` for arcade) at the largest whole-number
    /// vertical scale that fits.
    #[default]
    True4x3,
    /// Each pixel a whole number wide, nearest to the target screen shape.
    Integer4x3,
    /// Square pixels at the largest whole-number scale that fits.
    Square,
    /// Target screen shape filling the surface height (or width when narrower
    /// than the target shape). Rows are smoothed when non-integer.
    Fill,
    /// Stretched across the entire surface with no bars.
    Stretch,
}

impl Aspect {
    /// Alias matching `Screen` wording for callers supporting arbitrary boards.
    pub const SCREEN: Aspect = Aspect::True4x3;

    pub const ALL: [Aspect; 5] = [
        Aspect::True4x3,
        Aspect::Integer4x3,
        Aspect::Square,
        Aspect::Fill,
        Aspect::Stretch,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Aspect::True4x3 => "TRUE 4:3",
            Aspect::Integer4x3 => "4:3 INTEGER",
            Aspect::Square => "SQUARE PIXELS",
            Aspect::Fill => "FILL",
            Aspect::Stretch => "STRETCH",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Aspect::True4x3 => "true_4_3",
            Aspect::Integer4x3 => "integer_4_3",
            Aspect::Square => "square",
            Aspect::Fill => "fill",
            Aspect::Stretch => "stretch",
        }
    }

    pub fn from_slug(s: &str) -> Option<Aspect> {
        Aspect::ALL.into_iter().find(|a| a.slug() == s)
    }
}

/// Picture rectangle on a surface, in surface pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureRect {
    pub origin: (i32, i32),
    pub size: (u32, u32),
    /// Whole-number vertical scale (or floor under `Fill`/`Stretch`).
    pub scale: u32,
}

impl PictureRect {
    /// Whether `size.0` is an exact multiple of `canvas_width`.
    pub fn crisp_across_for(&self, canvas_width: u32) -> bool {
        canvas_width > 0 && self.size.0.is_multiple_of(canvas_width)
    }

    /// Whether `size.1` is an exact multiple of `canvas_height`.
    pub fn crisp_down_for(&self, canvas_height: u32) -> bool {
        canvas_height > 0 && self.size.1.is_multiple_of(canvas_height)
    }

    /// Whether the rectangle needs no resampling along either axis for `canvas`.
    pub fn crisp_for(&self, canvas: (u32, u32)) -> bool {
        self.crisp_across_for(canvas.0) && self.crisp_down_for(canvas.1)
    }

    /// Convenience check against [`DEFAULT_CANVAS`].
    pub fn crisp_across(&self) -> bool {
        self.crisp_across_for(DEFAULT_CANVAS.0)
    }

    /// Convenience check against [`DEFAULT_CANVAS`].
    pub fn crisp_down(&self) -> bool {
        self.crisp_down_for(DEFAULT_CANVAS.1)
    }

    /// Convenience check against [`DEFAULT_CANVAS`].
    pub fn crisp(&self) -> bool {
        self.crisp_for(DEFAULT_CANVAS)
    }
}

/// Largest whole-number square-pixel scale of `canvas` centred on `surface`.
pub fn canvas_rect(surface: (u32, u32), canvas: (u32, u32)) -> ([i32; 2], [u32; 2]) {
    let (cw, ch) = (canvas.0.max(1), canvas.1.max(1));
    let scale = (surface.0 / cw).min(surface.1 / ch).max(1);
    let size = [cw * scale, ch * scale];
    let origin = [
        (surface.0 as i32 - size[0] as i32) / 2,
        (surface.1 as i32 - size[1] as i32) / 2,
    ];
    (origin, size)
}

/// Width of `canvas` at vertical `scale` on a monitor of shape `screen`.
pub fn picture_width_for(
    scale: u32,
    canvas: (u32, u32),
    screen: (u32, u32),
    aspect: Aspect,
) -> u32 {
    let (cw, ch) = (canvas.0.max(1), canvas.1.max(1));
    let (sw, sh) = (u64::from(screen.0.max(1)), u64::from(screen.1.max(1)));
    match aspect {
        Aspect::True4x3 | Aspect::Fill | Aspect::Stretch => {
            ((u64::from(ch * scale) * sw * 2 + sh) / (sh * 2)) as u32
        }
        Aspect::Integer4x3 => {
            let par_num = u64::from(ch) * sw;
            let par_den = u64::from(cw) * sh;
            let wide = ((u64::from(scale) * par_num * 2 + par_den) / (par_den * 2)).max(1) as u32;
            cw * wide
        }
        Aspect::Square => cw * scale,
    }
}

/// Width of [`DEFAULT_CANVAS`] on [`DEFAULT_SCREEN`] at vertical `scale`.
pub fn picture_width(scale: u32, aspect: Aspect) -> u32 {
    if matches!(aspect, Aspect::True4x3 | Aspect::Fill | Aspect::Stretch) {
        return (DEFAULT_CANVAS.1 * scale * 4 + 1) / 3;
    }
    if aspect == Aspect::Integer4x3 {
        return DEFAULT_CANVAS.0 * ((scale * 7 + 4) / 9).max(1);
    }
    DEFAULT_CANVAS.0 * scale
}

/// Largest windowed vertical scale fitting `monitor` in `aspect`.
pub fn fit_scale_for(
    monitor: Option<(u32, u32)>,
    canvas: (u32, u32),
    screen: (u32, u32),
    aspect: Aspect,
) -> u32 {
    let Some((w, h)) = monitor else { return 4 };
    let ch = canvas.1.max(1);
    (1..=u32::from(MAX_SCALE))
        .rev()
        .find(|&s| {
            picture_width_for(s, canvas, screen, aspect) <= w
                && ch * s + WORK_AREA_MARGIN <= h
        })
        .unwrap_or(1)
}

/// Largest windowed vertical scale for [`DEFAULT_CANVAS`] on [`DEFAULT_SCREEN`].
pub fn fit_scale(monitor: Option<(u32, u32)>, aspect: Aspect) -> u32 {
    fit_scale_for(monitor, DEFAULT_CANVAS, DEFAULT_SCREEN, aspect)
}

/// Place `canvas` (for monitor shape `screen`) on `surface` under `aspect`.
pub fn picture_rect_for(
    surface: (u32, u32),
    canvas: (u32, u32),
    screen: (u32, u32),
    aspect: Aspect,
) -> PictureRect {
    let (cw, ch) = (canvas.0.max(1), canvas.1.max(1));
    let (sw, sh) = (u64::from(screen.0.max(1)), u64::from(screen.1.max(1)));
    let centre = |s: u32, p: u32| (i64::from(s) - i64::from(p)) as i32 / 2;

    match aspect {
        Aspect::Stretch => PictureRect {
            origin: (0, 0),
            size: (surface.0.max(1), surface.1.max(1)),
            scale: (surface.1 / ch).max(1),
        },
        Aspect::Fill => {
            let wide_for = |height: u32| ((u64::from(height) * sw * 2 + sh) / (sh * 2)) as u32;
            let tall_for = |width: u32| ((u64::from(width) * sh * 2 + sw) / (sw * 2)) as u32;
            let (width, height) = if wide_for(surface.1) <= surface.0 {
                (wide_for(surface.1), surface.1)
            } else {
                (surface.0, tall_for(surface.0))
            };
            if height >= ch && width > 0 {
                return PictureRect {
                    origin: (centre(surface.0, width), centre(surface.1, height)),
                    size: (width, height),
                    scale: height / ch,
                };
            }
            picture_rect_for(surface, canvas, screen, Aspect::True4x3)
        }
        Aspect::Square => {
            let (origin, size) = canvas_rect(surface, (cw, ch));
            PictureRect {
                origin: (origin[0], origin[1]),
                size: (size[0], size[1]),
                scale: (size[1] / ch).max(1),
            }
        }
        Aspect::Integer4x3 => {
            let tall = (surface.1 / ch).max(1);
            let par_num = u64::from(ch) * sw;
            let par_den = u64::from(cw) * sh;
            let mut wide = ((u64::from(tall) * par_num * 2 + par_den) / (par_den * 2)).max(1) as u32;
            while wide > 1 && wide * cw > surface.0 {
                wide -= 1;
            }
            let width = wide.max(1) * cw;
            let height = ch * tall;
            PictureRect {
                origin: (centre(surface.0, width), centre(surface.1, height)),
                size: (width, height),
                scale: tall,
            }
        }
        Aspect::True4x3 => {
            let wide_for = |scale: u32| ((u64::from(ch * scale) * sw * 2 + sh) / (sh * 2)) as u32;
            let tall = (surface.1 / ch).max(1);
            let scale = (1..=tall)
                .rev()
                .find(|&s| wide_for(s) <= surface.0)
                .unwrap_or(1);
            let width = wide_for(scale);
            let height = ch * scale;
            PictureRect {
                origin: (centre(surface.0, width), centre(surface.1, height)),
                size: (width, height),
                scale,
            }
        }
    }
}

/// Place [`DEFAULT_CANVAS`] on [`DEFAULT_SCREEN`] inside `surface`.
pub fn picture_rect(surface: (u32, u32), aspect: Aspect) -> PictureRect {
    if aspect == Aspect::Fill {
        let wide = |height: u32| (height * 4 + 1) / 3;
        let (width, height) = if wide(surface.1) <= surface.0 {
            (wide(surface.1), surface.1)
        } else {
            (surface.0, (surface.0 * 3 + 2) / 4)
        };
        if height >= DEFAULT_CANVAS.1 {
            let centre = |s: u32, p: u32| (i64::from(s) - i64::from(p)) as i32 / 2;
            return PictureRect {
                origin: (centre(surface.0, width), centre(surface.1, height)),
                size: (width, height),
                scale: height / DEFAULT_CANVAS.1,
            };
        }
    }
    if matches!(aspect, Aspect::True4x3) {
        let tall = (surface.1 / DEFAULT_CANVAS.1).max(1);
        let scale = (1..=tall)
            .rev()
            .find(|&s| picture_width(s, aspect) <= surface.0)
            .unwrap_or(1);
        let width = picture_width(scale, aspect);
        let height = DEFAULT_CANVAS.1 * scale;
        let centre = |s: u32, p: u32| (i64::from(s) - i64::from(p)) as i32 / 2;
        return PictureRect {
            origin: (centre(surface.0, width), centre(surface.1, height)),
            size: (width, height),
            scale,
        };
    }
    picture_rect_for(surface, DEFAULT_CANVAS, DEFAULT_SCREEN, aspect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(surface: (u32, u32), aspect: Aspect) -> ((u32, u32), (i32, i32), u32) {
        let r = picture_rect(surface, aspect);
        (r.size, r.origin, r.scale)
    }

    #[test]
    fn common_resolutions_match_expected_rectangles() {
        assert_eq!(rect((3200, 2000), Aspect::True4x3), ((2389, 1792), (405, 104), 8));
        assert_eq!(rect((3200, 2000), Aspect::Integer4x3), ((2304, 1792), (448, 104), 8));
        assert_eq!(rect((3200, 2000), Aspect::Square), ((3072, 1792), (64, 104), 8));
        assert_eq!(rect((1920, 1080), Aspect::True4x3), ((1195, 896), (362, 92), 4));
        assert_eq!(rect((1920, 1080), Aspect::Integer4x3), ((1152, 896), (384, 92), 4));
        assert_eq!(rect((1920, 1080), Aspect::Square), ((1536, 896), (192, 92), 4));
        assert_eq!(rect((1920, 1080), Aspect::Fill), ((1440, 1080), (240, 0), 4));
        assert_eq!(rect((1920, 1080), Aspect::Stretch), ((1920, 1080), (0, 0), 4));
        assert_eq!(rect((2560, 1440), Aspect::True4x3), ((1792, 1344), (384, 48), 6));
        assert_eq!(rect((2560, 1440), Aspect::Fill), ((1920, 1440), (320, 0), 6));
        assert_eq!(rect((1280, 800), Aspect::Fill), ((1067, 800), (106, 0), 3));
        assert_eq!(rect((0, 0), Aspect::True4x3).2, 1);
    }

    #[test]
    fn fits_window_scale_and_arbitrary_board_shapes() {
        assert_eq!(fit_scale(Some((3200, 2000)), Aspect::True4x3), 8);
        assert_eq!(fit_scale(Some((1920, 1080)), Aspect::Square), 4);
        assert_eq!(fit_scale(Some((2560, 1440)), Aspect::True4x3), 5);
        assert_eq!(fit_scale(None, Aspect::Square), 4);

        let psp = picture_rect_for((1920, 1080), (480, 272), (480, 272), Aspect::True4x3);
        assert_eq!((psp.origin, psp.size), ((240, 132), (1440, 816)));
        assert_eq!(
            (psp.origin, psp.size),
            {
                let (o, s) = canvas_rect((1920, 1080), (480, 272));
                ((o[0], o[1]), (s[0], s[1]))
            }
        );
        let wide = picture_rect_for((1920, 1080), (512, 224), (16, 9), Aspect::True4x3);
        assert_eq!(wide.size.1, 896);
        assert_eq!(wide.size.0, 1593);
    }

    #[test]
    fn windows_at_own_scale_are_exact_and_small_windows_stay_safe() {
        for scale in 1..=4 {
            let size = (picture_width(scale, Aspect::True4x3), DEFAULT_CANVAS.1 * scale);
            assert_eq!(rect(size, Aspect::True4x3), (size, (0, 0), scale));
            assert_eq!(rect(size, Aspect::Fill), (size, (0, 0), scale));
        }
        assert_eq!(rect((300, 200), Aspect::Fill), rect((300, 200), Aspect::True4x3));
        assert_eq!(canvas_rect((300, 200), (384, 224)), ([-42, -12], [384, 224]));
    }
}
