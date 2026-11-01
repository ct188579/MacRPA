//! 几何与坐标换算。
//!
//! **这是 RPA 里最高频的 bug 源**，必须严格区分三种坐标：
//!
//! | 来源 | 单位 | 原点 |
//! |---|---|---|
//! | AXPosition / AXSize | points（逻辑像素） | 主屏左上角 |
//! | CGEvent | points | 主屏左上角 |
//! | ScreenCaptureKit 输出 | pixels（物理像素） | 主屏左上角 |
//!
//! 换算规则：`pixels = points * scale`，其中 Retina 为 2.0、外接非 Retina 屏为 1.0。
//! 多显示器时副屏可能是**负坐标**（主屏左侧的屏幕 x < 0）。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn distance_to(self, other: Point) -> f64 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            origin: Point::new(x, y),
            size: Size::new(width, height),
        }
    }

    /// 元素中心点，合成鼠标事件时的默认落点。
    pub fn center(&self) -> Point {
        Point::new(
            self.origin.x + self.size.width / 2.0,
            self.origin.y + self.size.height / 2.0,
        )
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.origin.x
            && p.y >= self.origin.y
            && p.x <= self.origin.x + self.size.width
            && p.y <= self.origin.y + self.size.height
    }

    pub fn is_empty(&self) -> bool {
        self.size.is_empty()
    }
}

/// points → pixels（截图坐标系）
pub fn points_to_pixels(p: Point, scale: f64) -> Point {
    Point::new(p.x * scale, p.y * scale)
}

/// pixels → points（截图反查坐标时用）
pub fn pixels_to_points(p: Point, scale: f64) -> Point {
    Point::new(p.x / scale, p.y / scale)
}

/// 全局坐标 → 窗口内相对坐标
pub fn to_window_relative(p: Point, window_origin: Point) -> Point {
    Point::new(p.x - window_origin.x, p.y - window_origin.y)
}

/// 全局坐标 → 窗口内归一化坐标（0..1），用于抗分辨率/窗口尺寸变化的选择器。
pub fn to_window_normalized(p: Point, window: Rect) -> Point {
    if window.size.width <= 0.0 || window.size.height <= 0.0 {
        return Point::new(0.0, 0.0);
    }
    let rel = to_window_relative(p, window.origin);
    Point::new(rel.x / window.size.width, rel.y / window.size.height)
}

/// 归一化坐标 → 全局坐标
pub fn from_window_normalized(n: Point, window: Rect) -> Point {
    Point::new(
        window.origin.x + n.x * window.size.width,
        window.origin.y + n.y * window.size.height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "expected {b}, got {a}");
    }

    #[test]
    fn center_of_element() {
        let r = Rect::new(100.0, 200.0, 40.0, 20.0);
        let c = r.center();
        approx(c.x, 120.0);
        approx(c.y, 210.0);
    }

    #[test]
    fn retina_scale_conversion() {
        let p = Point::new(100.0, 50.0);
        let px = points_to_pixels(p, 2.0);
        approx(px.x, 200.0);
        approx(px.y, 100.0);
        let back = pixels_to_points(px, 2.0);
        approx(back.x, 100.0);
        approx(back.y, 50.0);
    }

    #[test]
    fn non_retina_external_display() {
        let p = Point::new(1440.0, 300.0);
        let px = points_to_pixels(p, 1.0);
        approx(px.x, 1440.0);
        approx(px.y, 300.0);
    }

    #[test]
    fn secondary_display_negative_origin() {
        // 副屏位于主屏左侧：AX 坐标为负
        let p = Point::new(-800.0, 100.0);
        let px = points_to_pixels(p, 2.0);
        approx(px.x, -1600.0);
        approx(px.y, 200.0);
    }

    #[test]
    fn window_relative_and_normalized() {
        let window = Rect::new(200.0, 100.0, 800.0, 600.0);
        let p = Point::new(600.0, 400.0);
        let rel = to_window_relative(p, window.origin);
        approx(rel.x, 400.0);
        approx(rel.y, 300.0);

        let n = to_window_normalized(p, window);
        approx(n.x, 0.5);
        approx(n.y, 0.5);

        let back = from_window_normalized(n, window);
        approx(back.x, 600.0);
        approx(back.y, 400.0);
    }

    #[test]
    fn zero_size_window_does_not_panic() {
        let window = Rect::new(0.0, 0.0, 0.0, 0.0);
        let n = to_window_normalized(Point::new(10.0, 10.0), window);
        approx(n.x, 0.0);
        approx(n.y, 0.0);
    }
}
