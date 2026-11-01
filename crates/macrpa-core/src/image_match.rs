//! 模板匹配：在一张截图里找一张小图。
//!
//! **为什么自己写**：这件事的核心算法只有三十行（滑窗 + 绝对差和）。引一个
//! 模板匹配库要连带处理它的内存布局、颜色空间、线程模型，而我们只需要
//! "给两张灰度图，告诉我小图在哪"。
//!
//! **为什么用 SAD 而不是归一化互相关**：模板和截图来自**同一块屏幕**，
//! 亮度、色深、缩放全都一致，互相关那点亮度不变性用不上；SAD 每个像素只有
//! 一次减法加绝对值，配"累计差超过当前最优就提前退出"在真实截图（绝大部分
//! 区域不匹配）上快一个数量级。
//!
//! **两级搜索**：大图先降采样粗扫（运算量降到 1/16），再回原图在粗结果附近
//! 精扫。1080p 里找 40×20 的按钮，整条链路在几十毫秒量级。

use std::path::Path;

use crate::error::{CoreError, CoreResult};

/// 8 位灰度图。截图和模板都先转成它再比。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Gray {
    pub fn new(w: usize, h: usize, px: Vec<u8>) -> Self {
        assert_eq!(px.len(), w * h, "灰度图尺寸与数据长度不一致");
        Self { w, h, px }
    }

    /// 读一张图（PNG / JPEG / BMP…）。格式按文件内容判断，不看扩展名。
    pub fn load(path: &Path) -> CoreResult<Self> {
        let img = image::open(path).map_err(|e| {
            CoreError::Other(format!("读图失败（{}）：{e}", path.display()))
        })?;
        let rgb = img.to_rgb8();
        let (w, h) = (rgb.width() as usize, rgb.height() as usize);
        Ok(Self::from_rgb(w, h, rgb.as_raw()))
    }

    /// RGB → 灰度。用 Rec.601 的整数近似（0.299 / 0.587 / 0.114）。
    ///
    /// 不追求色彩学正确，只要求**两张图用同一套权重**——这样同一个按钮在
    /// 模板图和截图里算出来的灰度值一致。
    pub fn from_rgb(w: usize, h: usize, rgb: &[u8]) -> Self {
        let mut px = Vec::with_capacity(w * h);
        for c in rgb.chunks_exact(3) {
            let g = (299 * c[0] as u32 + 587 * c[1] as u32 + 114 * c[2] as u32) / 1000;
            px.push(g.min(255) as u8);
        }
        Self { w, h, px }
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> u8 {
        self.px[y * self.w + x]
    }
}

/// 命中结果。坐标是**左上角**，单位与输入图一致（像素）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub x: usize,
    pub y: usize,
    /// 0.0–1.0，1.0 = 逐像素完全一致
    pub score: f64,
}

/// 在大图 `hay` 里找小图 `tpl`。
///
/// `threshold` 是分数下限（0–1）。返回的是**最匹配的一处**；没到门槛返回 `None`。
pub fn find(hay: &Gray, tpl: &Gray, threshold: f64) -> Option<Found> {
    if tpl.w == 0 || tpl.h == 0 || tpl.w > hay.w || tpl.h > hay.h {
        return None;
    }
    let f = factor_for(hay, tpl);
    let best = if f > 1 {
        let (ch, ct) = (downsample(hay, f), downsample(tpl, f));
        let coarse = scan(&ch, &ct, 0, 0, ch.w - ct.w, ch.h - ct.h);
        // 粗扫连门槛低 10 分都够不着，这张图里基本没有它——别浪费精扫
        if coarse.score < (threshold - 0.10).max(0.0) {
            return None;
        }
        let (bx, by) = (coarse.x * f, coarse.y * f);
        let pad = f * 2;
        let x0 = bx.saturating_sub(pad);
        let y0 = by.saturating_sub(pad);
        let x1 = (bx + pad).min(hay.w - tpl.w);
        let y1 = (by + pad).min(hay.h - tpl.h);
        scan(hay, tpl, x0, y0, x1, y1)
    } else {
        scan(hay, tpl, 0, 0, hay.w - tpl.w, hay.h - tpl.h)
    };
    (best.score >= threshold).then_some(Found {
        x: best.x,
        y: best.y,
        score: best.score,
    })
}

/// 在 `[x0..=x1] × [y0..=y1]` 里找最优位置。
fn scan(hay: &Gray, tpl: &Gray, x0: usize, y0: usize, x1: usize, y1: usize) -> Found {
    let max_sad = (tpl.w * tpl.h) as f64 * 255.0;
    let mut best = Found {
        x: x0,
        y: y0,
        score: 0.0,
    };
    let mut best_sad = u64::MAX;
    for y in y0..=y1 {
        for x in x0..=x1 {
            if let Some(sum) = sad(hay, tpl, x, y, best_sad) {
                let score = 1.0 - sum as f64 / max_sad;
                if score > best.score {
                    best = Found { x, y, score };
                    best_sad = sum;
                }
            }
        }
    }
    best
}

/// 在 (ox, oy) 处算绝对差和。一旦超过 `cutoff` 立刻放弃——这是整套算法的速度来源。
fn sad(hay: &Gray, tpl: &Gray, ox: usize, oy: usize, cutoff: u64) -> Option<u64> {
    let mut sum = 0u64;
    for ty in 0..tpl.h {
        let hb = (oy + ty) * hay.w + ox;
        let tb = ty * tpl.w;
        for tx in 0..tpl.w {
            sum += hay.px[hb + tx].abs_diff(tpl.px[tb + tx]) as u64;
            if sum > cutoff {
                return None;
            }
        }
    }
    Some(sum)
}

/// 选降采样倍数。
///
/// 降 f 倍后运算量变成原来的 1/f⁴（位置数 /f² × 模板面积 /f²）。
/// 2 亿次比较大约百毫秒，拿它当上限；同时保证降完模板还有 8px 边长，
/// 再小就只剩噪声，粗扫会给出一堆假候选。
fn factor_for(hay: &Gray, tpl: &Gray) -> usize {
    let positions = (hay.w - tpl.w + 1) as u64 * (hay.h - tpl.h + 1) as u64;
    let ops = positions.saturating_mul((tpl.w * tpl.h) as u64);
    let mut f = 1usize;
    while f < 4 && ops / (f as u64).pow(4) > 200_000_000 {
        f *= 2;
    }
    while f > 1 && (tpl.w / f < 8 || tpl.h / f < 8) {
        f /= 2;
    }
    f
}

fn downsample(img: &Gray, f: usize) -> Gray {
    let (w, h) = (img.w / f, img.h / f);
    let mut px = vec![0u8; w * h];
    let n = (f * f) as u32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0u32;
            for dy in 0..f {
                for dx in 0..f {
                    sum += img.get(x * f + dx, y * f + dy) as u32;
                }
            }
            px[y * w + x] = (sum / n) as u8;
        }
    }
    Gray { w, h, px }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一张"背景 + 一块图案"的图。图案用坐标做纹理，保证每个位置都不同，
    /// 否则纯色块会在背景里到处都匹配上。
    fn canvas(w: usize, h: usize, pat: (usize, usize, usize, usize), seed: u8) -> Gray {
        let mut px = vec![200u8; w * h];
        for y in 0..h {
            for x in 0..w {
                // 背景加一点渐变，避免大片同色导致误匹配
                px[y * w + x] = 190 + ((x + y) % 20) as u8;
            }
        }
        let (px0, py0, pw, ph) = pat;
        for y in 0..ph {
            for x in 0..pw {
                px[(py0 + y) * w + px0 + x] = seed.wrapping_add((x * 7 + y * 13) as u8);
            }
        }
        Gray::new(w, h, px)
    }

    fn crop(img: &Gray, x: usize, y: usize, w: usize, h: usize) -> Gray {
        let mut px = Vec::with_capacity(w * h);
        for yy in 0..h {
            for xx in 0..w {
                px.push(img.get(x + xx, y + yy));
            }
        }
        Gray::new(w, h, px)
    }

    #[test]
    fn finds_an_exact_crop() {
        let hay = canvas(200, 150, (60, 40, 24, 18), 30);
        let tpl = crop(&hay, 60, 40, 24, 18);
        let f = find(&hay, &tpl, 0.9).expect("应当找到");
        assert_eq!((f.x, f.y), (60, 40));
        assert!((f.score - 1.0).abs() < 1e-9, "完全一致应当 1.0：{}", f.score);
    }

    #[test]
    fn missing_template_returns_none() {
        let hay = canvas(200, 150, (60, 40, 24, 18), 30);
        // 拿另一张图的图案当模板，必然找不到
        let other = canvas(200, 150, (60, 40, 24, 18), 200);
        let tpl = crop(&other, 60, 40, 24, 18);
        assert!(find(&hay, &tpl, 0.9).is_none());
    }

    #[test]
    fn template_bigger_than_hay_is_rejected() {
        let hay = canvas(40, 40, (10, 10, 5, 5), 1);
        let big = canvas(80, 80, (10, 10, 20, 20), 2);
        assert!(find(&hay, &big, 0.5).is_none());
    }

    /// 分数要能反映"像不像"：差一点点的图案分数应当介于 0 和 1 之间
    #[test]
    fn score_reflects_similarity() {
        let hay = canvas(120, 120, (40, 40, 16, 16), 100);
        let tpl = crop(&hay, 40, 40, 16, 16);
        assert!(find(&hay, &tpl, 0.99).is_some());

        // 把模板整体提亮 30：SAD 变大，分数下降，但结构还在
        let brighter = Gray::new(
            tpl.w,
            tpl.h,
            tpl.px.iter().map(|p| p.saturating_add(30)).collect(),
        );
        let f = find(&hay, &brighter, 0.0).expect("门槛 0 总能返回最优点");
        assert!(f.score < 0.99 && f.score > 0.0, "分数应当在中间：{}", f.score);
    }

    /// 大图会走降采样粗扫 + 原图精扫，结果必须仍然精确
    #[test]
    fn downsampled_path_still_lands_on_the_exact_pixel() {
        // 900×700 找 40×40：运算量足够触发 f=2 或 f=4
        let hay = canvas(900, 700, (333, 222, 40, 40), 77);
        let tpl = crop(&hay, 333, 222, 40, 40);
        assert!(factor_for(&hay, &tpl) > 1, "这个尺寸应当触发降采样");
        let f = find(&hay, &tpl, 0.95).expect("应当找到");
        assert_eq!((f.x, f.y), (333, 222));
    }

    /// 模板太小时不降采样（降完就没了）
    #[test]
    fn tiny_template_never_downsampled() {
        let hay = canvas(900, 700, (10, 10, 9, 9), 5);
        let tpl = crop(&hay, 10, 10, 9, 9);
        assert_eq!(factor_for(&hay, &tpl), 1);
    }

    #[test]
    fn gray_from_rgb_uses_rec601_weights() {
        // 纯白 / 纯黑 / 纯绿：0.299*255≈76, 0, 0.587*255≈149
        let g = Gray::from_rgb(3, 1, &[255, 255, 255, 0, 0, 0, 0, 255, 0]);
        assert_eq!(g.px, vec![255, 0, 149]);
    }

    /// 解码链路：写一张真 PNG 再读回来，确认 image 后端接得上
    #[test]
    fn png_roundtrip_through_disk() {
        let dir = std::env::temp_dir().join(format!("macrpa-img-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.png");
        let img = image::RgbImage::from_fn(20, 10, |x, y| {
            image::Rgb([(x * 12) as u8, (y * 25) as u8, 40])
        });
        img.save(&path).unwrap();

        let g = Gray::load(&path).unwrap();
        assert_eq!((g.w, g.h), (20, 10));
        // (0,0) 是 RGB(0,0,40) → 0.114*40 ≈ 4
        assert_eq!(g.get(0, 0), 4);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn loading_a_missing_file_reports_the_path() {
        let err = Gray::load(Path::new("/nonexistent/x.png")).unwrap_err().to_string();
        assert!(err.contains("/nonexistent/x.png"), "{err}");
    }
}
