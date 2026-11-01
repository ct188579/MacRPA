//! 图片字节嗅探：只靠文件头判断「这是不是一张图」。
//!
//! 为什么需要：免费聚合接口挂掉的时候，最常见的失败形态不是超时，而是
//! **HTTP 200 回一页 HTML 错误页**（Cloudflare 521/522、Nginx 的 502 页面、
//! 或者接口商自己的"维护中"页）。如果直接把这段字节写盘，用户得到的是一个
//! 后缀叫 `.png`、实际能用浏览器打开看到"网站维护中"的文件——
//! 报错信息被埋进图片里，排查成本极高。
//!
//! 所以写盘前、base64 编码前，都先用 [`sniff`] 看一眼文件头；
//! 不是图片就把响应体的开头当文本吐出来，让用户直接看到接口说了什么。
//!
//! 只看魔数不看解码：解码一张 8K 图要几百毫秒，而我们只需要"是不是图片"这个
//! 是/否答案。真正的解码交给 `image::open`（模板匹配那边）。

use crate::error::{CoreError, CoreResult};

/// 嗅探出的图片格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// MIME 类型，用于 `data:` URI 前缀
    pub mime: &'static str,
    /// 文件后缀（不带点）
    pub ext: &'static str,
}

const PNG: Format = Format {
    mime: "image/png",
    ext: "png",
};
const JPEG: Format = Format {
    mime: "image/jpeg",
    ext: "jpg",
};
const GIF: Format = Format {
    mime: "image/gif",
    ext: "gif",
};
const WEBP: Format = Format {
    mime: "image/webp",
    ext: "webp",
};
const BMP: Format = Format {
    mime: "image/bmp",
    ext: "bmp",
};

/// 靠文件头判断格式，认不出返回 `None`。
pub fn sniff(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(PNG);
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(JPEG);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(GIF);
    }
    // RIFF....WEBP
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some(WEBP);
    }
    if bytes.starts_with(b"BM") && bytes.len() >= 14 {
        return Some(BMP);
    }
    None
}

/// 断言是图片；不是就报一个能直接看懂的错。
///
/// `what` 是调用方对这个字节流的称呼（"二维码"、"http://… 的响应"），
/// 拼进错误信息里，用户才知道是哪一步拿回来的东西不对。
pub fn ensure_image(bytes: &[u8], what: &str) -> CoreResult<Format> {
    if bytes.is_empty() {
        return Err(CoreError::Other(format!("{what} 返回 0 字节，没有内容")));
    }
    if let Some(fmt) = sniff(bytes) {
        return Ok(fmt);
    }
    // 不是图片：把开头当文本念出来。HTML 错误页 / JSON 报错都在这里现形。
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(400)]);
    let preview: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let preview: String = preview.chars().take(200).collect();
    let kind = if preview.starts_with('<') {
        "返回的是 HTML 页面（接口可能已下线或过载）"
    } else if preview.starts_with('{') || preview.starts_with('[') {
        "返回的是 JSON 而不是图片"
    } else {
        "返回的内容不是图片"
    };
    Err(CoreError::Other(format!(
        "{what}：{kind}。开头内容：{preview}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_common_formats() {
        assert_eq!(sniff(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2]).map(|f| f.ext), Some("png"));
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]).map(|f| f.ext), Some("jpg"));
        assert_eq!(sniff(b"GIF89a....").map(|f| f.ext), Some("gif"));
        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend_from_slice(b"VP8 ");
        assert_eq!(sniff(&webp).map(|f| f.ext), Some("webp"));
        assert_eq!(sniff(b"BM\0\0\0\0\0\0\0\0\0\0\0\0").map(|f| f.ext), Some("bmp"));
    }

    #[test]
    fn html_error_page_is_reported_as_html_not_image() {
        let err = ensure_image(
            b"<!DOCTYPE html><html><head><title>522 Connection timed out</title></head></html>",
            "随机图片",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("随机图片"), "{err}");
        assert!(err.contains("HTML"), "{err}");
        // 关键：错误里要能看见接口到底说了什么
        assert!(err.contains("522 Connection timed out"), "{err}");
    }

    #[test]
    fn json_body_is_reported_as_json() {
        let err = ensure_image(r#"{"code":400,"msg":"缺少参数"}"#.as_bytes(), "接口响应")
            .unwrap_err()
            .to_string();
        assert!(err.contains("JSON"), "{err}");
        assert!(err.contains("缺少参数"), "{err}");
    }

    #[test]
    fn empty_body_is_reported_as_empty() {
        let err = ensure_image(b"", "壁纸").unwrap_err().to_string();
        assert!(err.contains("0 字节"), "{err}");
    }

    #[test]
    fn ensure_image_returns_mime_for_data_uri() {
        let fmt = ensure_image(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A], "x").unwrap();
        assert_eq!(fmt.mime, "image/png");
    }
}
